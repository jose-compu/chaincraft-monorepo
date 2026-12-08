/** Chat groups — SPEC/features/protocol-chat.md. */

import { type JsonValue, MAX_SAFE_INT, compareCodePoints } from './canonical.ts';
import { BaseSharedObject } from './object.ts';

export const WIRE_TYPE = 'app.chat';
export const MAX_GROUPS = 32;
export const MAX_MEMBERS = 32;
export const MAX_POSTS = 64;
export const MAX_TEXT = 1024;

const NAME = /^[A-Za-z0-9._-]{1,64}$/;

type Post = { author: string; seq: number; text: string };

type Op =
  | { op: 'join'; group: string; author: string }
  | { op: 'leave'; group: string; author: string }
  | { op: 'post'; group: string; author: string; text: string; seq: number };

interface Group {
  members: Set<string>;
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

function postKey(author: string, seq: number): string {
  return `${author}\0${seq}`;
}

export interface ChatGroupState {
  groups: Array<{ name: string; members: string[]; posts: Post[] }>;
}

export class ChatGroup extends BaseSharedObject {
  private readonly groups = new Map<string, Group>();

  override isValid(message: JsonValue): boolean {
    return this.parse(message) !== undefined;
  }

  override receive(message: JsonValue): void {
    const parsed = this.parse(message);
    if (parsed === undefined) return;
    if (parsed.op === 'join') {
      let group = this.groups.get(parsed.group);
      if (group === undefined) {
        group = { members: new Set(), posts: new Map() };
        this.groups.set(parsed.group, group);
      }
      group.members.add(parsed.author);
    } else if (parsed.op === 'leave') {
      const group = this.groups.get(parsed.group);
      if (group !== undefined) {
        group.members.delete(parsed.author);
        if (group.members.size === 0 && group.posts.size === 0) {
          this.groups.delete(parsed.group);
        }
      }
    } else {
      this.groups
        .get(parsed.group)
        ?.posts.set(postKey(parsed.author, parsed.seq), {
          author: parsed.author,
          seq: parsed.seq,
          text: parsed.text,
        });
    }
  }

  state(): ChatGroupState {
    const names = Array.from(this.groups.keys()).sort(compareCodePoints);
    const groups = names.map((name) => {
      const group = this.groups.get(name)!;
      const members = Array.from(group.members).sort(compareCodePoints);
      const posts = Array.from(group.posts.values()).sort((a, b) => {
        if (a.seq < b.seq) return -1;
        if (a.seq > b.seq) return 1;
        return compareCodePoints(a.author, b.author);
      });
      return { name, members, posts };
    });
    return { groups };
  }

  private parse(message: JsonValue): Op | undefined {
    const obj = asRecord(message);
    if (obj === undefined || obj['app'] !== 'chat') return undefined;
    const op = obj['op'];
    const group = obj['group'];
    const author = obj['author'];
    if (op !== 'join' && op !== 'leave' && op !== 'post') return undefined;
    if (typeof group !== 'string' || !NAME.test(group)) return undefined;
    if (typeof author !== 'string' || !NAME.test(author)) return undefined;
    const existing = this.groups.get(group);
    if (op === 'join') {
      if (existing === undefined && this.groups.size >= MAX_GROUPS) return undefined;
      if (
        existing !== undefined &&
        !existing.members.has(author) &&
        existing.members.size >= MAX_MEMBERS
      ) {
        return undefined;
      }
      return { op, group, author };
    }
    if (op === 'leave') {
      if (existing === undefined || !existing.members.has(author)) return undefined;
      return { op, group, author };
    }
    const text = obj['text'];
    const seq = obj['seq'];
    if (typeof text !== 'string') return undefined;
    const scalars = Array.from(text).length;
    if (scalars < 1 || scalars > MAX_TEXT) return undefined;
    if (!isInt(seq) || seq < 0 || seq > MAX_SAFE_INT) return undefined;
    if (existing === undefined || !existing.members.has(author)) return undefined;
    if (existing.posts.has(postKey(author, seq)) || existing.posts.size >= MAX_POSTS) {
      return undefined;
    }
    return { op: 'post', group, author, text, seq };
  }
}