/** Default block time metadata for presets. */

import assert from 'node:assert/strict';
import test from 'node:test';

import {
  BLOCKTIME_DEFAULT_MS,
  BLOCKTIME_POW_MS,
  defaultBlockTimeMs,
} from '../src/presetCore.ts';
import { parseBlockTimeMs } from '../src/presetAuto.ts';
import { start as presetStart } from '../src/preset.ts';
import { startBrowser } from '../src/browserPreset.ts';

test('defaultBlockTimeMs mapping', () => {
  assert.equal(defaultBlockTimeMs('pow'), BLOCKTIME_POW_MS);
  assert.equal(defaultBlockTimeMs('poa'), BLOCKTIME_DEFAULT_MS);
  assert.equal(defaultBlockTimeMs('transfer', 'pow'), BLOCKTIME_POW_MS);
  assert.equal(defaultBlockTimeMs('transfer', 'tendermint'), BLOCKTIME_DEFAULT_MS);
  assert.throws(() => defaultBlockTimeMs('transfer'), RangeError);
});

test('parseBlockTimeMs rejects non-finite', () => {
  assert.throws(() => parseBlockTimeMs({ block_time_ms: Number.NaN }), RangeError);
  assert.throws(() => parseBlockTimeMs({ block_time_ms: Number.POSITIVE_INFINITY }), RangeError);
});

test('PresetHandle blockTimeMs getter', async () => {
  const handle = await presetStart({
    protocol: 'pow',
    listen: '127.0.0.1:0',
    peers: [],
    udp: false,
    block_time_ms: 100,
  });
  try {
    assert.equal(handle.blockTimeMs(), 100);
    handle.setBlockTimeMs(80);
    assert.equal(handle.blockTimeMs(), 80);
  } finally {
    handle.close();
  }
});

test('browser preset blockTimeMs getter', () => {
  const handle = startBrowser({
    protocol: 'pow',
    webrtc: 'webrtc:bt-test',
    peers: [],
    block_time_ms: 50,
  });
  assert.equal(handle.blockTimeMs(), 50);
  handle.close();
});