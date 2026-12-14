/** Reticulum-style channel — SPEC/features/channel-reticulum.md. */

import { sha256 } from '@noble/hashes/sha2.js';

import { AdapterBus, AdapterChannel } from './adapters.ts';
import * as box from './box.ts';
import { type JsonValue, canonicalJson, parseJson } from './canonical.ts';
import { CanonicalError, ProtocolError } from './errors.ts';

export const MAX_PACKET_BYTES = 512;
export const DEFAULT_MAX_CHUNKS = 32;
export const DEFAULT_MAX_FILE_BYTES = 4096;
export const MSG_AAD = utf8ToBytes('channel.reticulum.msg');
export const FILE_AAD = utf8ToBytes('channel.reticulum.file');

const FRAGMENT_KEYS = new Set(['count', 'id', 'index', 'payload']);
const HEX64 = /^[0-9a-f]{64}$/;
const HEX32 = /^[0-9a-f]{32}$/;
const HEX = /^[0-9a-f]+$/;

export function reticulumBus(): AdapterBus {
  return new AdapterBus('reticulum', MAX_PACKET_BYTES);
}

export type ReticulumChannel = AdapterChannel;

function sliceCap(maxChunks: number): number {
  if (maxChunks < 1) throw new ProtocolError('max_chunks must be at least 1');
  const digitWidth = String(maxChunks).length;
  const overhead = 104 + 2 * digitWidth;
  const cap = Math.floor((MAX_PACKET_BYTES - overhead) / 2);
  if (cap < 1) throw new ProtocolError('slice_cap must be at least 1');
  return cap;
}

export function sealMessage(
  plaintext: Uint8Array,
  nonce: Uint8Array,
  recipientPublic: Uint8Array,
  senderSecret: Uint8Array,
): Uint8Array {
  return box.seal(plaintext, nonce, recipientPublic, senderSecret, MSG_AAD);
}

export function openMessage(
  sealed: Uint8Array,
  senderPublic: Uint8Array,
  recipientSecret: Uint8Array,
): Uint8Array | null {
  return box.openBox(sealed, senderPublic, recipientSecret, MSG_AAD);
}

export function openFile(
  sealed: Uint8Array,
  senderPublic: Uint8Array,
  recipientSecret: Uint8Array,
): Uint8Array | null {
  return box.openBox(sealed, senderPublic, recipientSecret, FILE_AAD);
}

export function splitFile(
  fileBody: Uint8Array,
  nonce: Uint8Array,
  recipientPublic: Uint8Array,
  senderSecret: Uint8Array,
  maxChunks: number = DEFAULT_MAX_CHUNKS,
  maxFile: number = DEFAULT_MAX_FILE_BYTES,
): Uint8Array[] {
  if (maxFile < 1) throw new ProtocolError('max_file must be at least 1');
  if (fileBody.length === 0) throw new ProtocolError('empty file');
  if (fileBody.length > maxFile) throw new ProtocolError('file exceeds max_file');
  const cap = sliceCap(maxChunks);
  const sealed = box.seal(fileBody, nonce, recipientPublic, senderSecret, FILE_AAD);
  const fragId = bytesToHex(sha256(sealed));
  const nFrags = Math.ceil(sealed.length / cap);
  if (nFrags > maxChunks) throw new ProtocolError('file needs too many chunks');
  const out: Uint8Array[] = [];
  for (let index = 0; index < nFrags; index += 1) {
    const start = index * cap;
    const chunk = sealed.subarray(start, Math.min(start + cap, sealed.length));
    const obj: Record<string, JsonValue> = {
      count: nFrags,
      id: fragId,
      index,
      payload: bytesToHex(chunk),
    };
    const text = canonicalJson(obj);
    const raw = utf8ToBytes(text);
    if (raw.length > MAX_PACKET_BYTES) throw new ProtocolError('fragment datagram too large');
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
  if (datagram.length > MAX_PACKET_BYTES) throw new ProtocolError('datagram too large');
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

export class FileBuffer {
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
    if (bytesToHex(sha256(body)) !== frag.id) return null;
    return body;
  }
}

export interface Announcement {
  destination: string;
  public: string;
}

export class AutoDirectory {
  readonly #auto = new Map<string, string>();
  readonly #rnode = new Map<string, string>();

  #segmentMap(segment: string): Map<string, string> {
    if (segment === 'auto') return this.#auto;
    if (segment === 'rnode') return this.#rnode;
    throw new ProtocolError('segment must be auto or rnode');
  }

  announce(segment: string, destinationHex: string, publicHex: string): void {
    const map = this.#segmentMap(segment);
    if (!HEX32.test(destinationHex)) {
      throw new ProtocolError('destination must be 32 lowercase hex');
    }
    if (!HEX64.test(publicHex)) throw new ProtocolError('public must be 64 lowercase hex');
    map.set(destinationHex, publicHex);
  }

  discover(segment: string): Announcement[] {
    const map = this.#segmentMap(segment);
    return [...map.entries()]
      .sort(([a], [b]) => (a < b ? -1 : a > b ? 1 : 0))
      .map(([destination, publicHex]) => ({ destination, public: publicHex }));
  }

  route(originSegment: string, destHex: string): { mode: string; via: string } {
    const origin = this.#segmentMap(originSegment);
    if (!HEX32.test(destHex)) {
      throw new ProtocolError('destination must be 32 lowercase hex');
    }
    if (origin.has(destHex)) return { mode: 'direct', via: '' };
    const otherName = originSegment === 'auto' ? 'rnode' : 'auto';
    const other = this.#segmentMap(otherName);
    if (!other.has(destHex)) return { mode: 'none', via: '' };
    const relays: string[] = [];
    for (const [relayHash, autoPub] of this.#auto.entries()) {
      if (relayHash === destHex) continue;
      const rnodePub = this.#rnode.get(relayHash);
      if (rnodePub === undefined || rnodePub !== autoPub) continue;
      relays.push(relayHash);
    }
    if (relays.length === 0) return { mode: 'none', via: '' };
    relays.sort();
    return { mode: 'hop', via: relays[0]! };
  }
}

export function route(
  directory: AutoDirectory,
  originSegment: string,
  destHex: string,
): { mode: string; via: string } {
  return directory.route(originSegment, destHex);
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