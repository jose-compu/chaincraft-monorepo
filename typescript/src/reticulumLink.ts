/** Forward-secret Reticulum links, reliable ordered Channel, and Buffer streams — SPEC/features/channel-reticulum-link.md. */

import { chacha20poly1305 } from '@noble/ciphers/chacha.js';
import { x25519 } from '@noble/curves/ed25519.js';
import { hmac } from '@noble/hashes/hmac.js';
import { sha256 } from '@noble/hashes/sha2.js';

import * as box from './box.ts';
import * as crypto from './crypto.ts';
import { ProtocolError } from './errors.ts';

const encoder = new TextEncoder();

export const LINK_ID_DOMAIN = encoder.encode('channel.reticulum.link.id');
export const LINK_PROOF_DOMAIN = encoder.encode('channel.reticulum.link.proof');
export const LINK_IDENTIFY_DOMAIN = encoder.encode('channel.reticulum.link.identify');
export const LINK_KEY_INFO_I2R = encoder.encode('channel.reticulum.link.key.i2r');
export const LINK_KEY_INFO_R2I = encoder.encode('channel.reticulum.link.key.r2i');

export const CIPHER_SUITE_X25519_CHACHA20_POLY1305 = 0x01;
export const DEFAULT_LINK_MTU = 500;
export const MIN_LINK_MTU = 128;
export const MAX_LINK_MTU = 512;

export const NONCE_PREFIX_I2R = new Uint8Array([0x49, 0x32, 0x52, 0x00]);
export const NONCE_PREFIX_R2I = new Uint8Array([0x52, 0x32, 0x49, 0x00]);
export const REPLAY_WINDOW_SIZE = 64;

export const MIN_KEEPALIVE_MS = 5_000;
export const MAX_KEEPALIVE_MS = 360_000;

export const DEFAULT_CHANNEL_WINDOW = 16;
export const DEFAULT_CHANNEL_MAX_RETRIES = 5;

export const MAX_BUFFER_STREAMS = 16;
export const MAX_STREAM_ID = 16383;
export const DEFAULT_STREAM_CREDIT = 4096;
export const DEFAULT_LINK_CREDIT = 16384;

export const MAX_PENDING_HANDSHAKES = 32;
export const HANDSHAKE_TIMEOUT_PER_HOP_MS = 6_000;

export const FRAME_LINK_REQUEST = 0x01;
export const FRAME_LINK_PROOF = 0x02;
export const FRAME_LINK_RTT = 0x03;
export const FRAME_LINK_IDENTIFY = 0x04;
export const FRAME_LINK_KEEPALIVE = 0x05;
export const FRAME_LINK_TEARDOWN = 0x06;
export const FRAME_LINK_DATA = 0x07;

export const CHANNEL_SUBTYPE_MSG = 0x10;
export const CHANNEL_SUBTYPE_ACK = 0x11;

export const STREAM_MSG_DATA = 0xff00;
export const STREAM_MSG_CREDIT = 0xff01;
export const STREAM_FLAG_EOF = 0x01;

export const ENCRYPTED_HEADER_LEN = 25;
export const AEAD_TAG_LEN = 16;
export const ENCRYPTED_OVERHEAD = ENCRYPTED_HEADER_LEN + AEAD_TAG_LEN;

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

export function hkdfSha256(
  salt: Uint8Array,
  ikm: Uint8Array,
  info: Uint8Array,
  length = 32,
): Uint8Array {
  if (length < 1 || length > 255 * 32) {
    throw new ProtocolError('invalid HKDF output length');
  }
  const actualSalt = salt.length === 0 ? new Uint8Array(32) : salt;
  const prk = hmac(sha256, actualSalt, ikm);
  const okm = new Uint8Array(length);
  let t: Uint8Array = new Uint8Array(0);
  let offset = 0;
  let counter = 1;
  while (offset < length) {
    t = hmac(sha256, prk, concat(t, info, new Uint8Array([counter])));
    const take = Math.min(t.length, length - offset);
    okm.set(t.subarray(0, take), offset);
    offset += take;
    counter++;
  }
  return okm;
}

export function computeLinkId(destination: Uint8Array, requestFrame: Uint8Array): Uint8Array {
  if (destination.length !== 16) {
    throw new ProtocolError('destination must be 16 bytes');
  }
  return sha256(concat(LINK_ID_DOMAIN, new Uint8Array([0x3a]), destination, requestFrame)).slice(
    0,
    16,
  );
}

export function computeTranscriptHash(
  requestFrame: Uint8Array,
  proofBody: Uint8Array,
): Uint8Array {
  return sha256(concat(requestFrame, proofBody));
}

export function computeProofDigest(
  destination: Uint8Array,
  linkId: Uint8Array,
  transcriptHash: Uint8Array,
): Uint8Array {
  return sha256(
    concat(LINK_PROOF_DOMAIN, new Uint8Array([0x3a]), destination, linkId, transcriptHash),
  );
}

export function computeIdentifyDigest(
  linkId: Uint8Array,
  transcriptHash: Uint8Array,
): Uint8Array {
  return sha256(concat(LINK_IDENTIFY_DOMAIN, new Uint8Array([0x3a]), linkId, transcriptHash));
}

export function deriveSessionKeys(
  localEphemSec: Uint8Array,
  remoteEphemPub: Uint8Array,
  transcriptHash: Uint8Array,
): [Uint8Array, Uint8Array] {
  if (localEphemSec.length !== 32 || remoteEphemPub.length !== 32) {
    throw new ProtocolError('X25519 keys must be 32 bytes');
  }
  const shared = x25519.getSharedSecret(localEphemSec, remoteEphemPub);
  if (shared.every((b) => b === 0)) {
    throw new ProtocolError('zero X25519 shared secret');
  }
  const keyI2r = hkdfSha256(transcriptHash, shared, LINK_KEY_INFO_I2R, 32);
  const keyR2i = hkdfSha256(transcriptHash, shared, LINK_KEY_INFO_R2I, 32);
  return [keyI2r, keyR2i];
}

export function keepaliveIntervalMs(rttMs: number): number {
  const val = Math.max(Math.trunc(rttMs), 1) * 10;
  return Math.max(MIN_KEEPALIVE_MS, Math.min(MAX_KEEPALIVE_MS, val));
}

export class ReplayWindow {
  readonly size: number;
  highest: bigint | null = null;
  mask = 0n;

  constructor(size = REPLAY_WINDOW_SIZE) {
    if (size < 1 || size > 64) {
      throw new ProtocolError('replay window size must be 1..=64');
    }
    this.size = size;
  }

  check(counter: bigint): boolean {
    if (counter < 0n || counter >= 1n << 64n) return false;
    if (this.highest === null) return true;
    if (counter > this.highest) return true;
    const diff = this.highest - counter;
    if (diff >= BigInt(this.size)) return false;
    return (this.mask & (1n << diff)) === 0n;
  }

  accept(counter: bigint): void {
    if (!this.check(counter)) {
      throw new ProtocolError('replayed or stale packet counter');
    }
    if (this.highest === null) {
      this.highest = counter;
      this.mask = 1n;
      return;
    }
    if (counter > this.highest) {
      const shift = counter - this.highest;
      if (shift >= BigInt(this.size)) {
        this.mask = 1n;
      } else {
        const widthMask = (1n << BigInt(this.size)) - 1n;
        this.mask = ((this.mask << shift) | 1n) & widthMask;
      }
      this.highest = counter;
    } else {
      const diff = this.highest - counter;
      this.mask |= 1n << diff;
    }
  }
}

export class LinkRelayTable {
  readonly maxPending: number;
  readonly timeoutPerHopMs: number;
  private readonly entries = new Map<string, { prevHop: string; expiresAt: number }>();

  constructor(
    maxPending = MAX_PENDING_HANDSHAKES,
    timeoutPerHopMs = HANDSHAKE_TIMEOUT_PER_HOP_MS,
  ) {
    this.maxPending = maxPending;
    this.timeoutPerHopMs = timeoutPerHopMs;
  }

  private key(linkId: Uint8Array): string {
    if (linkId.length !== 16) throw new ProtocolError('link_id must be 16 bytes');
    return Array.from(linkId, (b) => b.toString(16).padStart(2, '0')).join('');
  }

  prune(nowMs: number): number {
    let removed = 0;
    for (const [k, v] of this.entries) {
      if (nowMs > v.expiresAt) {
        this.entries.delete(k);
        removed++;
      }
    }
    return removed;
  }

  record(linkId: Uint8Array, prevHop: string, hops: number, nowMs: number): boolean {
    const k = this.key(linkId);
    this.prune(nowMs);
    if (!this.entries.has(k) && this.entries.size >= this.maxPending) {
      return false;
    }
    const exp = nowMs + Math.max(1, Math.trunc(hops)) * this.timeoutPerHopMs;
    this.entries.set(k, { prevHop, expiresAt: exp });
    return true;
  }

  lookup(linkId: Uint8Array, nowMs: number): string | null {
    const k = this.key(linkId);
    this.prune(nowMs);
    return this.entries.get(k)?.prevHop ?? null;
  }
}

export type LinkRole = 'initiator' | 'responder';
export type LinkState = 'PENDING' | 'HANDSHAKE' | 'ACTIVE' | 'STALE' | 'CLOSED';

export type LinkEvent =
  | { kind: 'rtt'; counter: bigint; rttMs: number }
  | { kind: 'identify'; counter: bigint; signPub: Uint8Array }
  | { kind: 'keepalive'; counter: bigint; isResponse: boolean; reply: Uint8Array | null }
  | { kind: 'teardown'; counter: bigint; reason: number }
  | { kind: 'data'; counter: bigint; payload: Uint8Array };

export class ReticulumLink {
  readonly role: LinkRole;
  readonly destination: Uint8Array;
  readonly linkId: Uint8Array;
  readonly mtu: number;
  state: LinkState = 'PENDING';
  createdAtMs: number;
  lastInboundMs: number;
  staleSinceMs: number | null = null;
  rttMs = 0;
  transcriptHash: Uint8Array | null = null;
  peerSignPub: Uint8Array | null = null;
  initiatorSignPub: Uint8Array | null = null;

  private requestFrame: Uint8Array | null = null;
  private ephemSec: Uint8Array | null = null;
  private sendKey: Uint8Array | null = null;
  private recvKey: Uint8Array | null = null;
  private sendCounter = 0n;
  private readonly replay = new ReplayWindow(REPLAY_WINDOW_SIZE);
  private proofSentAtMs: number | null = null;

  constructor(
    role: LinkRole,
    destination: Uint8Array,
    linkId: Uint8Array,
    mtu: number,
    nowMs: number,
  ) {
    this.role = role;
    this.destination = destination;
    this.linkId = linkId;
    this.mtu = mtu;
    this.createdAtMs = nowMs;
    this.lastInboundMs = nowMs;
  }

  maxPlaintextLen(): number {
    return this.mtu - ENCRYPTED_OVERHEAD;
  }

  keepaliveMs(): number {
    return keepaliveIntervalMs(this.rttMs);
  }

  private eraseKeys(): void {
    this.ephemSec?.fill(0);
    this.sendKey?.fill(0);
    this.recvKey?.fill(0);
    this.ephemSec = null;
    this.sendKey = null;
    this.recvKey = null;
  }

  static initiate(
    destination: Uint8Array,
    responderSignPub: Uint8Array,
    ephemSec: Uint8Array,
    nonce: Uint8Array,
    nowMs: number,
    mtu = DEFAULT_LINK_MTU,
    suites: number[] = [CIPHER_SUITE_X25519_CHACHA20_POLY1305],
  ): [ReticulumLink, Uint8Array] {
    if (destination.length !== 16) throw new ProtocolError('destination must be 16 bytes');
    if (responderSignPub.length !== 32) throw new ProtocolError('responderSignPub must be 32 bytes');
    if (ephemSec.length !== 32) throw new ProtocolError('ephemSec must be 32 bytes');
    if (nonce.length !== 16) throw new ProtocolError('nonce must be 16 bytes');
    if (mtu < MIN_LINK_MTU || mtu > MAX_LINK_MTU) throw new ProtocolError('mtu out of range');
    if (suites.length === 0 || !suites.includes(CIPHER_SUITE_X25519_CHACHA20_POLY1305)) {
      throw new ProtocolError('unsupported cipher suite list');
    }
    const ephemPub = box.publicKey(ephemSec);
    const req = concat(
      new Uint8Array([FRAME_LINK_REQUEST]),
      destination,
      ephemPub,
      nonce,
      writeU16BE(mtu),
      new Uint8Array([suites.length, ...suites]),
    );
    const linkId = computeLinkId(destination, req);
    const link = new ReticulumLink('initiator', destination.slice(), linkId, mtu, nowMs);
    link.state = 'HANDSHAKE';
    link.peerSignPub = responderSignPub.slice();
    link.requestFrame = req;
    link.ephemSec = ephemSec.slice();
    return [link, req];
  }

  static respond(
    destination: Uint8Array,
    responderSignSec: Uint8Array,
    ephemSec: Uint8Array,
    requestFrame: Uint8Array,
    nowMs: number,
  ): [ReticulumLink, Uint8Array] {
    if (destination.length !== 16) throw new ProtocolError('destination must be 16 bytes');
    if (ephemSec.length !== 32) throw new ProtocolError('ephemSec must be 32 bytes');
    if (requestFrame.length < 68 || requestFrame[0] !== FRAME_LINK_REQUEST) {
      throw new ProtocolError('invalid LINK_REQUEST frame');
    }
    if (!bytesEqual(requestFrame.subarray(1, 17), destination)) {
      throw new ProtocolError('LINK_REQUEST destination mismatch');
    }
    const initEphemPub = requestFrame.subarray(17, 49);
    const mtu = readU16BE(requestFrame, 65);
    const suiteCount = requestFrame[67]!;
    if (requestFrame.length !== 68 + suiteCount || suiteCount === 0) {
      throw new ProtocolError('malformed LINK_REQUEST suites');
    }
    if (mtu < MIN_LINK_MTU || mtu > MAX_LINK_MTU) {
      throw new ProtocolError('LINK_REQUEST mtu out of range');
    }
    const suites = requestFrame.subarray(68);
    if (!suites.includes(CIPHER_SUITE_X25519_CHACHA20_POLY1305)) {
      throw new ProtocolError('no supported cipher suite offered');
    }

    const linkId = computeLinkId(destination, requestFrame);
    const respEphemPub = box.publicKey(ephemSec);
    const proofBody = concat(
      new Uint8Array([FRAME_LINK_PROOF]),
      linkId,
      respEphemPub,
      new Uint8Array([CIPHER_SUITE_X25519_CHACHA20_POLY1305]),
    );
    const transcriptHash = computeTranscriptHash(requestFrame, proofBody);
    const digest = computeProofDigest(destination, linkId, transcriptHash);
    const sig = crypto.sign(crypto.ED25519, digest, responderSignSec).signature;
    const proofFrame = concat(proofBody, sig);

    const ephemBuf = ephemSec.slice();
    let keyI2r: Uint8Array;
    let keyR2i: Uint8Array;
    try {
      [keyI2r, keyR2i] = deriveSessionKeys(ephemBuf, initEphemPub, transcriptHash);
    } finally {
      ephemBuf.fill(0);
    }

    const link = new ReticulumLink('responder', destination.slice(), linkId, mtu, nowMs);
    link.state = 'HANDSHAKE';
    link.transcriptHash = transcriptHash;
    link.sendKey = keyR2i;
    link.recvKey = keyI2r;
    link.proofSentAtMs = nowMs;
    return [link, proofFrame];
  }

  handleProof(proofFrame: Uint8Array, nowMs: number): Uint8Array {
    if (this.role !== 'initiator' || this.state !== 'HANDSHAKE') {
      throw new ProtocolError('unexpected LINK_PROOF');
    }
    if (proofFrame.length !== 114 || proofFrame[0] !== FRAME_LINK_PROOF) {
      throw new ProtocolError('invalid LINK_PROOF frame');
    }
    if (!bytesEqual(proofFrame.subarray(1, 17), this.linkId)) {
      throw new ProtocolError('LINK_PROOF link_id mismatch');
    }
    const respEphemPub = proofFrame.subarray(17, 49);
    if (proofFrame[49] !== CIPHER_SUITE_X25519_CHACHA20_POLY1305) {
      throw new ProtocolError('unsupported cipher suite in LINK_PROOF');
    }
    const sig = proofFrame.subarray(50, 114);
    const proofBody = proofFrame.subarray(0, 50);
    const transcriptHash = computeTranscriptHash(this.requestFrame!, proofBody);
    const digest = computeProofDigest(this.destination, this.linkId, transcriptHash);
    if (!crypto.verify(crypto.ED25519, digest, sig, this.peerSignPub!)) {
      throw new ProtocolError('invalid LINK_PROOF signature');
    }

    const ephem = this.ephemSec!;
    let keyI2r: Uint8Array;
    let keyR2i: Uint8Array;
    try {
      [keyI2r, keyR2i] = deriveSessionKeys(ephem, respEphemPub, transcriptHash);
    } finally {
      ephem.fill(0);
      this.ephemSec = null;
    }

    this.transcriptHash = transcriptHash;
    this.sendKey = keyI2r;
    this.recvKey = keyR2i;
    this.rttMs = Math.max(0, Math.trunc(nowMs) - this.createdAtMs);
    this.lastInboundMs = nowMs;
    this.state = 'ACTIVE';
    return this.encryptFrame(FRAME_LINK_RTT, writeU32BE(this.rttMs));
  }

  private encryptFrame(kind: number, plaintext: Uint8Array): Uint8Array {
    if (!this.sendKey || this.state === 'CLOSED') {
      throw new ProtocolError('link has no active session key');
    }
    if (this.sendCounter >= 1n << 64n) {
      throw new ProtocolError('send counter exhausted; open a new link');
    }
    if (plaintext.length > this.maxPlaintextLen()) {
      throw new ProtocolError('payload exceeds link MTU');
    }
    const counter = this.sendCounter;
    this.sendCounter += 1n;
    const prefix = this.role === 'initiator' ? NONCE_PREFIX_I2R : NONCE_PREFIX_R2I;
    const counterBytes = writeU64BE(counter);
    const nonce = concat(prefix, counterBytes);
    const aad = concat(new Uint8Array([kind]), this.linkId, counterBytes);
    const ct = chacha20poly1305(this.sendKey, nonce, aad).encrypt(plaintext);
    return concat(aad, ct);
  }

  private decryptFrame(frame: Uint8Array): [number, bigint, Uint8Array] {
    if (!this.recvKey || this.state === 'CLOSED') {
      throw new ProtocolError('link is closed');
    }
    if (frame.length < ENCRYPTED_OVERHEAD) {
      throw new ProtocolError('encrypted frame too short');
    }
    const kind = frame[0]!;
    if (!bytesEqual(frame.subarray(1, 17), this.linkId)) {
      throw new ProtocolError('frame link_id mismatch');
    }
    const counter = readU64BE(frame, 17);
    if (!this.replay.check(counter)) {
      throw new ProtocolError('replayed or stale frame counter');
    }
    const prefix = this.role === 'initiator' ? NONCE_PREFIX_R2I : NONCE_PREFIX_I2R;
    const nonce = concat(prefix, frame.subarray(17, 25));
    const aad = frame.subarray(0, 25);
    let pt: Uint8Array;
    try {
      pt = chacha20poly1305(this.recvKey, nonce, aad).decrypt(frame.subarray(25));
    } catch {
      throw new ProtocolError('frame authentication failed');
    }
    this.replay.accept(counter);
    return [kind, counter, pt];
  }

  sendIdentify(signSec: Uint8Array): Uint8Array {
    if (this.role !== 'initiator' || this.state !== 'ACTIVE') {
      throw new ProtocolError('LINK_IDENTIFY requires active initiator link');
    }
    const pub = crypto.publicKey(crypto.ED25519, signSec);
    const digest = computeIdentifyDigest(this.linkId, this.transcriptHash!);
    const sig = crypto.sign(crypto.ED25519, digest, signSec).signature;
    return this.encryptFrame(FRAME_LINK_IDENTIFY, concat(pub, sig));
  }

  sendData(payload: Uint8Array): Uint8Array {
    if (this.state !== 'ACTIVE') {
      throw new ProtocolError('cannot send LINK_DATA before link is ACTIVE');
    }
    return this.encryptFrame(FRAME_LINK_DATA, payload);
  }

  sendKeepalive(isResponse = false): Uint8Array {
    if (this.state !== 'ACTIVE' && this.state !== 'STALE') {
      throw new ProtocolError('cannot send keepalive on non-active link');
    }
    return this.encryptFrame(FRAME_LINK_KEEPALIVE, new Uint8Array([isResponse ? 1 : 0]));
  }

  close(reason = 0): Uint8Array {
    if (this.state === 'CLOSED') {
      throw new ProtocolError('link already closed');
    }
    const frame = this.sendKey
      ? this.encryptFrame(FRAME_LINK_TEARDOWN, new Uint8Array([reason & 0xff]))
      : new Uint8Array(0);
    this.eraseKeys();
    this.state = 'CLOSED';
    return frame;
  }

  forceClose(): void {
    this.eraseKeys();
    this.state = 'CLOSED';
  }

  handleFrame(frame: Uint8Array, nowMs: number): LinkEvent {
    if (this.state === 'CLOSED') {
      throw new ProtocolError('link is closed');
    }
    const [kind, counter, pt] = this.decryptFrame(frame);
    this.lastInboundMs = nowMs;
    if (this.state === 'STALE') {
      this.state = 'ACTIVE';
      this.staleSinceMs = null;
    }

    if (kind === FRAME_LINK_RTT) {
      if (this.role !== 'responder' || this.state !== 'HANDSHAKE') {
        throw new ProtocolError('unexpected LINK_RTT');
      }
      if (pt.length !== 4) throw new ProtocolError('invalid LINK_RTT payload');
      const reported = readU32BE(pt, 0);
      const local = Math.max(0, Math.trunc(nowMs) - (this.proofSentAtMs ?? nowMs));
      this.rttMs = Math.max(local, reported);
      this.state = 'ACTIVE';
      return { kind: 'rtt', counter, rttMs: this.rttMs };
    }

    if (this.state !== 'ACTIVE') {
      throw new ProtocolError('application frame received before link activation');
    }

    if (kind === FRAME_LINK_IDENTIFY) {
      if (this.role !== 'responder' || pt.length !== 96) {
        throw new ProtocolError('invalid LINK_IDENTIFY frame');
      }
      const pub = pt.slice(0, 32);
      const sig = pt.subarray(32, 96);
      const digest = computeIdentifyDigest(this.linkId, this.transcriptHash!);
      if (!crypto.verify(crypto.ED25519, digest, sig, pub)) {
        throw new ProtocolError('invalid LINK_IDENTIFY signature');
      }
      this.initiatorSignPub = pub;
      return { kind: 'identify', counter, signPub: pub };
    }

    if (kind === FRAME_LINK_KEEPALIVE) {
      if (pt.length !== 1 || (pt[0] !== 0 && pt[0] !== 1)) {
        throw new ProtocolError('invalid LINK_KEEPALIVE payload');
      }
      const isResponse = pt[0] === 1;
      const reply = isResponse ? null : this.sendKeepalive(true);
      return { kind: 'keepalive', counter, isResponse, reply };
    }

    if (kind === FRAME_LINK_TEARDOWN) {
      if (pt.length !== 1) throw new ProtocolError('invalid LINK_TEARDOWN payload');
      this.eraseKeys();
      this.state = 'CLOSED';
      return { kind: 'teardown', counter, reason: pt[0]! };
    }

    if (kind === FRAME_LINK_DATA) {
      return { kind: 'data', counter, payload: pt };
    }

    throw new ProtocolError(`unknown encrypted frame kind: ${kind}`);
  }

  tick(nowMs: number): Uint8Array[] {
    const interval = this.keepaliveMs();
    if (this.state === 'ACTIVE') {
      if (nowMs - this.lastInboundMs >= 2 * interval) {
        this.state = 'STALE';
        this.staleSinceMs = nowMs;
        return [this.sendKeepalive(false)];
      }
      return [];
    }
    if (this.state === 'STALE') {
      if (this.staleSinceMs !== null && nowMs - this.staleSinceMs >= interval) {
        this.eraseKeys();
        this.state = 'CLOSED';
      }
      return [];
    }
    return [];
  }
}

export class LinkChannel {
  readonly link: ReticulumLink;
  readonly window: number;
  readonly maxRetries: number;
  private nextSendSeq = 0;
  private nextRecvSeq = 0;
  readonly unacked = new Map<
    number,
    { msgType: number; payload: Uint8Array; sentAt: number; retries: number }
  >();
  private readonly received = new Map<number, { msgType: number; payload: Uint8Array }>();
  private readonly reorder = new Map<number, { msgType: number; payload: Uint8Array }>();

  constructor(
    link: ReticulumLink,
    window = DEFAULT_CHANNEL_WINDOW,
    maxRetries = DEFAULT_CHANNEL_MAX_RETRIES,
  ) {
    if (window < 1) throw new ProtocolError('channel window must be >= 1');
    this.link = link;
    this.window = window;
    this.maxRetries = maxRetries;
  }

  private baseRtoMs(): number {
    return Math.max(this.link.rttMs * 2, 100);
  }

  send(msgType: number, payload: Uint8Array, nowMs: number): [number, Uint8Array] {
    if (msgType < 0 || msgType > 0xffff) throw new ProtocolError('msgType must be 0..=65535');
    if (this.unacked.size >= this.window) throw new ProtocolError('channel send window full');
    const seq = this.nextSendSeq++;
    const wire = concat(
      new Uint8Array([CHANNEL_SUBTYPE_MSG]),
      writeU16BE(msgType),
      writeU32BE(seq),
      payload,
    );
    const frame = this.link.sendData(wire);
    this.unacked.set(seq, { msgType, payload: payload.slice(), sentAt: nowMs, retries: 0 });
    return [seq, frame];
  }

  receivePayload(
    data: Uint8Array,
  ): [Array<{ seq: number; msgType: number; payload: Uint8Array }>, Uint8Array[]] {
    if (data.length === 0) throw new ProtocolError('empty channel payload');
    if (data[0] === CHANNEL_SUBTYPE_ACK) {
      if (data.length !== 5) throw new ProtocolError('invalid CHANNEL_ACK');
      const seq = readU32BE(data, 1);
      this.unacked.delete(seq);
      return [[], []];
    }
    if (data[0] !== CHANNEL_SUBTYPE_MSG || data.length < 7) {
      throw new ProtocolError('invalid CHANNEL_MSG');
    }
    const msgType = readU16BE(data, 1);
    const seq = readU32BE(data, 3);
    const payload = data.slice(7);

    const prev = this.received.get(seq);
    if (prev !== undefined) {
      if (prev.msgType === msgType && bytesEqual(prev.payload, payload)) {
        const ack = this.link.sendData(
          concat(new Uint8Array([CHANNEL_SUBTYPE_ACK]), writeU32BE(seq)),
        );
        return [[], [ack]];
      }
      this.link.forceClose();
      throw new ProtocolError('conflicting duplicate channel sequence');
    }

    if (seq < this.nextRecvSeq) {
      this.link.forceClose();
      throw new ProtocolError('stale unknown sequence');
    }
    if (seq >= this.nextRecvSeq + this.window) {
      throw new ProtocolError('channel sequence outside receive window');
    }

    this.received.set(seq, { msgType, payload });
    this.reorder.set(seq, { msgType, payload });
    const ack = this.link.sendData(concat(new Uint8Array([CHANNEL_SUBTYPE_ACK]), writeU32BE(seq)));

    const delivered: Array<{ seq: number; msgType: number; payload: Uint8Array }> = [];
    while (this.reorder.has(this.nextRecvSeq)) {
      const entry = this.reorder.get(this.nextRecvSeq)!;
      this.reorder.delete(this.nextRecvSeq);
      delivered.push({ seq: this.nextRecvSeq, msgType: entry.msgType, payload: entry.payload });
      this.nextRecvSeq++;
    }
    return [delivered, [ack]];
  }

  tick(nowMs: number): Uint8Array[] {
    if (this.link.state === 'CLOSED') return [];
    const baseRto = this.baseRtoMs();
    const seqs = Array.from(this.unacked.keys()).sort((a, b) => a - b);
    const outbound: Uint8Array[] = [];
    for (const seq of seqs) {
      const entry = this.unacked.get(seq)!;
      const rto = baseRto * (1 << Math.min(entry.retries, 30));
      if (nowMs - entry.sentAt >= rto) {
        if (entry.retries >= this.maxRetries) {
          this.link.forceClose();
          return [];
        }
        const wire = concat(
          new Uint8Array([CHANNEL_SUBTYPE_MSG]),
          writeU16BE(entry.msgType),
          writeU32BE(seq),
          entry.payload,
        );
        outbound.push(this.link.sendData(wire));
        this.unacked.set(seq, { ...entry, sentAt: nowMs, retries: entry.retries + 1 });
      }
    }
    return outbound;
  }
}

export class BufferMux {
  readonly channel: LinkChannel;
  readonly streamCredit: number;
  readonly linkCredit: number;
  readonly maxStreams: number;
  private readonly sendCredit = new Map<number, number>();
  private readonly recvBuf = new Map<number, number[]>();
  private readonly recvEof = new Map<number, boolean>();
  private readonly sendEof = new Map<number, boolean>();
  private linkSendCredit: number;
  private linkRecvUsed = 0;

  constructor(
    channel: LinkChannel,
    streamCredit = DEFAULT_STREAM_CREDIT,
    linkCredit = DEFAULT_LINK_CREDIT,
    maxStreams = MAX_BUFFER_STREAMS,
  ) {
    this.channel = channel;
    this.streamCredit = streamCredit;
    this.linkCredit = linkCredit;
    this.maxStreams = maxStreams;
    this.linkSendCredit = linkCredit;
  }

  private activeStreamCount(): number {
    const ids = new Set<number>([...this.sendCredit.keys(), ...this.recvBuf.keys()]);
    return ids.size;
  }

  openStream(streamId: number): void {
    if (streamId < 0 || streamId > MAX_STREAM_ID) {
      throw new ProtocolError('stream_id out of range 0..=16383');
    }
    const exists = this.sendCredit.has(streamId) || this.recvBuf.has(streamId);
    if (!exists && this.activeStreamCount() >= this.maxStreams) {
      throw new ProtocolError('max active buffer streams reached');
    }
    if (!this.sendCredit.has(streamId)) this.sendCredit.set(streamId, this.streamCredit);
    if (!this.recvBuf.has(streamId)) this.recvBuf.set(streamId, []);
    if (!this.recvEof.has(streamId)) this.recvEof.set(streamId, false);
    if (!this.sendEof.has(streamId)) this.sendEof.set(streamId, false);
  }

  write(streamId: number, data: Uint8Array, nowMs: number, eof = false): Uint8Array[] {
    if (streamId < 0 || streamId > MAX_STREAM_ID) {
      throw new ProtocolError('stream_id out of range');
    }
    if (!this.sendCredit.has(streamId)) this.openStream(streamId);
    if (this.sendEof.get(streamId)) throw new ProtocolError('cannot write after EOF');
    const sc = this.sendCredit.get(streamId)!;
    if (data.length > sc || data.length > this.linkSendCredit) {
      throw new ProtocolError('stream or link credit exceeded');
    }
    const maxChunk = this.channel.link.maxPlaintextLen() - 10;
    if (maxChunk < 1) throw new ProtocolError('MTU too small for BufferMux');
    const chunks: Uint8Array[] = [];
    if (data.length === 0) {
      chunks.push(new Uint8Array(0));
    } else {
      for (let i = 0; i < data.length; i += maxChunk) {
        chunks.push(data.subarray(i, Math.min(i + maxChunk, data.length)));
      }
    }
    if (this.channel.unacked.size + chunks.length > this.channel.window) {
      throw new ProtocolError('channel window insufficient for stream write');
    }
    const frames: Uint8Array[] = [];
    for (let i = 0; i < chunks.length; i++) {
      const flags = eof && i === chunks.length - 1 ? STREAM_FLAG_EOF : 0;
      const wire = concat(writeU16BE(streamId), new Uint8Array([flags]), chunks[i]!);
      const [, frame] = this.channel.send(STREAM_MSG_DATA, wire, nowMs);
      frames.push(frame);
    }
    this.sendCredit.set(streamId, sc - data.length);
    this.linkSendCredit -= data.length;
    if (eof) this.sendEof.set(streamId, true);
    return frames;
  }

  onChannelMessage(msgType: number, payload: Uint8Array): void {
    if (msgType === STREAM_MSG_DATA) {
      if (payload.length < 3) throw new ProtocolError('invalid STREAM_DATA');
      const streamId = readU16BE(payload, 0);
      const flags = payload[2]!;
      const chunk = payload.subarray(3);
      if (streamId > MAX_STREAM_ID) throw new ProtocolError('stream_id out of range');
      if (!this.recvBuf.has(streamId) && this.activeStreamCount() >= this.maxStreams) {
        throw new ProtocolError('max active buffer streams reached');
      }
      if (this.recvEof.get(streamId)) throw new ProtocolError('data received after stream EOF');
      const curLen = this.recvBuf.get(streamId)?.length ?? 0;
      if (curLen + chunk.length > this.streamCredit) {
        throw new ProtocolError('inbound stream credit exceeded');
      }
      if (this.linkRecvUsed + chunk.length > this.linkCredit) {
        throw new ProtocolError('inbound link credit exceeded');
      }
      if (!this.sendCredit.has(streamId)) this.sendCredit.set(streamId, this.streamCredit);
      if (!this.sendEof.has(streamId)) this.sendEof.set(streamId, false);
      let buf = this.recvBuf.get(streamId);
      if (!buf) {
        buf = [];
        this.recvBuf.set(streamId, buf);
      }
      for (let i = 0; i < chunk.length; i++) buf.push(chunk[i]!);
      this.linkRecvUsed += chunk.length;
      if ((flags & STREAM_FLAG_EOF) !== 0) {
        this.recvEof.set(streamId, true);
      } else if (!this.recvEof.has(streamId)) {
        this.recvEof.set(streamId, false);
      }
      return;
    }
    if (msgType === STREAM_MSG_CREDIT) {
      if (payload.length !== 6) throw new ProtocolError('invalid STREAM_CREDIT');
      const streamId = readU16BE(payload, 0);
      const delta = readU32BE(payload, 2);
      const sc = this.sendCredit.get(streamId);
      if (sc === undefined) throw new ProtocolError('credit for unknown stream');
      this.sendCredit.set(streamId, Math.min(this.streamCredit, sc + delta));
      this.linkSendCredit = Math.min(this.linkCredit, this.linkSendCredit + delta);
      return;
    }
    throw new ProtocolError(`unexpected BufferMux msg_type: ${msgType}`);
  }

  read(streamId: number, maxBytes: number, nowMs: number): [Uint8Array, boolean, Uint8Array[]] {
    const buf = this.recvBuf.get(streamId);
    if (!buf) throw new ProtocolError('unknown stream_id');
    if (maxBytes < 0) throw new ProtocolError('maxBytes must be >= 0');
    const n = Math.min(buf.length, maxBytes);
    const out = new Uint8Array(buf.splice(0, n));
    this.linkRecvUsed -= n;
    const eof = (this.recvEof.get(streamId) ?? false) && buf.length === 0;
    const frames: Uint8Array[] = [];
    if (n > 0) {
      const wire = concat(writeU16BE(streamId), writeU32BE(n));
      const [, frame] = this.channel.send(STREAM_MSG_CREDIT, wire, nowMs);
      frames.push(frame);
    }
    return [out, eof, frames];
  }
}
