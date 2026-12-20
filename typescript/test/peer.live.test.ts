/** Live PeerJS id and signaling against the public broker. Not golden vectors. */

import assert from 'node:assert/strict';
import { test } from 'node:test';

import { parseAddress } from '../src/channel.ts';
import {
  DEFAULT_PEER_ORIGIN,
  fetchPeerId,
  parseSignal,
  peerOptions,
  peerSocketUrl,
} from '../src/peer.ts';

const peerLive = process.env.CHAINCRAFT_PEER_LIVE === '1';
const LIVE_TOKEN = process.env.CHAINCRAFT_PEER_TOKEN ?? 'chaincraft-live-smoke';

function openPeerSocket(id: string): WebSocket {
  return new WebSocket(peerSocketUrl(DEFAULT_PEER_ORIGIN, id, LIVE_TOKEN));
}

async function waitForOpen(ws: WebSocket, timeoutMs = 30_000): Promise<void> {
  await new Promise<void>((resolve, reject) => {
    const timer = setTimeout(() => reject(new Error('timed out waiting for OPEN')), timeoutMs);
    const onMessage = (event: MessageEvent): void => {
      if (parseSignal(String(event.data)) === 'OPEN') {
        clearTimeout(timer);
        ws.removeEventListener('message', onMessage);
        resolve();
      }
    };
    ws.addEventListener('message', onMessage);
    ws.addEventListener(
      'error',
      () => {
        clearTimeout(timer);
        reject(new Error('WebSocket error'));
      },
      { once: true },
    );
  });
}

async function waitForSignal(
  ws: WebSocket,
  match: (type: string, raw: string) => boolean,
  timeoutMs = 30_000,
): Promise<string> {
  return new Promise<string>((resolve, reject) => {
    const timer = setTimeout(() => reject(new Error('timed out waiting for signal')), timeoutMs);
    const onMessage = (event: MessageEvent): void => {
      const raw = String(event.data);
      const type = parseSignal(raw);
      if (type !== undefined && match(type, raw)) {
        clearTimeout(timer);
        ws.removeEventListener('message', onMessage);
        resolve(raw);
      }
    };
    ws.addEventListener('message', onMessage);
  });
}

test('live PeerJS id', { skip: !peerLive }, async () => {
  const ident = await fetchPeerId();
  const parsed = parseAddress(`webrtc:${ident}`);
  assert.equal(parsed.ok, true);
  assert.equal(parsed.canonical, `webrtc:${ident}`);
  assert.deepEqual(peerOptions(), {
    host: 'dechess-org-peerjs.vercel.app',
    port: 443,
    path: '/',
    secure: true,
    key: 'peerjs',
  });
});

test('live PeerJS WebSocket OPEN', { skip: !peerLive }, async () => {
  const idA = await fetchPeerId();
  const idB = await fetchPeerId();
  const wsA = openPeerSocket(idA);
  const wsB = openPeerSocket(idB);
  try {
    await Promise.all([waitForOpen(wsA), waitForOpen(wsB)]);
  } finally {
    wsA.close();
    wsB.close();
  }
});

test('live PeerJS OFFER and ANSWER relay', { skip: !peerLive }, async () => {
  const idA = await fetchPeerId();
  const idB = await fetchPeerId();
  const wsA = openPeerSocket(idA);
  const wsB = openPeerSocket(idB);
  const offerPayload = { smoke: 'offer' };
  const answerPayload = { smoke: 'answer' };
  try {
    await Promise.all([waitForOpen(wsA), waitForOpen(wsB)]);

    const offerSeen = waitForSignal(
      wsA,
      (type, raw) =>
        type === 'OFFER' &&
        raw.includes(`"src":"${idB}"`) &&
        raw.includes(`"dst":"${idA}"`),
    );
    wsB.send(
      JSON.stringify({ type: 'OFFER', src: idB, dst: idA, payload: offerPayload }),
    );
    const offerRaw = await offerSeen;
    assert.equal(parseSignal(offerRaw), 'OFFER');

    const answerSeen = waitForSignal(
      wsB,
      (type, raw) =>
        type === 'ANSWER' &&
        raw.includes(`"src":"${idA}"`) &&
        raw.includes(`"dst":"${idB}"`),
    );
    wsA.send(
      JSON.stringify({ type: 'ANSWER', src: idA, dst: idB, payload: answerPayload }),
    );
    const answerRaw = await answerSeen;
    assert.equal(parseSignal(answerRaw), 'ANSWER');
  } finally {
    wsA.close();
    wsB.close();
  }
});