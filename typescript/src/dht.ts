/** Kademlia-style DHT table — SPEC/features/protocol-dht.md. */

import { type JsonValue, compareCodePoints } from './canonical.ts';
import { ProtocolError } from './errors.ts';

export const K = 4;
export const MAX_VALUES = 32;
export const MAX_VALUE_BYTES = 256;
export const ID_HEX = 64;
export const WIRE_TYPE = 'app.dht';

const HEX64 = /^[0-9a-f]{64}$/;
const HEX_EVEN = /^[0-9a-f]*$/;

function asRecord(message: JsonValue): Record<string, JsonValue> | undefined {
  if (message === null || typeof message !== 'object' || Array.isArray(message)) {
    return undefined;
  }
  return message;
}

function parseId(value: JsonValue | undefined): Uint8Array | undefined {
  if (typeof value !== 'string' || !HEX64.test(value)) return undefined;
  const out = new Uint8Array(32);
  for (let i = 0; i < 32; i++) {
    out[i] = Number.parseInt(value.slice(i * 2, i * 2 + 2), 16);
  }
  return out;
}

function idHex(raw: Uint8Array): string {
  return Array.from(raw, (b) => b.toString(16).padStart(2, '0')).join('');
}

function xorId(a: Uint8Array, b: Uint8Array): Uint8Array {
  const out = new Uint8Array(32);
  for (let i = 0; i < 32; i++) {
    out[i] = a[i]! ^ b[i]!;
  }
  return out;
}

function bucketIndex(xored: Uint8Array): number | undefined {
  if (xored.every((b) => b === 0)) return undefined;
  for (let i = 0; i < 32; i++) {
    const byte = xored[i]!;
    if (byte !== 0) {
      let zeros = 0;
      let mask = 0x80;
      while ((byte & mask) === 0 && zeros < 8) {
        zeros++;
        mask >>= 1;
      }
      return 255 - (i * 8 + zeros);
    }
  }
  return undefined;
}

function compareXor(a: Uint8Array, b: Uint8Array): number {
  for (let i = 0; i < 32; i++) {
    const diff = a[i]! - b[i]!;
    if (diff !== 0) return diff;
  }
  return 0;
}

function parseHexValue(value: JsonValue | undefined): Uint8Array | undefined {
  if (typeof value !== 'string' || value.length === 0 || value.length % 2 !== 0) {
    return undefined;
  }
  if (!HEX_EVEN.test(value)) return undefined;
  const out = new Uint8Array(value.length / 2);
  for (let i = 0; i < out.length; i++) {
    const byte = Number.parseInt(value.slice(i * 2, i * 2 + 2), 16);
    if (Number.isNaN(byte)) return undefined;
    out[i] = byte;
  }
  if (out.length < 1 || out.length > MAX_VALUE_BYTES) return undefined;
  return out;
}

type Last =
  | { op: 'ping'; from: string }
  | { op: 'store'; key: string }
  | {
      op: 'find_node';
      target: string;
      nodes: string[];
    }
  | { op: 'find_value'; key: string; value: string }
  | { op: 'find_value'; key: string; nodes: string[] };

export interface DhtTableState {
  self: string;
  buckets: Array<{ index: number; ids: string[] }>;
  values: Array<{ key: string; value: string }>;
  last: JsonValue;
}

export class DhtTable {
  private readonly selfBytes: Uint8Array;
  private readonly buckets = new Map<number, string[]>();
  private readonly values = new Map<string, string>();
  private last: Last | null = null;

  constructor(selfId: string) {
    const raw = parseId(selfId);
    if (raw === undefined) {
      throw new ProtocolError('invalid self id');
    }
    this.selfBytes = raw;
    this.selfHex = selfId;
  }

  private readonly selfHex: string;

  isValid(message: JsonValue): boolean {
    return this.validate(message) !== undefined;
  }

  receive(message: JsonValue): void {
    const parsed = this.validate(message);
    if (parsed === undefined) return;
    this.maybeInsert(parsed.fromHex);
    if (parsed.op === 'ping') {
      this.last = { op: 'ping', from: parsed.fromHex };
    } else if (parsed.op === 'store') {
      this.values.set(parsed.key, parsed.value);
      this.last = { op: 'store', key: parsed.key };
    } else if (parsed.op === 'find_node') {
      const nodes = this.closest(parsed.target);
      this.last = { op: 'find_node', target: parsed.target, nodes };
    } else if (parsed.op === 'find_value') {
      const value = this.values.get(parsed.key);
      if (value !== undefined) {
        this.last = { op: 'find_value', key: parsed.key, value };
      } else {
        this.last = { op: 'find_value', key: parsed.key, nodes: this.closest(parsed.key) };
      }
    }
  }

  state(): DhtTableState {
    const buckets: DhtTableState['buckets'] = [];
    const indexes = Array.from(this.buckets.keys()).sort((a, b) => a - b);
    for (const index of indexes) {
      const ids = this.buckets.get(index)!;
      if (ids.length > 0) {
        buckets.push({ index, ids: [...ids] });
      }
    }
    const keys = Array.from(this.values.keys()).sort(compareCodePoints);
    const values = keys.map((key) => ({ key, value: this.values.get(key)! }));
  return {
      self: this.selfHex,
      buckets,
      values,
      last: this.last === null ? null : { ...this.last },
    };
  }

  private validate(
    message: JsonValue,
  ): { fromHex: string; op: string; key: string; value: string; target: string } | undefined {
    const obj = asRecord(message);
    if (obj === undefined || obj['app'] !== 'dht') return undefined;
    const from = parseId(obj['from']);
    if (from === undefined || buffersEqual(from, this.selfBytes)) return undefined;
    const fromHex = idHex(from);
    const op = obj['op'];
    if (op === 'ping') {
      const to = parseId(obj['to']);
      if (to === undefined || !buffersEqual(to, this.selfBytes)) return undefined;
      return { fromHex, op, key: '', value: '', target: '' };
    }
    if (op === 'store') {
      const key = parseId(obj['key']);
      const valueRaw = parseHexValue(obj['value']);
      if (key === undefined || valueRaw === undefined) return undefined;
      const keyHex = idHex(key);
      const valueHex = bytesToHex(valueRaw);
      if (!this.values.has(keyHex) && this.values.size >= MAX_VALUES) return undefined;
      return { fromHex, op, key: keyHex, value: valueHex, target: '' };
    }
    if (op === 'find_node') {
      const target = parseId(obj['target']);
      if (target === undefined) return undefined;
      return { fromHex, op, key: '', value: '', target: idHex(target) };
    }
    if (op === 'find_value') {
      const key = parseId(obj['key']);
      if (key === undefined) return undefined;
      return { fromHex, op, key: idHex(key), value: '', target: '' };
    }
    return undefined;
  }

  private maybeInsert(fromHex: string): void {
    const from = parseId(fromHex);
    if (from === undefined) return;
    const xored = xorId(this.selfBytes, from);
    const index = bucketIndex(xored);
    if (index === undefined) return;
    const bucket = this.buckets.get(index) ?? [];
    if (bucket.includes(fromHex) || bucket.length >= K) {
      if (!this.buckets.has(index)) this.buckets.set(index, bucket);
      return;
    }
    bucket.push(fromHex);
    this.buckets.set(index, bucket);
  }

  private closest(targetHex: string): string[] {
    const target = parseId(targetHex);
    if (target === undefined) return [];
    const candidates: Array<{ dist: Uint8Array; id: string }> = [];
    for (const ids of this.buckets.values()) {
      for (const nodeHex of ids) {
        const node = parseId(nodeHex);
        if (node === undefined || buffersEqual(node, this.selfBytes)) continue;
        candidates.push({ dist: xorId(target, node), id: nodeHex });
      }
    }
    candidates.sort((a, b) => compareXor(a.dist, b.dist) || compareCodePoints(a.id, b.id));
    return candidates.slice(0, K).map((item) => item.id);
  }
}

function bytesToHex(raw: Uint8Array): string {
  return Array.from(raw, (b) => b.toString(16).padStart(2, '0')).join('');
}

function buffersEqual(a: Uint8Array, b: Uint8Array): boolean {
  if (a.length !== b.length) return false;
  for (let i = 0; i < a.length; i++) {
    if (a[i] !== b[i]) return false;
  }
  return true;
}