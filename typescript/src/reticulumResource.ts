/** Resumable, compressed, windowed resource transfers over channel.reticulum.link — SPEC/features/channel-reticulum-resource.md. */

import { chacha20poly1305 } from '@noble/ciphers/chacha.js';
import { sha256 } from '@noble/hashes/sha2.js';

import { bytesToHex, hexToBytes } from './canonical.ts';
import { compressRawDeflate, decompressRawDeflate } from './deflateRaw.ts';
import { ProtocolError } from './errors.ts';
import { ENCRYPTED_OVERHEAD } from './reticulumLink.ts';

const encoder = new TextEncoder();
const decoder = new TextDecoder();

export const RESOURCE_ID_DOMAIN = encoder.encode('channel.reticulum.resource.id');
export const RESOURCE_PROOF_DOMAIN = encoder.encode('channel.reticulum.resource.proof');
export const RESOURCE_CHECKPOINT_AAD = encoder.encode('channel.reticulum.resource.checkpoint');

export const DEFAULT_MAX_RESOURCE_BYTES = 16 * 1024 * 1024;
export const DEFAULT_SEGMENT_BYTES = 1024 * 1024;
export const DEFAULT_MAX_CONCURRENT_RESOURCES = 4;

export const COMP_NONE = 0x00;
export const COMP_DEFLATE_RAW = 0x01;

export const WINDOW_MIN = 2;
export const WINDOW_INIT = 2;
export const WINDOW_MAX_VERY_SLOW = 4;
export const WINDOW_MAX_SLOW = 10;
export const WINDOW_MAX_FAST = 64;
export const DEFAULT_RESOURCE_MAX_RETRIES = 5;

export const RES_SUBTYPE_ADV = 0x20;
export const RES_SUBTYPE_ACCEPT = 0x21;
export const RES_SUBTYPE_REJECT = 0x22;
export const RES_SUBTYPE_PART = 0x23;
export const RES_SUBTYPE_SACK = 0x24;
export const RES_SUBTYPE_PROOF = 0x25;
export const RES_SUBTYPE_CANCEL = 0x26;

export const PART_HEADER_LEN = 21;

export type LinkSpeed = 'very_slow' | 'slow' | 'fast';

const SPEED_CAPS: Record<LinkSpeed, number> = {
  very_slow: WINDOW_MAX_VERY_SLOW,
  slow: WINDOW_MAX_SLOW,
  fast: WINDOW_MAX_FAST,
};

function concat(...parts: Uint8Array[]): Uint8Array {
  let len = 0;
  for (const p of parts) len += p.length;
  const out = new Uint8Array(len);
  let offset = 0;
  for (const p of parts) {
    out.set(p, offset);
    offset += p.length;
  }
  return out;
}

function bytesEqual(a: Uint8Array, b: Uint8Array): boolean {
  if (a.length !== b.length) return false;
  for (let i = 0; i < a.length; i++) {
    if (a[i] !== b[i]) return false;
  }
  return true;
}

function writeU16BE(val: number): Uint8Array {
  return new Uint8Array([(val >>> 8) & 0xff, val & 0xff]);
}

function readU16BE(buf: Uint8Array, offset: number): number {
  return ((buf[offset]! << 8) | buf[offset + 1]!) >>> 0;
}

function writeU32BE(val: number): Uint8Array {
  return new Uint8Array([
    (val >>> 24) & 0xff,
    (val >>> 16) & 0xff,
    (val >>> 8) & 0xff,
    val & 0xff,
  ]);
}

function readU32BE(buf: Uint8Array, offset: number): number {
  return (
    ((buf[offset]! << 24) |
      (buf[offset + 1]! << 16) |
      (buf[offset + 2]! << 8) |
      buf[offset + 3]!) >>>
    0
  );
}

function writeU64BE(val: bigint): Uint8Array {
  const out = new Uint8Array(8);
  let v = val;
  for (let i = 7; i >= 0; i--) {
    out[i] = Number(v & 0xffn);
    v >>= 8n;
  }
  return out;
}

function readU64BE(buf: Uint8Array, offset: number): bigint {
  let v = 0n;
  for (let i = 0; i < 8; i++) {
    v = (v << 8n) | BigInt(buf[offset + i]!);
  }
  return v;
}

export { compressRawDeflate, decompressRawDeflate };

export function computeResourceId(
  origHash: Uint8Array,
  segIndex: number,
  segCount: number,
): Uint8Array {
  if (origHash.length !== 32) throw new ProtocolError('orig_hash must be 32 bytes');
  return sha256(
    concat(
      RESOURCE_ID_DOMAIN,
      new Uint8Array([0x3a]),
      origHash,
      writeU16BE(segIndex),
      writeU16BE(segCount),
    ),
  ).slice(0, 16);
}

export function computeResourceProof(
  resourceId: Uint8Array,
  origHash: Uint8Array,
  xferHash: Uint8Array,
): Uint8Array {
  return sha256(
    concat(RESOURCE_PROOF_DOMAIN, new Uint8Array([0x3a]), resourceId, origHash, xferHash),
  );
}

export function encodeSackBitmap(
  received: Set<number>,
  baseIndex: number,
  totalParts: number,
): Uint8Array {
  const remaining = Math.max(0, totalParts - baseIndex);
  if (remaining === 0) return new Uint8Array(0);
  const buf = new Uint8Array(Math.ceil(remaining / 8));
  for (const idx of received) {
    if (idx >= baseIndex && idx < totalParts) {
      const offset = idx - baseIndex;
      buf[offset >> 3]! |= 1 << (offset & 7);
    }
  }
  return buf;
}

export function decodeSackBitmap(
  bitmap: Uint8Array,
  baseIndex: number,
  totalParts: number,
): Set<number> {
  const remaining = Math.max(0, totalParts - baseIndex);
  const expectedBytes = Math.ceil(remaining / 8);
  if (bitmap.length > expectedBytes) {
    throw new ProtocolError('SACK bitmap too long');
  }
  const out = new Set<number>();
  for (let byteI = 0; byteI < bitmap.length; byteI++) {
    const byteVal = bitmap[byteI]!;
    for (let bitI = 0; bitI < 8; bitI++) {
      const offset = byteI * 8 + bitI;
      const bit = (byteVal >> bitI) & 1;
      if (offset >= remaining) {
        if (bit !== 0) {
          throw new ProtocolError('nonzero unused padding bits in SACK bitmap');
        }
      } else if (bit !== 0) {
        out.add(baseIndex + offset);
      }
    }
  }
  return out;
}

export class ResourceAdvertisement {
  readonly resourceId: Uint8Array;
  readonly kind: string;
  readonly origLen: number;
  readonly xferLen: number;
  readonly partSize: number;
  readonly partCount: number;
  readonly comp: number;
  readonly segIndex: number;
  readonly segCount: number;
  readonly origHash: Uint8Array;
  readonly xferHash: Uint8Array;
  readonly expiresAt: number;

  constructor(params: {
    resourceId: Uint8Array;
    kind: string;
    origLen: number;
    xferLen: number;
    partSize: number;
    partCount: number;
    comp: number;
    segIndex: number;
    segCount: number;
    origHash: Uint8Array;
    xferHash: Uint8Array;
    expiresAt: number;
  }) {
    this.resourceId = params.resourceId;
    this.kind = params.kind;
    this.origLen = params.origLen;
    this.xferLen = params.xferLen;
    this.partSize = params.partSize;
    this.partCount = params.partCount;
    this.comp = params.comp;
    this.segIndex = params.segIndex;
    this.segCount = params.segCount;
    this.origHash = params.origHash;
    this.xferHash = params.xferHash;
    this.expiresAt = params.expiresAt;
  }

  encode(): Uint8Array {
    const kindBytes = encoder.encode(this.kind);
    if (kindBytes.length > 255) throw new ProtocolError('resource kind too long');
    return concat(
      new Uint8Array([RES_SUBTYPE_ADV]),
      this.resourceId,
      new Uint8Array([kindBytes.length]),
      kindBytes,
      writeU32BE(this.origLen),
      writeU32BE(this.xferLen),
      writeU16BE(this.partSize),
      writeU32BE(this.partCount),
      new Uint8Array([this.comp]),
      writeU16BE(this.segIndex),
      writeU16BE(this.segCount),
      this.origHash,
      this.xferHash,
      writeU64BE(BigInt(this.expiresAt)),
    );
  }

  static decode(frame: Uint8Array): ResourceAdvertisement {
    if (frame.length < 18 || frame[0] !== RES_SUBTYPE_ADV) {
      throw new ProtocolError('invalid RESOURCE_ADV frame');
    }
    const resourceId = frame.slice(1, 17);
    const kindLen = frame[17]!;
    const expectedLen = 18 + kindLen + 19 + 64 + 8;
    if (frame.length !== expectedLen) {
      throw new ProtocolError('malformed RESOURCE_ADV length');
    }
    const kind = decoder.decode(frame.subarray(18, 18 + kindLen));
    let pos = 18 + kindLen;
    const origLen = readU32BE(frame, pos);
    pos += 4;
    const xferLen = readU32BE(frame, pos);
    pos += 4;
    const partSize = readU16BE(frame, pos);
    pos += 2;
    const partCount = readU32BE(frame, pos);
    pos += 4;
    const comp = frame[pos++]!;
    const segIndex = readU16BE(frame, pos);
    pos += 2;
    const segCount = readU16BE(frame, pos);
    pos += 2;
    const origHash = frame.slice(pos, pos + 32);
    pos += 32;
    const xferHash = frame.slice(pos, pos + 32);
    pos += 32;
    const expiresAt = Number(readU64BE(frame, pos));
    return new ResourceAdvertisement({
      resourceId,
      kind,
      origLen,
      xferLen,
      partSize,
      partCount,
      comp,
      segIndex,
      segCount,
      origHash,
      xferHash,
      expiresAt,
    });
  }
}

function encodeSackLike(
  subtype: number,
  resourceId: Uint8Array,
  baseIndex: number,
  contiguous: number,
  bitmap: Uint8Array,
): Uint8Array {
  return concat(
    new Uint8Array([subtype]),
    resourceId,
    writeU32BE(baseIndex),
    writeU32BE(contiguous),
    writeU16BE(bitmap.length),
    bitmap,
  );
}

function decodeSackLike(
  frame: Uint8Array,
  expectedSubtype: number,
): [Uint8Array, number, number, Uint8Array] {
  if (frame.length < 27 || frame[0] !== expectedSubtype) {
    throw new ProtocolError('invalid SACK/ACCEPT frame');
  }
  const rid = frame.slice(1, 17);
  const baseIndex = readU32BE(frame, 17);
  const contiguous = readU32BE(frame, 21);
  const bLen = readU16BE(frame, 25);
  if (frame.length !== 27 + bLen) {
    throw new ProtocolError('malformed SACK/ACCEPT bitmap length');
  }
  return [rid, baseIndex, contiguous, frame.slice(27)];
}

export type SenderState = 'ADVERTISED' | 'TRANSFERRING' | 'COMPLETE' | 'FAILED' | 'CANCELLED';

export class ResourceSender {
  readonly adv: ResourceAdvertisement;
  readonly xferBytes: Uint8Array;
  window = WINDOW_INIT;
  readonly windowMax: number;
  readonly maxRetries: number;
  state: SenderState = 'ADVERTISED';
  readonly acked = new Set<number>();
  readonly inFlight = new Map<number, number>();
  retries = 0;
  private windowClean = true;

  constructor(
    adv: ResourceAdvertisement,
    xferBytes: Uint8Array,
    linkSpeed: LinkSpeed = 'slow',
    maxRetries = DEFAULT_RESOURCE_MAX_RETRIES,
  ) {
    this.adv = adv;
    this.xferBytes = xferBytes;
    this.windowMax = SPEED_CAPS[linkSpeed];
    this.maxRetries = maxRetries;
  }

  static create(
    payload: Uint8Array,
    kind: string,
    linkMtu: number,
    expiresAt: number,
    options: {
      segIndex?: number;
      segCount?: number;
      linkSpeed?: LinkSpeed;
      maxRetries?: number;
      compress?: boolean;
    } = {},
  ): ResourceSender {
    const segIndex = options.segIndex ?? 0;
    const segCount = options.segCount ?? 1;
    const linkSpeed = options.linkSpeed ?? 'slow';
    const maxRetries = options.maxRetries ?? DEFAULT_RESOURCE_MAX_RETRIES;
    const compress = options.compress ?? true;

    const maxPart = linkMtu - ENCRYPTED_OVERHEAD - PART_HEADER_LEN;
    if (maxPart < 1) throw new ProtocolError('link_mtu too small for resource parts');

    const origLen = payload.length;
    const origHash = sha256(payload);
    let comp = COMP_NONE;
    let xfer: Uint8Array = payload.slice();
    if (compress && origLen > 0) {
      const compressed = compressRawDeflate(payload);
      if (compressed.length < origLen) {
        comp = COMP_DEFLATE_RAW;
        xfer = compressed;
      }
    }
    const xferLen = xfer.length;
    const xferHash = sha256(xfer);
    const partCount = xferLen === 0 ? 0 : Math.ceil(xferLen / maxPart);
    const resourceId = computeResourceId(origHash, segIndex, segCount);
    const adv = new ResourceAdvertisement({
      resourceId,
      kind,
      origLen,
      xferLen,
      partSize: maxPart,
      partCount,
      comp,
      segIndex,
      segCount,
      origHash,
      xferHash,
      expiresAt,
    });
    return new ResourceSender(adv, xfer, linkSpeed, maxRetries);
  }

  advertisementFrame(): Uint8Array {
    return this.adv.encode();
  }

  private partFrame(idx: number): Uint8Array {
    const start = idx * this.adv.partSize;
    const chunk = this.xferBytes.subarray(
      start,
      Math.min(start + this.adv.partSize, this.xferBytes.length),
    );
    return concat(new Uint8Array([RES_SUBTYPE_PART]), this.adv.resourceId, writeU32BE(idx), chunk);
  }

  private sendNextWindow(nowMs: number): Uint8Array[] {
    const frames: Uint8Array[] = [];
    for (let idx = 0; idx < this.adv.partCount; idx++) {
      if (this.inFlight.size >= this.window) break;
      if (!this.acked.has(idx) && !this.inFlight.has(idx)) {
        frames.push(this.partFrame(idx));
        this.inFlight.set(idx, nowMs);
      }
    }
    return frames;
  }

  handleFrame(frame: Uint8Array, nowMs: number): Uint8Array[] {
    if (frame.length === 0) throw new ProtocolError('empty resource frame');
    const subtype = frame[0]!;
    if (subtype === RES_SUBTYPE_REJECT) {
      if (frame.length !== 18 || !bytesEqual(frame.subarray(1, 17), this.adv.resourceId)) {
        throw new ProtocolError('invalid RESOURCE_REJECT');
      }
      this.state = 'FAILED';
      return [];
    }
    if (subtype === RES_SUBTYPE_CANCEL) {
      if (frame.length !== 18 || !bytesEqual(frame.subarray(1, 17), this.adv.resourceId)) {
        throw new ProtocolError('invalid RESOURCE_CANCEL');
      }
      this.state = 'CANCELLED';
      this.inFlight.clear();
      return [];
    }
    if (subtype === RES_SUBTYPE_PROOF) {
      if (frame.length !== 49 || !bytesEqual(frame.subarray(1, 17), this.adv.resourceId)) {
        throw new ProtocolError('invalid RESOURCE_PROOF');
      }
      const expected = computeResourceProof(
        this.adv.resourceId,
        this.adv.origHash,
        this.adv.xferHash,
      );
      if (!bytesEqual(frame.subarray(17, 49), expected)) {
        throw new ProtocolError('RESOURCE_PROOF digest mismatch');
      }
      this.state = 'COMPLETE';
      this.inFlight.clear();
      return [];
    }
    if (subtype === RES_SUBTYPE_ACCEPT || subtype === RES_SUBTYPE_SACK) {
      const [rid, baseIndex, contiguous, bitmap] = decodeSackLike(frame, subtype);
      if (!bytesEqual(rid, this.adv.resourceId)) throw new ProtocolError('resource_id mismatch');
      const newlyAcked = new Set<number>();
      for (let i = 0; i < Math.min(contiguous, this.adv.partCount); i++) newlyAcked.add(i);
      for (const idx of decodeSackBitmap(bitmap, baseIndex, this.adv.partCount)) {
        newlyAcked.add(idx);
      }
      for (const idx of newlyAcked) {
        this.acked.add(idx);
        this.inFlight.delete(idx);
      }
      if (subtype === RES_SUBTYPE_ACCEPT) {
        this.state = 'TRANSFERRING';
      } else if (this.inFlight.size === 0) {
        if (this.windowClean && this.window < this.windowMax) {
          this.window++;
        }
        this.windowClean = true;
      }
      return this.sendNextWindow(nowMs);
    }
    throw new ProtocolError(`unexpected sender resource subtype: ${subtype}`);
  }

  tick(nowMs: number, rtoMs = 1000): Uint8Array[] {
    if (this.state !== 'TRANSFERRING' || this.inFlight.size === 0) return [];
    const timedOut: number[] = [];
    for (const [idx, sentAt] of this.inFlight) {
      if (nowMs - sentAt >= rtoMs) timedOut.push(idx);
    }
    if (timedOut.length === 0) return [];
    this.retries++;
    if (this.retries > this.maxRetries) {
      this.state = 'FAILED';
      this.inFlight.clear();
      return [];
    }
    this.window = Math.max(WINDOW_MIN, Math.floor(this.window / 2));
    this.windowClean = false;
    timedOut.sort((a, b) => a - b);
    const frames: Uint8Array[] = [];
    for (const idx of timedOut) {
      if (!this.acked.has(idx)) {
        frames.push(this.partFrame(idx));
        this.inFlight.set(idx, nowMs);
      }
    }
    return frames;
  }

  cancel(reason = 0): Uint8Array {
    this.state = 'CANCELLED';
    this.inFlight.clear();
    return concat(
      new Uint8Array([RES_SUBTYPE_CANCEL]),
      this.adv.resourceId,
      new Uint8Array([reason & 0xff]),
    );
  }
}

export type ResourceEvent =
  | {
      event: 'complete';
      resourceId: Uint8Array;
      kind: string;
      segIndex: number;
      segCount: number;
      data: Uint8Array;
    }
  | { event: 'error'; reason: string }
  | { event: 'cancelled'; resourceId: Uint8Array };

interface IncomingTransfer {
  adv: ResourceAdvertisement;
  peerSignPub: Uint8Array;
  parts: Map<number, Uint8Array>;
}

function contiguousCount(t: IncomingTransfer): number {
  let c = 0;
  while (t.parts.has(c)) c++;
  return c;
}

export class ResourceReceiver {
  readonly maxResourceBytes: number;
  readonly maxConcurrent: number;
  private readonly transfers = new Map<string, IncomingTransfer>();

  constructor(
    maxResourceBytes = DEFAULT_MAX_RESOURCE_BYTES,
    maxConcurrent = DEFAULT_MAX_CONCURRENT_RESOURCES,
  ) {
    this.maxResourceBytes = maxResourceBytes;
    this.maxConcurrent = maxConcurrent;
  }

  activeCount(): number {
    return this.transfers.size;
  }

  private reject(resourceId: Uint8Array, reason: number): Uint8Array {
    return concat(
      new Uint8Array([RES_SUBTYPE_REJECT]),
      resourceId,
      new Uint8Array([reason & 0xff]),
    );
  }

  private makeSack(subtype: number, t: IncomingTransfer): Uint8Array {
    const contig = contiguousCount(t);
    const bitmap = encodeSackBitmap(new Set(t.parts.keys()), contig, t.adv.partCount);
    return encodeSackLike(subtype, t.adv.resourceId, contig, contig, bitmap);
  }

  handleFrame(
    frame: Uint8Array,
    nowMs: number,
    peerSignPub: Uint8Array = new Uint8Array(0),
  ): [Uint8Array[], ResourceEvent | null] {
    if (frame.length === 0) throw new ProtocolError('empty resource frame');
    const subtype = frame[0]!;

    if (subtype === RES_SUBTYPE_ADV) {
      const adv = ResourceAdvertisement.decode(frame);
      const expectedId = computeResourceId(adv.origHash, adv.segIndex, adv.segCount);
      if (!bytesEqual(adv.resourceId, expectedId)) return [[this.reject(adv.resourceId, 1)], null];
      if (adv.origLen > this.maxResourceBytes) return [[this.reject(adv.resourceId, 2)], null];
      if (adv.comp !== COMP_NONE && adv.comp !== COMP_DEFLATE_RAW) {
        return [[this.reject(adv.resourceId, 3)], null];
      }
      if (adv.partSize < 1 || adv.segCount < 1 || adv.segIndex >= adv.segCount) {
        return [[this.reject(adv.resourceId, 4)], null];
      }
      const expectedParts = adv.xferLen === 0 ? 0 : Math.ceil(adv.xferLen / adv.partSize);
      if (adv.partCount !== expectedParts) return [[this.reject(adv.resourceId, 5)], null];
      if (nowMs > adv.expiresAt) return [[this.reject(adv.resourceId, 6)], null];

      const key = bytesToHex(adv.resourceId);
      const existing = this.transfers.get(key);
      if (existing) {
        const samePeer = bytesEqual(existing.peerSignPub, peerSignPub);
        const sameHashes =
          bytesEqual(existing.adv.origHash, adv.origHash) &&
          bytesEqual(existing.adv.xferHash, adv.xferHash) &&
          existing.adv.partSize === adv.partSize &&
          existing.adv.partCount === adv.partCount &&
          nowMs <= existing.adv.expiresAt;
        if (samePeer && sameHashes) {
          return [[this.makeSack(RES_SUBTYPE_ACCEPT, existing)], null];
        }
        this.transfers.delete(key);
      }

      if (this.transfers.size >= this.maxConcurrent) {
        return [[this.reject(adv.resourceId, 7)], null];
      }

      const transfer: IncomingTransfer = {
        adv,
        peerSignPub: peerSignPub.slice(),
        parts: new Map(),
      };
      this.transfers.set(key, transfer);
      if (adv.partCount === 0) return this.complete(key, transfer);
      return [[this.makeSack(RES_SUBTYPE_ACCEPT, transfer)], null];
    }

    if (subtype === RES_SUBTYPE_PART) {
      if (frame.length < PART_HEADER_LEN) throw new ProtocolError('invalid RESOURCE_PART');
      const rid = frame.slice(1, 17);
      const partIndex = readU32BE(frame, 17);
      const data = frame.slice(21);
      const key = bytesToHex(rid);
      const transfer = this.transfers.get(key);
      if (!transfer) return [[this.reject(rid, 8)], null];
      if (partIndex >= transfer.adv.partCount) {
        this.transfers.delete(key);
        return [[this.reject(rid, 9)], { event: 'error', reason: 'part_index out of range' }];
      }
      const prev = transfer.parts.get(partIndex);
      if (prev !== undefined) {
        if (bytesEqual(prev, data)) {
          return [[this.makeSack(RES_SUBTYPE_SACK, transfer)], null];
        }
        this.transfers.delete(key);
        return [[this.reject(rid, 10)], { event: 'error', reason: 'conflicting duplicate part' }];
      }
      transfer.parts.set(partIndex, data);
      if (transfer.parts.size === transfer.adv.partCount) {
        return this.complete(key, transfer);
      }
      return [[this.makeSack(RES_SUBTYPE_SACK, transfer)], null];
    }

    if (subtype === RES_SUBTYPE_CANCEL) {
      if (frame.length !== 18) throw new ProtocolError('invalid RESOURCE_CANCEL');
      const rid = frame.slice(1, 17);
      this.transfers.delete(bytesToHex(rid));
      return [[], { event: 'cancelled', resourceId: rid }];
    }

    throw new ProtocolError(`unexpected receiver resource subtype: ${subtype}`);
  }

  private complete(
    key: string,
    transfer: IncomingTransfer,
  ): [Uint8Array[], ResourceEvent | null] {
    this.transfers.delete(key);
    const adv = transfer.adv;
    const chunks: Uint8Array[] = [];
    for (let i = 0; i < adv.partCount; i++) {
      const c = transfer.parts.get(i);
      if (c) chunks.push(c);
    }
    const reassembled = concat(...chunks);
    if (reassembled.length !== adv.xferLen) {
      return [[this.reject(adv.resourceId, 11)], { event: 'error', reason: 'transferred length mismatch' }];
    }
    if (!bytesEqual(sha256(reassembled), adv.xferHash)) {
      return [[this.reject(adv.resourceId, 12)], { event: 'error', reason: 'transferred digest mismatch' }];
    }
    let orig: Uint8Array;
    if (adv.comp === COMP_DEFLATE_RAW) {
      try {
        orig = decompressRawDeflate(reassembled, adv.origLen);
      } catch (err) {
        return [
          [this.reject(adv.resourceId, 13)],
          { event: 'error', reason: err instanceof Error ? err.message : String(err) },
        ];
      }
    } else {
      orig = reassembled;
    }
    if (orig.length !== adv.origLen || !bytesEqual(sha256(orig), adv.origHash)) {
      return [[this.reject(adv.resourceId, 14)], { event: 'error', reason: 'original digest mismatch' }];
    }
    const proof = computeResourceProof(adv.resourceId, adv.origHash, adv.xferHash);
    const proofFrame = concat(new Uint8Array([RES_SUBTYPE_PROOF]), adv.resourceId, proof);
    return [
      [proofFrame],
      {
        event: 'complete',
        resourceId: adv.resourceId,
        kind: adv.kind,
        segIndex: adv.segIndex,
        segCount: adv.segCount,
        data: orig,
      },
    ];
  }

  exportCheckpoint(
    resourceId: Uint8Array,
    storageKey: Uint8Array,
    nonce: Uint8Array,
  ): Uint8Array {
    if (storageKey.length !== 32 || nonce.length !== 12) {
      throw new ProtocolError('checkpoint key must be 32 bytes and nonce 12 bytes');
    }
    const transfer = this.transfers.get(bytesToHex(resourceId));
    if (!transfer) throw new ProtocolError('unknown transfer for checkpoint');
    const partsObj: Record<string, string> = {};
    const sortedKeys = Array.from(transfer.parts.keys()).sort((a, b) => a - b);
    for (const k of sortedKeys) {
      partsObj[String(k)] = bytesToHex(transfer.parts.get(k)!);
    }
    const obj = {
      adv: bytesToHex(transfer.adv.encode()),
      parts: partsObj,
      peer_sign_pub: bytesToHex(transfer.peerSignPub),
    };
    const raw = encoder.encode(JSON.stringify(obj));
    const ct = chacha20poly1305(storageKey, nonce, RESOURCE_CHECKPOINT_AAD).encrypt(raw);
    return concat(nonce, ct);
  }

  importCheckpoint(ciphertext: Uint8Array, storageKey: Uint8Array): Uint8Array {
    if (storageKey.length !== 32 || ciphertext.length < 28) {
      throw new ProtocolError('invalid checkpoint ciphertext or key');
    }
    const nonce = ciphertext.subarray(0, 12);
    let raw: Uint8Array;
    try {
      raw = chacha20poly1305(storageKey, nonce, RESOURCE_CHECKPOINT_AAD).decrypt(
        ciphertext.subarray(12),
      );
    } catch {
      throw new ProtocolError('checkpoint authentication failed');
    }
    const obj = JSON.parse(decoder.decode(raw)) as {
      adv: string;
      peer_sign_pub: string;
      parts: Record<string, string>;
    };
    const adv = ResourceAdvertisement.decode(hexToBytes(obj.adv));
    const peerSignPub = hexToBytes(obj.peer_sign_pub);
    const parts = new Map<number, Uint8Array>();
    for (const [k, v] of Object.entries(obj.parts)) {
      parts.set(Number(k), hexToBytes(v));
    }
    this.transfers.set(bytesToHex(adv.resourceId), { adv, peerSignPub, parts });
    return adv.resourceId;
  }
}
