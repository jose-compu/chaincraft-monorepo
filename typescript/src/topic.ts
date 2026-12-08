/** Topic pub/sub — SPEC/features/protocol-pubsub.md. */

import { type JsonValue, MAX_SAFE_INT, compareCodePoints } from './canonical.ts';
import { BaseSharedObject } from './object.ts';

export const WIRE_TYPE = 'app.topic';
export const MAX_TOPICS = 32;
export const MAX_SUBSCRIBERS = 32;
export const MAX_POSTS = 64;
export const MAX_TEXT = 1024;

const NAME = /^[A-Za-z0-9._-]{1,64}$/;

type Post = { peer: string; seq: number; text: string };

type Op =
  | { op: 'subscribe'; topic: string; peer: string }
  | { op: 'unsubscribe'; topic: string; peer: string }
  | { op: 'publish'; topic: string; peer: string; text: string; seq: number };

interface Topic {
  subscribers: Set<string>;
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

export interface TopicGroupState {
  topics: Array<{ name: string; subscribers: string[]; posts: Post[] }>;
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
        topic = { subscribers: new Set(), posts: new Map() };
        this.topics.set(parsed.topic, topic);
      }
      topic.subscribers.add(parsed.peer);
    } else if (parsed.op === 'unsubscribe') {
      const topic = this.topics.get(parsed.topic);
      if (topic !== undefined) {
        topic.subscribers.delete(parsed.peer);
        if (topic.subscribers.size === 0 && topic.posts.size === 0) {
          this.topics.delete(parsed.topic);
        }
      }
    } else {
      this.topics
        .get(parsed.topic)
        ?.posts.set(postKey(parsed.peer, parsed.seq), {
          peer: parsed.peer,
          seq: parsed.seq,
          text: parsed.text,
        });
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
      return { name, subscribers, posts };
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
      return { op, topic, peer };
    }
    if (op === 'unsubscribe') {
      if (existing === undefined || !existing.subscribers.has(peer)) return undefined;
      return { op, topic, peer };
    }
    const text = obj['text'];
    const seq = obj['seq'];
    if (typeof text !== 'string') return undefined;
    const scalars = Array.from(text).length;
    if (scalars < 1 || scalars > MAX_TEXT) return undefined;
    if (!isInt(seq) || seq < 0 || seq > MAX_SAFE_INT) return undefined;
    if (existing === undefined || !existing.subscribers.has(peer)) return undefined;
    if (existing.posts.has(postKey(peer, seq)) || existing.posts.size >= MAX_POSTS) {
      return undefined;
    }
    return { op: 'publish', topic, peer, text, seq };
  }
}