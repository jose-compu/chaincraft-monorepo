/** PeerJS session helper — SPEC/features/browser-preset.md (TypeScript-only). */

import { parseAddress } from './channel.ts';
import { parsePeerIdBody, peerOptions, DEFAULT_PEER_ORIGIN } from './peer.ts';
import type { BrowserLink } from './browserPreset.ts';

export interface PeerLike {
  on(event: 'open', handler: (id: string) => void): void;
  connect(remoteId: string): DataConnectionLike;
}

export interface DataConnectionLike {
  on(event: 'open', handler: () => void): void;
  on(event: 'data', handler: (data: unknown) => void): void;
  send(data: string): void;
}

export interface OpenPeerSessionOptions {
  readonly Peer: new (id: string | undefined, options: ReturnType<typeof peerOptions>) => PeerLike;
  readonly origin?: string;
  readonly fetchImpl?: typeof fetch;
  readonly token?: string;
}

export interface PeerSession {
  readonly id: string;
  readonly addr: string;
  connect(addr: string): BrowserLink;
}

export async function openPeerSession(options: OpenPeerSessionOptions): Promise<PeerSession> {
  const origin = options.origin ?? DEFAULT_PEER_ORIGIN;
  const token = options.token ?? '';
  if (token.length === 0) throw new Error('token required');
  const fetchImpl = options.fetchImpl ?? fetch;
  const response = await fetchImpl(`${origin.replace(/\/$/, '')}/peerjs/id`, {
    headers: { Accept: 'text/plain' },
  });
  if (!response.ok) throw new Error(`peer id fetch failed: ${response.status}`);
  const body = await response.text();
  const id = parsePeerIdBody(body);
  if (id === undefined) throw new Error('invalid peer id');
  const peer = new options.Peer(id, peerOptions(origin));
  await new Promise<void>((resolve, reject) => {
    const timer = setTimeout(() => reject(new Error('peer open timeout')), 30_000);
    peer.on('open', () => {
      clearTimeout(timer);
      resolve();
    });
  });
  const addr = `webrtc:${id}`;
  const parsed = parseAddress(addr);
  if (!parsed.ok) throw new Error('invalid peer id');
  return {
    id,
    addr: parsed.canonical,
    connect(remoteAddr: string): BrowserLink {
      const remote = parseAddress(remoteAddr);
      if (!remote.ok || remote.scheme !== 'webrtc') throw new Error('invalid webrtc address');
      const remoteId = remote.canonical.slice('webrtc:'.length);
      const conn = peer.connect(remoteId);
      const pending: string[] = [];
      const link: BrowserLink = {
        pending,
        send(text: string): void {
          conn.send(text);
        },
      };
      conn.on('open', () => undefined);
      conn.on('data', (data: unknown) => {
        if (typeof data === 'string') pending.push(data);
      });
      return link;
    },
  };
}