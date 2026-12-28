/** Reticulum signed announces, multi-hop path table, and transport relays (SPEC/features/channel-reticulum-transport.md). */

import { sha256 } from '@noble/hashes/sha2.js';

import {
  type JsonValue,
  bytesToHex,
  canonicalBytes,
  hexToBytes,
} from './canonical.ts';
import * as crypto from './crypto.ts';
import { ProtocolError } from './errors.ts';
import { LinkMesh } from './hybrid.ts';

const encoder = new TextEncoder();

export const ANNOUNCE_DOMAIN = encoder.encode('channel.reticulum.announce');
export const MAX_HOPS = 16;
export const DEFAULT_ANNOUNCE_TTL = 3600;

const HEX32 = /^[0-9a-f]{32}$/;
const HEX64 = /^[0-9a-f]{64}$/;
const HEX128 = /^[0-9a-f]{128}$/;

export interface SignedAnnounce {
  box_pub: string;
  destination: string;
  expires_at: number;
  hops: number;
  segment: 'auto' | 'rnode';
  sign_pub: string;
  signature: string;
  timestamp: number;
}

export interface PathEntry {
  box_pub: string;
  destination: string;
  expires_at: number;
  hops: number;
  next_hop: string;
  segment: 'auto' | 'rnode';
  sign_pub: string;
  timestamp: number;
}

export interface PathRequest {
  destination: string;
  kind: 'path_request';
  request_id: string;
  requester: string;
}

export interface PathResponse {
  box_pub: string;
  destination: string;
  expires_at: number;
  hops: number;
  kind: 'path_response';
  relay: string;
  request_id: string;
  segment: 'auto' | 'rnode';
  sign_pub: string;
  timestamp: number;
}

export interface ForwardDecision {
  action: 'deliver' | 'forward' | 'drop';
  next_hop: string;
  reason: string;
  segment: string;
}

export interface BridgeRouteResult {
  action: string;
  envelope_id: string;
  gateway: string;
  next_hop: string;
  routed: boolean;
}

function isNonNegInt(value: unknown): value is number {
  return typeof value === 'number' && Number.isSafeInteger(value) && value >= 0;
}

function isSegment(value: unknown): value is 'auto' | 'rnode' {
  return value === 'auto' || value === 'rnode';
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

export function announceDigest(
  destination: string,
  signPub: string,
  boxPub: string,
  timestamp: number,
  expiresAt: number,
): Uint8Array {
  const body = {
    box_pub: boxPub,
    destination,
    expires_at: expiresAt,
    sign_pub: signPub,
    timestamp,
  };
  return sha256(
    concatBytes(ANNOUNCE_DOMAIN, encoder.encode(':'), canonicalBytes(body)),
  );
}

export function createAnnounce(
  destination: string,
  signSec: Uint8Array,
  boxPub: string,
  segment: 'auto' | 'rnode',
  timestamp: number,
  ttl = DEFAULT_ANNOUNCE_TTL,
): SignedAnnounce {
  if (typeof destination !== 'string' || !HEX32.test(destination)) {
    throw new ProtocolError('destination must be 32 lowercase hex');
  }
  if (typeof boxPub !== 'string' || !HEX64.test(boxPub)) {
    throw new ProtocolError('box_pub must be 64 lowercase hex');
  }
  if (!isSegment(segment)) {
    throw new ProtocolError('segment must be auto or rnode');
  }
  if (!isNonNegInt(timestamp) || !isNonNegInt(ttl) || ttl < 1) {
    throw new ProtocolError('invalid timestamp or ttl');
  }
  const expiresAt = timestamp + ttl;
  const signPub = crypto.publicKeyHex(crypto.ED25519, signSec);
  const msg32 = announceDigest(destination, signPub, boxPub, timestamp, expiresAt);
  const sig = crypto.sign(crypto.ED25519, msg32, signSec);
  return {
    box_pub: boxPub,
    destination,
    expires_at: expiresAt,
    hops: 0,
    segment,
    sign_pub: signPub,
    signature: bytesToHex(sig.signature),
    timestamp,
  };
}

export function verifyAnnounce(announce: SignedAnnounce, now: number): boolean {
  if (!announce || typeof announce !== 'object' || !isNonNegInt(now)) return false;
  if (
    !HEX32.test(announce.destination) ||
    !HEX64.test(announce.sign_pub) ||
    !HEX64.test(announce.box_pub) ||
    !HEX128.test(announce.signature) ||
    !isSegment(announce.segment) ||
    !isNonNegInt(announce.hops) ||
    announce.hops > MAX_HOPS ||
    !isNonNegInt(announce.timestamp) ||
    !isNonNegInt(announce.expires_at) ||
    announce.expires_at <= announce.timestamp ||
    now > announce.expires_at
  ) {
    return false;
  }
  const msg32 = announceDigest(
    announce.destination,
    announce.sign_pub,
    announce.box_pub,
    announce.timestamp,
    announce.expires_at,
  );
  return crypto.verify(
    crypto.ED25519,
    msg32,
    hexToBytes(announce.signature),
    hexToBytes(announce.sign_pub),
  );
}

export function forwardAnnounce(
  announce: SignedAnnounce,
  nextSegment: 'auto' | 'rnode',
  now: number,
): SignedAnnounce | null {
  if (!isSegment(nextSegment) || !verifyAnnounce(announce, now)) return null;
  const nextHops = announce.hops + 1;
  if (nextHops > MAX_HOPS) return null;
  return { ...announce, hops: nextHops, segment: nextSegment };
}

export function pathRequest(
  destination: string,
  requester: string,
  requestId: string,
): PathRequest {
  if (typeof destination !== 'string' || !HEX32.test(destination)) {
    throw new ProtocolError('destination must be 32 lowercase hex');
  }
  if (typeof requester !== 'string' || !HEX32.test(requester)) {
    throw new ProtocolError('requester must be 32 lowercase hex');
  }
  if (typeof requestId !== 'string' || requestId.length === 0) {
    throw new ProtocolError('request_id must be non-empty');
  }
  return {
    destination,
    kind: 'path_request',
    request_id: requestId,
    requester,
  };
}

export class PathTable {
  private map = new Map<string, PathEntry>();

  ingest(announce: SignedAnnounce, viaHop: string, now: number): boolean {
    if (!verifyAnnounce(announce, now) || !HEX32.test(viaHop)) return false;
    if (announce.hops === 0 && viaHop !== announce.destination) return false;

    const existing = this.map.get(announce.destination);
    let replace = false;
    if (existing === undefined || now > existing.expires_at) {
      replace = true;
    } else if (announce.hops < existing.hops) {
      replace = true;
    } else if (announce.hops === existing.hops) {
      if (announce.timestamp > existing.timestamp) {
        replace = true;
      } else if (
        announce.timestamp === existing.timestamp &&
        viaHop < existing.next_hop
      ) {
        replace = true;
      }
    }
    if (!replace) return false;

    this.map.set(announce.destination, {
      box_pub: announce.box_pub,
      destination: announce.destination,
      expires_at: announce.expires_at,
      hops: announce.hops,
      next_hop: viaHop,
      segment: announce.segment,
      sign_pub: announce.sign_pub,
      timestamp: announce.timestamp,
    });
    return true;
  }

  lookup(destination: string, now: number): PathEntry | null {
    if (!HEX32.test(destination)) return null;
    const entry = this.map.get(destination);
    if (!entry || now > entry.expires_at) return null;
    return { ...entry };
  }

  prune(now: number): number {
    let removed = 0;
    for (const [k, v] of this.map.entries()) {
      if (now > v.expires_at) {
        this.map.delete(k);
        removed += 1;
      }
    }
    return removed;
  }

  entries(now: number): PathEntry[] {
    const out: PathEntry[] = [];
    for (const v of this.map.values()) {
      if (now <= v.expires_at) out.push({ ...v });
    }
    out.sort((a, b) =>
      a.destination < b.destination ? -1 : a.destination > b.destination ? 1 : 0,
    );
    return out;
  }

  pathResponse(
    request: PathRequest,
    now: number,
    relayId: string,
    outSegment: 'auto' | 'rnode',
  ): PathResponse | null {
    if (
      !request ||
      request.kind !== 'path_request' ||
      !HEX32.test(relayId) ||
      !isSegment(outSegment) ||
      !request.request_id
    ) {
      return null;
    }
    const entry = this.lookup(request.destination, now);
    if (!entry || entry.hops + 1 > MAX_HOPS) return null;
    return {
      box_pub: entry.box_pub,
      destination: entry.destination,
      expires_at: entry.expires_at,
      hops: entry.hops + 1,
      kind: 'path_response',
      relay: relayId,
      request_id: request.request_id,
      segment: outSegment,
      sign_pub: entry.sign_pub,
      timestamp: entry.timestamp,
    };
  }
}

export class TransportRelay {
  readonly relayId: string;
  readonly table: PathTable;
  private seen = new Set<string>();

  constructor(relayId: string, table?: PathTable) {
    if (!HEX32.test(relayId)) {
      throw new ProtocolError('relay_id must be 32 lowercase hex');
    }
    this.relayId = relayId;
    this.table = table ?? new PathTable();
  }

  forward(packetId: string, destination: string, now: number): ForwardDecision {
    if (!packetId) throw new ProtocolError('packet_id must be non-empty');
    if (this.seen.has(packetId)) {
      return { action: 'drop', next_hop: '', reason: 'duplicate', segment: '' };
    }
    const entry = this.table.lookup(destination, now);
    if (!entry) {
      return { action: 'drop', next_hop: '', reason: 'no_path', segment: '' };
    }
    this.seen.add(packetId);
    if (entry.hops === 0) {
      return {
        action: 'deliver',
        next_hop: destination,
        reason: '',
        segment: entry.segment,
      };
    }
    return {
      action: 'forward',
      next_hop: entry.next_hop,
      reason: '',
      segment: entry.segment,
    };
  }
}

export class ReticulumMeshBridge {
  readonly relay: TransportRelay;
  private gateways = new Map<string, string>();

  constructor(relay: TransportRelay) {
    this.relay = relay;
  }

  registerGateway(destination: string, meshAddr: string): void {
    if (!HEX32.test(destination)) {
      throw new ProtocolError('destination must be 32 lowercase hex');
    }
    if (!meshAddr) throw new ProtocolError('mesh_addr must be non-empty');
    this.gateways.set(destination, meshAddr);
  }

  routeGossip(
    mesh: LinkMesh,
    srcMeshAddr: string,
    destination: string,
    packetId: string,
    typeName: string,
    data: JsonValue,
    now: number,
  ): BridgeRouteResult {
    const decision = this.relay.forward(packetId, destination, now);
    if (decision.action === 'drop') {
      return {
        action: 'drop',
        envelope_id: '',
        gateway: '',
        next_hop: '',
        routed: false,
      };
    }
    const gateway = this.gateways.get(decision.next_hop) ?? '';
    const envId = mesh.gossip(srcMeshAddr, typeName, data);
    if (!envId) {
      return {
        action: 'drop',
        envelope_id: '',
        gateway,
        next_hop: decision.next_hop,
        routed: false,
      };
    }
    return {
      action: decision.action,
      envelope_id: envId,
      gateway,
      next_hop: decision.next_hop,
      routed: true,
    };
  }
}
