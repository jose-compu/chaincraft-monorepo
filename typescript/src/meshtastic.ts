/** Meshtastic LoRa channel and envelope fragments — SPEC/features/channel-meshtastic.md. */

import { AdapterBus, AdapterChannel } from './adapters.ts';
import { type JsonValue, canonicalJson, parseJson } from './canonical.ts';
import { Envelope } from './envelope.ts';
import { CanonicalError, ProtocolError } from './errors.ts';

export const DATA_PAYLOAD_LEN = 237;
export const MESHTASTIC_PORTNUM = 256;
export const DEFAULT_MAX_FRAGMENTS = 16;
export const DEFAULT_MAX_ENVELOPE_BYTES = 1024;

const FRAGMENT_KEYS = new Set(['count', 'id', 'index', 'payload']);
const HEX64 = /^[0-9a-f]{64}$/;
const HEX = /^[0-9a-f]+$/;

export function meshtasticBus(): AdapterBus {
  return new AdapterBus('meshtastic', DATA_PAYLOAD_LEN);
}

export type MeshtasticChannel = AdapterChannel;

function sliceCap(maxCount: number): number {
  if (maxCount < 1) throw new ProtocolError('max_count must be at least 1');
  const digitWidth = String(maxCount).length;
  const overhead = 104 + 2 * digitWidth;
  const cap = Math.floor((DATA_PAYLOAD_LEN - overhead) / 2);
  if (cap < 1) throw new ProtocolError('slice_cap must be at least 1');
  return cap;
}

export function splitEnvelope(
  body: Uint8Array,
  maxCount: number = DEFAULT_MAX_FRAGMENTS,
  maxEnvelope: number = DEFAULT_MAX_ENVELOPE_BYTES,
): Uint8Array[] {
  if (maxEnvelope < 1) throw new ProtocolError('max_envelope must be at least 1');
  const cap = sliceCap(maxCount);
  if (body.length === 0) throw new ProtocolError('empty envelope body');
  let env: Envelope;
  try {
    env = Envelope.parse(bytesToUtf8(body), { nowMs: 0 });
  } catch {
    throw new ProtocolError('body is not an envelope');
  }
  if (body.length > maxEnvelope) throw new ProtocolError('envelope exceeds max_envelope');
  const nFrags = Math.ceil(body.length / cap);
  if (nFrags > maxCount) throw new ProtocolError('envelope needs too many fragments');
  const out: Uint8Array[] = [];
  for (let index = 0; index < nFrags; index += 1) {
    const start = index * cap;
    const chunk = body.subarray(start, Math.min(start + cap, body.length));
    const obj: Record<string, JsonValue> = {
      count: nFrags,
      id: env.id,
      index,
      payload: bytesToHex(chunk),
    };
    const text = canonicalJson(obj);
    const raw = utf8ToBytes(text);
    if (raw.length > DATA_PAYLOAD_LEN) throw new ProtocolError('fragment datagram too large');
    out.push(raw);
  }
  return out;
}

export interface ParsedFragment {
  count: number;
  id: string;
  index: number;
  payload: string;
}

export function parseFragment(datagram: Uint8Array): ParsedFragment {
  if (datagram.length > DATA_PAYLOAD_LEN) throw new ProtocolError('datagram too large');
  const text = bytesToUtf8(datagram);
  if (/[\s]/.test(text)) throw new ProtocolError('datagram contains whitespace');
  let obj: unknown;
  try {
    obj = parseJson(text);
  } catch (err) {
    throw new ProtocolError(err instanceof CanonicalError ? err.message : 'invalid JSON');
  }
  if (canonicalJson(obj as JsonValue) !== text) {
    throw new ProtocolError('datagram is not canonical JSON');
  }
  if (typeof obj !== 'object' || obj === null || Array.isArray(obj)) {
    throw new ProtocolError('fragment must be a JSON object');
  }
  const record = obj as Record<string, unknown>;
  const keys = new Set(Object.keys(record));
  if (keys.size !== FRAGMENT_KEYS.size || ![...FRAGMENT_KEYS].every((k) => keys.has(k))) {
    throw new ProtocolError('fragment keys must be count, id, index, payload');
  }
  const count = record['count'];
  const index = record['index'];
  const fragId = record['id'];
  const payload = record['payload'];
  if (!isInt(count)) throw new ProtocolError('count must be an integer');
  if (!isInt(index)) throw new ProtocolError('index must be an integer');
  if (count < 1) throw new ProtocolError('count must be at least 1');
  if (index < 0 || index >= count) throw new ProtocolError('index out of range');
  if (typeof fragId !== 'string' || !HEX64.test(fragId)) {
    throw new ProtocolError('id must be 64 lowercase hex characters');
  }
  if (typeof payload !== 'string' || payload.length === 0 || !HEX.test(payload)) {
    throw new ProtocolError('payload must be non-empty lowercase hex');
  }
  if (payload.length % 2 !== 0) throw new ProtocolError('payload hex length must be even');
  return { count, id: fragId, index, payload };
}

interface FragmentSet {
  count: number;
  parts: Map<number, Uint8Array>;
}

export class FragmentBuffer {
  readonly #sets = new Map<string, FragmentSet>();

  push(datagram: Uint8Array): Uint8Array | null {
    const frag = parseFragment(datagram);
    const sliceBytes = hexToBytes(frag.payload);
    let state = this.#sets.get(frag.id);
    if (state === undefined) {
      state = { count: frag.count, parts: new Map() };
      this.#sets.set(frag.id, state);
    } else if (state.count !== frag.count) {
      throw new ProtocolError('conflicting fragment count for id');
    }
    const existing = state.parts.get(frag.index);
    if (existing !== undefined) {
      if (bytesEqual(existing, sliceBytes)) return null;
      throw new ProtocolError('conflicting fragment payload for index');
    }
    state.parts.set(frag.index, sliceBytes);
    if (state.parts.size < frag.count) return null;
    this.#sets.delete(frag.id);
    const parts: Uint8Array[] = [];
    for (let i = 0; i < frag.count; i += 1) {
      const part = state.parts.get(i);
      if (part === undefined) return null;
      parts.push(part);
    }
    const total = parts.reduce((n, p) => n + p.length, 0);
    const body = new Uint8Array(total);
    let off = 0;
    for (const part of parts) {
      body.set(part, off);
      off += part.length;
    }
    try {
      const env = Envelope.parse(bytesToUtf8(body), { nowMs: 0 });
      if (env.id !== frag.id) return null;
      return body;
    } catch {
      return null;
    }
  }
}

function isInt(value: unknown): value is number {
  return typeof value === 'number' && Number.isSafeInteger(value);
}

function bytesToHex(bytes: Uint8Array): string {
  let out = '';
  for (const b of bytes) out += b.toString(16).padStart(2, '0');
  return out;
}

function hexToBytes(hex: string): Uint8Array {
  const out = new Uint8Array(hex.length / 2);
  for (let i = 0; i < out.length; i += 1) {
    const hi = fromHex(hex.charCodeAt(i * 2));
    const lo = fromHex(hex.charCodeAt(i * 2 + 1));
    out[i] = (hi << 4) | lo;
  }
  return out;
}

function fromHex(code: number): number {
  if (code >= 0x30 && code <= 0x39) return code - 0x30;
  if (code >= 0x61 && code <= 0x66) return code - 0x61 + 10;
  throw new ProtocolError('payload must be non-empty lowercase hex');
}

function bytesToUtf8(bytes: Uint8Array): string {
  return new TextDecoder('utf-8', { fatal: true }).decode(bytes);
}

function utf8ToBytes(text: string): Uint8Array {
  return new TextEncoder().encode(text);
}

function bytesEqual(a: Uint8Array, b: Uint8Array): boolean {
  if (a.length !== b.length) return false;
  for (let i = 0; i < a.length; i += 1) {
    if (a[i] !== b[i]) return false;
  }
  return true;
}