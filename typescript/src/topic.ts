/** Topic pub/sub — SPEC/features/protocol-pubsub.md. */

import { type JsonValue, MAX_SAFE_INT, compareCodePoints } from './canonical.ts';
import { BaseSharedObject } from './object.ts';

export const WIRE_TYPE = 'app.topic';
export const MAX_TOPICS = 32;
export const MAX_SUBSCRIBERS = 32;
export const MAX_POSTS = 64;
export const MAX_TEXT = 1024;

const NAME = /^[A-Za-z0-9._-]{1,64}$/;
const LOWER_HEX = /^[0-9a-f]+$/;
const MIN_BOX = 12 + 16 + 1;
const MAX_BOX = 12 + 16 + MAX_TEXT;

type Post = { peer: string; seq: number; text?: string; box?: string };

type Op =
  | { op: 'subscribe'; topic: string; peer: string; pk?: string }
  | { op: 'unsubscribe'; topic: string; peer: string }
  | { op: 'publish'; topic: string; peer: string; seq: number; text?: string; box?: string };

interface Topic {
  subscribers: Set<string>;
  keys: Map<string, string>;
  posts: Map<string, Post>;
}

function isInt(value: JsonValue | undefined): value is number {
  return typeof value === 'number' && Number.isSafeInteger(value);
}

function asRecord(message: JsonValue): Record<string, JsonValue> | undefined {
  if (message === null || typeof message !== 'object' || Array.isArray(message)) {
    return undefined;
  }
  return message;
}

function postKey(peer: string, seq: number): string {
  return `${peer}\0${seq}`;
}

function validPk(value: JsonValue | undefined): value is string {
  return typeof value === 'string' && value.length === 64 && LOWER_HEX.test(value);
}

function validBox(value: JsonValue | undefined): value is string {
  if (typeof value !== 'string' || value.length === 0 || !LOWER_HEX.test(value)) {
    return false;
  }
  if (value.length % 2 !== 0) return false;
  const raw = value.length / 2;
  return raw >= MIN_BOX && raw <= MAX_BOX;
}

function postPayload(obj: Record<string, JsonValue>): { text?: string; box?: string } | undefined {
  const hasText = Object.prototype.hasOwnProperty.call(obj, 'text');
  const hasBox = Object.prototype.hasOwnProperty.call(obj, 'box');
  if (hasText === hasBox) return undefined;
  if (hasText) {
    const text = obj['text'];
    if (typeof text !== 'string') return undefined;
    const scalars = Array.from(text).length;
    if (scalars < 1 || scalars > MAX_TEXT) return undefined;
    return { text };
  }
  const box = obj['box'];
  if (!validBox(box)) return undefined;
  return { box };
}

export interface TopicGroupState {
  topics: Array<{
    name: string;
    subscribers: string[];
    posts: Post[];
    keys?: Array<{ peer: string; pk: string }>;
  }>;
}

export function relayTargets(
  mode: string,
  topic: string,
  subscribers: Readonly<Record<string, readonly string[]>>,
  peers: readonly string[],
): string[] {
  const ordered = Array.from(peers).sort(compareCodePoints);
  if (mode === 'flood') return ordered;
  if (mode === 'scoped') {
    const want = new Set(subscribers[topic] ?? []);
    return ordered.filter((peer) => want.has(peer));
  }
  return [];
}

export class TopicGroup extends BaseSharedObject {
  private readonly topics = new Map<string, Topic>();

  override isValid(message: JsonValue): boolean {
    return this.parse(message) !== undefined;
  }

  override receive(message: JsonValue): void {
    const parsed = this.parse(message);
    if (parsed === undefined) return;
    if (parsed.op === 'subscribe') {
      let topic = this.topics.get(parsed.topic);
      if (topic === undefined) {
        topic = { subscribers: new Set(), keys: new Map(), posts: new Map() };
        this.topics.set(parsed.topic, topic);
      }
      topic.subscribers.add(parsed.peer);
      if (parsed.pk !== undefined) {
        topic.keys.set(parsed.peer, parsed.pk);
      }
    } else if (parsed.op === 'unsubscribe') {
      const topic = this.topics.get(parsed.topic);
      if (topic !== undefined) {
        topic.subscribers.delete(parsed.peer);
        topic.keys.delete(parsed.peer);
        if (topic.subscribers.size === 0 && topic.posts.size === 0) {
          this.topics.delete(parsed.topic);
        }
      }
    } else {
      const post: Post = { peer: parsed.peer, seq: parsed.seq };
      if (parsed.text !== undefined) post.text = parsed.text;
      if (parsed.box !== undefined) post.box = parsed.box;
      this.topics.get(parsed.topic)?.posts.set(postKey(parsed.peer, parsed.seq), post);
    }
  }

  subscriberMap(): Record<string, string[]> {
    const out: Record<string, string[]> = {};
    for (const [name, topic] of this.topics) {
      out[name] = Array.from(topic.subscribers).sort(compareCodePoints);
    }
    return out;
  }

  state(): TopicGroupState {
    const names = Array.from(this.topics.keys()).sort(compareCodePoints);
    const topics = names.map((name) => {
      const topic = this.topics.get(name)!;
      const subscribers = Array.from(topic.subscribers).sort(compareCodePoints);
      const posts = Array.from(topic.posts.values()).sort((a, b) => {
        if (a.seq < b.seq) return -1;
        if (a.seq > b.seq) return 1;
        return compareCodePoints(a.peer, b.peer);
      });
      const entry: TopicGroupState['topics'][number] = { name, subscribers, posts };
      if (topic.keys.size > 0) {
        entry.keys = Array.from(topic.keys.entries())
          .sort(([a], [b]) => compareCodePoints(a, b))
          .map(([peer, pk]) => ({ peer, pk }));
      }
      return entry;
    });
    return { topics };
  }

  private parse(message: JsonValue): Op | undefined {
    const obj = asRecord(message);
    if (obj === undefined || obj['app'] !== 'topic') return undefined;
    const op = obj['op'];
    const topic = obj['topic'];
    const peer = obj['peer'];
    if (op !== 'subscribe' && op !== 'unsubscribe' && op !== 'publish') return undefined;
    if (typeof topic !== 'string' || !NAME.test(topic)) return undefined;
    if (typeof peer !== 'string' || !NAME.test(peer)) return undefined;
    const existing = this.topics.get(topic);
    if (op === 'subscribe') {
      if (existing === undefined && this.topics.size >= MAX_TOPICS) return undefined;
      if (
        existing !== undefined &&
        !existing.subscribers.has(peer) &&
        existing.subscribers.size >= MAX_SUBSCRIBERS
      ) {
        return undefined;
      }
      const pk = obj['pk'];
      if (pk !== undefined && !validPk(pk)) return undefined;
      return {
        op,
        topic,
        peer,
        ...(pk !== undefined ? { pk } : {}),
      };
    }
    if (op === 'unsubscribe') {
      if (existing === undefined || !existing.subscribers.has(peer)) return undefined;
      return { op, topic, peer };
    }
    const payload = postPayload(obj);
    if (payload === undefined) return undefined;
    const seq = obj['seq'];
    if (!isInt(seq) || seq < 0 || seq > MAX_SAFE_INT) return undefined;
    if (existing === undefined || !existing.subscribers.has(peer)) return undefined;
    if (existing.posts.has(postKey(peer, seq)) || existing.posts.size >= MAX_POSTS) {
      return undefined;
    }
    return {
      op: 'publish',
      topic,
      peer,
      seq,
      ...(payload.text !== undefined ? { text: payload.text } : {}),
      ...(payload.box !== undefined ? { box: payload.box } : {}),
    };
  }
}