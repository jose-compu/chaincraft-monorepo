/** LXMF store-and-forward messaging over channel.reticulum (SPEC/features/protocol-lxmf.md). */

import { sha256 } from '@noble/hashes/sha2.js';

import * as box from './box.ts';
import {
  bytesToHex,
  canonicalBytes,
  canonicalJson,
  hexToBytes,
  parseJson,
} from './canonical.ts';
import * as crypto from './crypto.ts';
import { CanonicalError, ProtocolError } from './errors.ts';

const encoder = new TextEncoder();
const decoder = new TextDecoder('utf-8', { fatal: true });

export const LXMF_AAD = encoder.encode('protocol.lxmf.envelope');
export const LXMF_RECEIPT_DOMAIN = encoder.encode('protocol.lxmf.receipt');
export const LXMF_STAMP_DOMAIN = encoder.encode('protocol.lxmf.stamp');
export const MAX_TITLE_BYTES = 128;
export const MAX_CONTENT_BYTES = 4096;
export const MAX_STAMP_DIFFICULTY = 24;
export const DEFAULT_PROPAGATION_CAPACITY = 256;

const HEX32 = /^[0-9a-f]{32}$/;
const HEX64 = /^[0-9a-f]{64}$/;
const HEX128 = /^[0-9a-f]{128}$/;
const HEX_EVEN = /^(?:[0-9a-f]{2})+$/;

export interface LxmfEnvelope {
  ciphertext: string;
  destination: string;
  digest: string;
  sender_box_pub: string;
  sender_sign_pub: string;
  signature: string;
  source: string;
  stamp: number;
  stamp_difficulty: number;
  timestamp: number;
}

export interface LxmfInner {
  content: string;
  source: string;
  timestamp: number;
  title: string;
}

export interface LxmfReceipt {
  delivered_at: number;
  destination: string;
  digest: string;
  recipient_sign_pub: string;
  signature: string;
}

function isNonNegInt(value: unknown): value is number {
  return typeof value === 'number' && Number.isSafeInteger(value) && value >= 0;
}

function concatBytes(...parts: Uint8Array[]): Uint8Array {
  let total = 0;
  for (const p of parts) total += p.length;
  const out = new Uint8Array(total);
  let offset = 0;
  for (const p of parts) {
    out.set(p, offset);
    offset += p.length;
  }
  return out;
}

export function leadingZeroBits(data: Uint8Array): number {
  let bits = 0;
  for (const byte of data) {
    if (byte === 0) {
      bits += 8;
    } else {
      for (let shift = 7; shift >= 0; shift--) {
        if ((byte >> shift) & 1) return bits;
        bits += 1;
      }
    }
  }
  return bits;
}

export function stampHash(digestHex: string, stamp: number): Uint8Array {
  if (typeof digestHex !== 'string' || !HEX64.test(digestHex)) {
    throw new ProtocolError('digest must be 64 lowercase hex');
  }
  if (!isNonNegInt(stamp)) {
    throw new ProtocolError('stamp must be a non-negative integer');
  }
  const raw = concatBytes(
    LXMF_STAMP_DOMAIN,
    encoder.encode(':'),
    encoder.encode(digestHex),
    encoder.encode(':'),
    encoder.encode(String(stamp)),
  );
  return sha256(raw);
}

export function verifyStamp(
  digestHex: string,
  stamp: number,
  difficulty: number,
): boolean {
  if (typeof digestHex !== 'string' || !HEX64.test(digestHex)) return false;
  if (!isNonNegInt(stamp) || !isNonNegInt(difficulty)) return false;
  if (difficulty > MAX_STAMP_DIFFICULTY) return false;
  if (difficulty === 0) return true;
  return leadingZeroBits(stampHash(digestHex, stamp)) >= difficulty;
}

export function mineStamp(
  digestHex: string,
  difficulty: number,
  maxIters = 1_000_000,
): number {
  if (typeof digestHex !== 'string' || !HEX64.test(digestHex)) {
    throw new ProtocolError('digest must be 64 lowercase hex');
  }
  if (!isNonNegInt(difficulty) || difficulty > MAX_STAMP_DIFFICULTY) {
    throw new ProtocolError('invalid stamp difficulty');
  }
  if (difficulty === 0) return 0;
  for (let nonce = 0; nonce < maxIters; nonce++) {
    if (leadingZeroBits(stampHash(digestHex, nonce)) >= difficulty) {
      return nonce;
    }
  }
  throw new ProtocolError('stamp mining exceeded maxIters');
}

export function computeDigest(
  source: string,
  destination: string,
  timestamp: number,
  senderSignPub: string,
  senderBoxPub: string,
  ciphertext: string,
): string {
  const body = {
    ciphertext,
    destination,
    sender_box_pub: senderBoxPub,
    sender_sign_pub: senderSignPub,
    source,
    timestamp,
  };
  return bytesToHex(sha256(canonicalBytes(body)));
}

export function sealLxmf(
  source: string,
  destination: string,
  title: string,
  content: string,
  timestamp: number,
  nonce: Uint8Array,
  senderSignSec: Uint8Array,
  senderBoxSec: Uint8Array,
  recipientBoxPub: Uint8Array,
  stampDifficulty = 0,
): LxmfEnvelope {
  if (typeof source !== 'string' || !HEX32.test(source)) {
    throw new ProtocolError('source must be 32 lowercase hex');
  }
  if (typeof destination !== 'string' || !HEX32.test(destination)) {
    throw new ProtocolError('destination must be 32 lowercase hex');
  }
  if (typeof title !== 'string' || encoder.encode(title).length > MAX_TITLE_BYTES) {
    throw new ProtocolError('title invalid or exceeds MAX_TITLE_BYTES');
  }
  if (
    typeof content !== 'string' ||
    encoder.encode(content).length > MAX_CONTENT_BYTES
  ) {
    throw new ProtocolError('content invalid or exceeds MAX_CONTENT_BYTES');
  }
  if (!isNonNegInt(timestamp)) {
    throw new ProtocolError('timestamp must be a non-negative integer');
  }
  if (!isNonNegInt(stampDifficulty) || stampDifficulty > MAX_STAMP_DIFFICULTY) {
    throw new ProtocolError('invalid stamp_difficulty');
  }

  const inner = { content, source, timestamp, title };
  const sealed = box.seal(
    canonicalBytes(inner),
    nonce,
    recipientBoxPub,
    senderBoxSec,
    LXMF_AAD,
  );
  const ciphertext = bytesToHex(sealed);
  const senderBoxPub = bytesToHex(box.publicKey(senderBoxSec));
  const senderSignPub = crypto.publicKeyHex(crypto.ED25519, senderSignSec);
  const digest = computeDigest(
    source,
    destination,
    timestamp,
    senderSignPub,
    senderBoxPub,
    ciphertext,
  );
  const sig = crypto.sign(crypto.ED25519, hexToBytes(digest), senderSignSec);
  const stamp = mineStamp(digest, stampDifficulty);

  return {
    ciphertext,
    destination,
    digest,
    sender_box_pub: senderBoxPub,
    sender_sign_pub: senderSignPub,
    signature: bytesToHex(sig.signature),
    source,
    stamp,
    stamp_difficulty: stampDifficulty,
    timestamp,
  };
}

export function verifyLxmf(envelope: LxmfEnvelope, minDifficulty = 0): boolean {
  if (!envelope || typeof envelope !== 'object') return false;
  const {
    source,
    destination,
    digest,
    sender_sign_pub,
    sender_box_pub,
    signature,
    ciphertext,
    timestamp,
    stamp,
    stamp_difficulty,
  } = envelope;
  if (
    typeof source !== 'string' ||
    !HEX32.test(source) ||
    typeof destination !== 'string' ||
    !HEX32.test(destination) ||
    typeof digest !== 'string' ||
    !HEX64.test(digest) ||
    typeof sender_sign_pub !== 'string' ||
    !HEX64.test(sender_sign_pub) ||
    typeof sender_box_pub !== 'string' ||
    !HEX64.test(sender_box_pub) ||
    typeof signature !== 'string' ||
    !HEX128.test(signature) ||
    typeof ciphertext !== 'string' ||
    !HEX_EVEN.test(ciphertext)
  ) {
    return false;
  }
  if (
    !isNonNegInt(timestamp) ||
    !isNonNegInt(stamp) ||
    !isNonNegInt(stamp_difficulty) ||
    stamp_difficulty > MAX_STAMP_DIFFICULTY ||
    stamp_difficulty < minDifficulty
  ) {
    return false;
  }
  const expected = computeDigest(
    source,
    destination,
    timestamp,
    sender_sign_pub,
    sender_box_pub,
    ciphertext,
  );
  if (expected !== digest) return false;
  if (
    !crypto.verify(
      crypto.ED25519,
      hexToBytes(digest),
      hexToBytes(signature),
      hexToBytes(sender_sign_pub),
    )
  ) {
    return false;
  }
  return verifyStamp(digest, stamp, stamp_difficulty);
}

export function openLxmf(
  envelope: LxmfEnvelope,
  recipientBoxSec: Uint8Array,
  minDifficulty = 0,
): LxmfInner | null {
  if (!verifyLxmf(envelope, minDifficulty)) return null;
  const plain = box.openBox(
    hexToBytes(envelope.ciphertext),
    hexToBytes(envelope.sender_box_pub),
    recipientBoxSec,
    LXMF_AAD,
  );
  if (plain === null) return null;
  let text: string;
  let parsed: unknown;
  try {
    text = decoder.decode(plain);
    parsed = parseJson(text);
  } catch (err) {
    if (err instanceof CanonicalError || err instanceof TypeError) return null;
    return null;
  }
  if (typeof parsed !== 'object' || parsed === null || Array.isArray(parsed)) {
    return null;
  }
  const obj = parsed as Record<string, unknown>;
  const keys = Object.keys(obj);
  if (
    keys.length !== 4 ||
    !('content' in obj) ||
    !('source' in obj) ||
    !('timestamp' in obj) ||
    !('title' in obj)
  ) {
    return null;
  }
  if (canonicalJson(obj as Record<string, string | number>) !== text) return null;
  if (obj.source !== envelope.source || obj.timestamp !== envelope.timestamp) {
    return null;
  }
  if (
    typeof obj.title !== 'string' ||
    encoder.encode(obj.title).length > MAX_TITLE_BYTES
  ) {
    return null;
  }
  if (
    typeof obj.content !== 'string' ||
    encoder.encode(obj.content).length > MAX_CONTENT_BYTES
  ) {
    return null;
  }
  return {
    content: obj.content,
    source: obj.source as string,
    timestamp: obj.timestamp as number,
    title: obj.title,
  };
}

function receiptHash(
  digestHex: string,
  destination: string,
  deliveredAt: number,
): Uint8Array {
  const body = {
    delivered_at: deliveredAt,
    destination,
    digest: digestHex,
  };
  return sha256(
    concatBytes(LXMF_RECEIPT_DOMAIN, encoder.encode(':'), canonicalBytes(body)),
  );
}

export function createReceipt(
  digestHex: string,
  destination: string,
  recipientSignSec: Uint8Array,
  deliveredAt: number,
): LxmfReceipt {
  if (typeof digestHex !== 'string' || !HEX64.test(digestHex)) {
    throw new ProtocolError('digest must be 64 lowercase hex');
  }
  if (typeof destination !== 'string' || !HEX32.test(destination)) {
    throw new ProtocolError('destination must be 32 lowercase hex');
  }
  if (!isNonNegInt(deliveredAt)) {
    throw new ProtocolError('delivered_at must be a non-negative integer');
  }
  const msg32 = receiptHash(digestHex, destination, deliveredAt);
  const sig = crypto.sign(crypto.ED25519, msg32, recipientSignSec);
  return {
    delivered_at: deliveredAt,
    destination,
    digest: digestHex,
    recipient_sign_pub: bytesToHex(sig.publicKey),
    signature: bytesToHex(sig.signature),
  };
}

export function verifyReceipt(
  receipt: LxmfReceipt,
  expectedDigest: string,
  expectedDestination: string,
  expectedSignPub: string,
): boolean {
  if (!receipt || typeof receipt !== 'object') return false;
  if (
    receipt.digest !== expectedDigest ||
    receipt.destination !== expectedDestination ||
    receipt.recipient_sign_pub !== expectedSignPub
  ) {
    return false;
  }
  if (
    !HEX64.test(receipt.digest) ||
    !HEX32.test(receipt.destination) ||
    !HEX64.test(receipt.recipient_sign_pub) ||
    !HEX128.test(receipt.signature) ||
    !isNonNegInt(receipt.delivered_at)
  ) {
    return false;
  }
  const msg32 = receiptHash(
    receipt.digest,
    receipt.destination,
    receipt.delivered_at,
  );
  return crypto.verify(
    crypto.ED25519,
    msg32,
    hexToBytes(receipt.signature),
    hexToBytes(receipt.recipient_sign_pub),
  );
}

export class PropagationNode {
  readonly minDifficulty: number;
  readonly capacity: number;
  private order: string[] = [];
  private byDigest = new Map<string, LxmfEnvelope>();
  private receipts = new Map<string, LxmfReceipt>();

  constructor(minDifficulty = 0, capacity = DEFAULT_PROPAGATION_CAPACITY) {
    if (!isNonNegInt(minDifficulty) || minDifficulty > MAX_STAMP_DIFFICULTY) {
      throw new ProtocolError('invalid minDifficulty');
    }
    if (!isNonNegInt(capacity) || capacity < 1) {
      throw new ProtocolError('capacity must be at least 1');
    }
    this.minDifficulty = minDifficulty;
    this.capacity = capacity;
  }

  store(envelope: LxmfEnvelope): 'stored' | 'duplicate' {
    if (!verifyLxmf(envelope, this.minDifficulty)) {
      throw new ProtocolError('invalid LXMF envelope or insufficient stamp');
    }
    if (this.byDigest.has(envelope.digest)) {
      return 'duplicate';
    }
    if (this.order.length >= this.capacity) {
      const evicted = this.order.shift();
      if (evicted !== undefined) this.byDigest.delete(evicted);
    }
    this.order.push(envelope.digest);
    this.byDigest.set(envelope.digest, { ...envelope });
    return 'stored';
  }

  pendingCount(destination?: string): number {
    if (destination === undefined) return this.byDigest.size;
    let n = 0;
    for (const env of this.byDigest.values()) {
      if (env.destination === destination) n += 1;
    }
    return n;
  }

  peek(destination: string): LxmfEnvelope[] {
    if (typeof destination !== 'string' || !HEX32.test(destination)) {
      throw new ProtocolError('destination must be 32 lowercase hex');
    }
    const items: LxmfEnvelope[] = [];
    for (const env of this.byDigest.values()) {
      if (env.destination === destination) items.push({ ...env });
    }
    items.sort((a, b) =>
      a.timestamp !== b.timestamp
        ? a.timestamp - b.timestamp
        : a.digest < b.digest
          ? -1
          : a.digest > b.digest
            ? 1
            : 0,
    );
    return items;
  }

  sync(destination: string): LxmfEnvelope[] {
    const items = this.peek(destination);
    if (items.length > 0) {
      const delivered = new Set(items.map((e) => e.digest));
      for (const d of delivered) this.byDigest.delete(d);
      this.order = this.order.filter((d) => !delivered.has(d));
    }
    return items;
  }

  recordReceipt(receipt: LxmfReceipt): boolean {
    if (
      !receipt ||
      !verifyReceipt(
        receipt,
        receipt.digest,
        receipt.destination,
        receipt.recipient_sign_pub,
      )
    ) {
      return false;
    }
    this.receipts.set(receipt.digest, { ...receipt });
    return true;
  }

  getReceipt(digestHex: string): LxmfReceipt | null {
    const rec = this.receipts.get(digestHex);
    return rec ? { ...rec } : null;
  }
}
