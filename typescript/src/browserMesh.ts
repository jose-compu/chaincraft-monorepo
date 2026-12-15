/** Browser mesh over a string link — SPEC/features/channel-browser.md. */

import type { JsonValue } from './canonical.ts';
import { parseAddress } from './channel.ts';
import { Envelope } from './envelope.ts';
import { CanonicalError, ProtocolError } from './errors.ts';
import type { RelayItem } from './peer.ts';

export const MAX_LINK_BYTES = 65507;

export class MemoryLink {
  private peer: MemoryLink | undefined;
  private sink: ((text: string) => void) | undefined;
  readonly pending: string[] = [];

  constructor(sink?: (text: string) => void) {
    this.sink = sink;
  }

  static pair(a: MemoryLink, b: MemoryLink): void {
    a.peer = b;
    b.peer = a;
  }

  send(text: string): void {
    if (this.sink !== undefined) {
      this.sink(text);
    } else if (this.peer !== undefined) {
      this.peer.pending.push(text);
    }
  }
}

export class BrowserMesh {
  private readonly order: string[] = [];
  private readonly links = new Map<string, MemoryLink>();
  private readonly inbox = new Map<string, RelayItem[]>();
  private readonly seen = new Set<string>();

  join(addr: string): boolean {
    const parsed = parseAddress(addr);
    if (!parsed.ok || parsed.scheme !== 'webrtc') return false;
    if (this.inbox.has(parsed.canonical)) return false;
    this.order.push(parsed.canonical);
    this.inbox.set(parsed.canonical, []);
    return true;
  }

  attach(addr: string, link: MemoryLink): boolean {
    const parsed = parseAddress(addr);
    if (!parsed.ok || !this.inbox.has(parsed.canonical)) return false;
    if (this.links.has(parsed.canonical)) return false;
    this.links.set(parsed.canonical, link);
    return true;
  }

  send(local: string, typeName: string, data: JsonValue): string | undefined {
    const parsed = parseAddress(local);
    if (!parsed.ok || !this.inbox.has(parsed.canonical)) return undefined;
    const link = this.links.get(parsed.canonical);
    if (link === undefined) return undefined;
    let env: Envelope;
    try {
      env = Envelope.build(typeName, data, { ts: 0 });
    } catch (error) {
      if (error instanceof ProtocolError) return undefined;
      throw error;
    }
    link.send(env.toJson());
    return env.id;
  }

  deliver(fromAddr: string, text: string): boolean {
    const parsed = parseAddress(fromAddr);
    if (!parsed.ok) return false;
    const size = new TextEncoder().encode(text).length;
    if (size < 1 || size > MAX_LINK_BYTES) return false;
    let env: Envelope;
    try {
      env = Envelope.parse(text, { nowMs: 0 });
    } catch (error) {
      if (error instanceof ProtocolError || error instanceof CanonicalError) return false;
      throw error;
    }
    if (this.seen.has(env.id)) return true;
    this.seen.add(env.id);
    const item: RelayItem = { id: env.id, type: env.type, from: parsed.canonical };
    for (const member of this.order) {
      if (member === parsed.canonical) continue;
      const box = this.inbox.get(member);
      if (box !== undefined) box.push({ ...item });
    }
    return true;
  }

  drainLink(addr: string): string[] {
    const parsed = parseAddress(addr);
    if (!parsed.ok) return [];
    const link = this.links.get(parsed.canonical);
    if (link === undefined) return [];
    const out = link.pending.slice();
    link.pending.length = 0;
    return out;
  }

  take(addr: string): RelayItem[] {
    const parsed = parseAddress(addr);
    if (!parsed.ok) return [];
    const box = this.inbox.get(parsed.canonical);
    if (box === undefined) return [];
    const out = box.slice();
    box.length = 0;
    return out;
  }
}