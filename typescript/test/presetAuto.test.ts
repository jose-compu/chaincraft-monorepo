/** Automatic preset blocktime ticks. */

import assert from 'node:assert/strict';
import { setTimeout as delay } from 'node:timers/promises';
import { test } from 'node:test';

import { startBrowser } from '../src/browser.ts';
import { presetStart } from '../src/index.ts';

test('browser pow auto blocktime advances height', async () => {
  const handle = startBrowser({
    protocol: 'pow',
    difficulty: 1,
    webrtc: 'webrtc:auto-pow',
    peers: [],
    block_time_ms: 80,
  });
  try {
    const before = (handle.state() as { height: number }).height;
    await delay(350);
    const after = (handle.state() as { height: number }).height;
    assert.ok(after > before);
  } finally {
    handle.close();
  }
});

test('node poa auto pauses cleanly', async () => {
  const handle = await presetStart({
    protocol: 'poa',
    authorities: ['alice'],
    listen: '127.0.0.1:0',
    peers: [],
    block_time_ms: 60,
  });
  try {
    handle.pauseAutoProduce();
    const h0 = (handle.state() as { height: number }).height;
    await delay(200);
    const h1 = (handle.state() as { height: number }).height;
    assert.equal(h1, h0);
    handle.resumeAutoProduce();
    await delay(200);
    assert.ok((handle.state() as { height: number }).height > h0);
  } finally {
    handle.close();
  }
});

test('browser close stops auto timers', async () => {
  const handle = startBrowser({
    protocol: 'crdt',
    webrtc: 'webrtc:auto-crdt',
    peers: [],
    block_time_ms: 50,
  });
  await delay(120);
  handle.close();
  const keys = (handle.state() as { keys: string[] }).keys;
  await delay(150);
  assert.deepEqual((handle.state() as { keys: string[] }).keys, keys);
});