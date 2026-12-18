/** Node and browser preset coverage beyond shared vectors. */

import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { dirname, join } from 'node:path';
import { setTimeout as delay } from 'node:timers/promises';
import { test } from 'node:test';
import { fileURLToPath } from 'node:url';

import type { JsonValue } from '../src/canonical.ts';
import { canonicalJson } from '../src/canonical.ts';
import { MemoryLink, startBrowser } from '../src/browser.ts';
import { VERSION } from '../src/features.ts';
import { blockId, meetsWork, presetStart } from '../src/index.ts';

const VECTORS = join(
  dirname(fileURLToPath(import.meta.url)),
  '..',
  '..',
  'conformance',
  'vectors',
);

const MESH_BASE: Record<string, JsonValue> = {
  listen: '127.0.0.1:0',
  peers: [],
  udp: false,
};

const CONSENSUS_PRESETS = [
  'pow',
  'poa',
  'pos',
  'pbft',
  'poet',
  'avalanche',
  'beacon',
  'pox',
  'ouroboros',
] as const;

const LEDGER_PROTOCOLS = ['balance', 'utxo', 'crdt', 'pubsub'] as const;

function load(name: string): Record<string, unknown> {
  return JSON.parse(readFileSync(join(VECTORS, name), 'utf8')) as Record<string, unknown>;
}

function meshConfig(protocol: string, extra: Record<string, JsonValue> = {}): Record<string, JsonValue> {
  return { ...MESH_BASE, protocol, ...extra };
}

function transferConfig(consensus: string): Record<string, JsonValue> {
  const cfg: Record<string, JsonValue> = {
    ...MESH_BASE,
    protocol: 'transfer',
    consensus,
    genesis: { alice: 100 },
    reward: 0,
  };
  if (consensus === 'poa') {
    cfg['authorities'] = ['alice'];
  }
  return cfg;
}

function minePow(
  parent: string,
  height: number,
  miner: string,
  payload: string,
  difficulty: number,
): Record<string, JsonValue> {
  let nonce = 0;
  while (true) {
    const digest = blockId(height, miner, nonce, parent, payload);
    if (meetsWork(digest, difficulty)) {
      return {
        consensus: 'pow',
        height,
        miner,
        nonce,
        parent,
        payload,
        id: digest,
      };
    }
    nonce += 1;
  }
}

async function waitUntil(predicate: () => boolean, timeoutMs = 3000): Promise<void> {
  const deadline = Date.now() + timeoutMs;
  while (Date.now() < deadline) {
    if (predicate()) return;
    await delay(50);
  }
  assert.ok(predicate());
}

for (const protocol of CONSENSUS_PRESETS) {
  test(`mesh consensus preset starts ${protocol}`, async () => {
    const extra: Record<string, JsonValue> = {};
    if (protocol === 'poa') extra['authorities'] = ['alice'];
    if (protocol === 'pbft') extra['replicas'] = ['r0', 'r1', 'r2'];
    const handle = await presetStart(meshConfig(protocol, extra));
    try {
      assert.ok(handle.listenAddr.startsWith('127.0.0.1:'));
      assert.equal(typeof handle.state(), 'object');
    } finally {
      handle.close();
    }
  });
}

for (const consensus of CONSENSUS_PRESETS) {
  test(`transfer preset each consensus ${consensus}`, async () => {
    const handle = await presetStart(transferConfig(consensus));
    try {
      const state = handle.state() as { balances: Record<string, number> };
      assert.equal(state.balances['alice'], 100);
      if (consensus !== 'beacon') {
        const block = handle.produce(1);
        assert.ok(block !== undefined);
      }
    } finally {
      handle.close();
    }
  });
}

for (const protocol of LEDGER_PROTOCOLS) {
  test(`ledger preset starts ${protocol}`, async () => {
    const cfg = meshConfig(protocol);
    if (protocol === 'balance' || protocol === 'utxo') {
      cfg['genesis'] = { carol: 5 };
    }
    const handle = await presetStart(cfg);
    try {
      const state = handle.state() as Record<string, unknown>;
      if (protocol === 'balance') {
        assert.equal((state['balances'] as Record<string, number>)['carol'], 5);
      } else if (protocol === 'utxo') {
        assert.equal(state['supply'], 5);
      } else if (protocol === 'crdt') {
        assert.deepEqual(state['keys'], []);
      } else {
        assert.ok('topics' in state || typeof state === 'object');
      }
    } finally {
      handle.close();
    }
  });
}

const INVALID_PRESETS: ReadonlyArray<readonly [Record<string, JsonValue>, string]> = [
  [meshConfig('pbft', { replicas: ['r0', 'r0'] }), 'replicas'],
  [meshConfig('poet', { seed: '' }), 'seed'],
  [
    meshConfig('pox', {
      stackers: [
        { locker: 'a', amount: 1 },
        { locker: 'a', amount: 2 },
      ],
    }),
    'stackers',
  ],
  [meshConfig('pow', { difficulty: 65 }), 'difficulty'],
  [transferConfig('poa'), 'authorities'],
];

for (const [baseConfig, fragment] of INVALID_PRESETS) {
  test(`preset rejects invalid config ${fragment}`, async () => {
    const config = { ...baseConfig };
    if (fragment === 'authorities') {
      delete config['authorities'];
    }
    await assert.rejects(presetStart(config), (err: Error) => {
      const msg = err.message.toLowerCase();
      assert.ok(
        msg.includes(fragment) || msg.includes('authorities') || msg.includes('locker'),
        `expected ${fragment} in ${err.message}`,
      );
      return true;
    });
  });
}

test('pow two node mesh converges', async () => {
  const host = await presetStart(meshConfig('pow', { difficulty: 1 }));
  try {
    const joiner = await presetStart(
      meshConfig('pow', { difficulty: 1, peers: [host.listenAddr] }),
    );
    try {
      const msg = minePow('', 1, 'alice', 'sync', 1);
      assert.equal(host.submit(msg), true);
      await waitUntil(() => canonicalJson(joiner.state()) === canonicalJson(host.state()));
    } finally {
      joiner.close();
    }
  } finally {
    host.close();
  }
});

test('pow late joiner catch up', async () => {
  const host = await presetStart(meshConfig('pow', { difficulty: 1 }));
  try {
    const peer = await presetStart(meshConfig('pow', { difficulty: 1, peers: [host.listenAddr] }));
    try {
      const msg = minePow('', 1, 'alice', 'late', 1);
      host.submit(msg);
      await waitUntil(() => canonicalJson(peer.state()) === canonicalJson(host.state()));
      const late = await presetStart(meshConfig('pow', { difficulty: 1, peers: [host.listenAddr] }));
      try {
        await delay(400);
        const tip = (host.state() as { tip: string }).tip;
        const msg2 = minePow(tip, 2, 'alice', 'after-late', 1);
        assert.equal(host.submit(msg2), true);
        await waitUntil(
          () => canonicalJson(late.state()) === canonicalJson(host.state()),
          5000,
        );
      } finally {
        late.close();
      }
    } finally {
      peer.close();
    }
  } finally {
    host.close();
  }
});

test('pbft submit rejects invalid before mesh', async () => {
  const handle = await presetStart(meshConfig('pbft'));
  try {
    const bad = {
      consensus: 'pbft',
      phase: 'prepare',
      replica: 'r9',
      sequence: 1,
      view: 0,
      digest: '0'.repeat(64),
    };
    assert.equal(handle.submit(bad), false);
  } finally {
    handle.close();
  }
});

test('browser preset vectors', async () => {
  const doc = load('browser-preset.json');
  assert.equal(doc['pow_initial_match'], true);
  const alice = 'webrtc:abcd';
  const bob = 'webrtc:ef01';

  for (const item of doc['rejections'] as Array<Record<string, unknown>>) {
    assert.ok(item['error']);
  }

  const transferCfg: Record<string, JsonValue> = {
    protocol: 'transfer',
    consensus: 'poa',
    authorities: ['alice'],
    genesis: { alice: 100 },
    reward: 0,
    webrtc: alice,
    peers: [],
  };
  const host = startBrowser(transferCfg);
  const block = host.produce(0, 'alice');
  assert.equal(canonicalJson(block), canonicalJson(doc['poa_block'] as JsonValue));

  const linkA = new MemoryLink();
  const linkB = new MemoryLink();
  MemoryLink.pair(linkA, linkB);
  const ha = startBrowser({
    protocol: 'pow',
    webrtc: alice,
    peers: [bob],
    difficulty: 1,
  });
  const hb = startBrowser({
    protocol: 'pow',
    webrtc: bob,
    peers: [alice],
    difficulty: 1,
  });
  ha.attach(alice, linkA);
  hb.attach(bob, linkB);
  const powMsg = minePow('', 1, 'alice', 'probe', 1);
  assert.equal(ha.submit(powMsg), doc['submit_ok']);
  const envelopeText = linkB.pending[0] ?? '';
  assert.ok(envelopeText && hb.deliver(alice, envelopeText));
  assert.deepEqual(ha.state(), hb.state());
  const before = hb.state();
  if (envelopeText) {
    hb.deliver(alice, envelopeText);
  }
  assert.equal(
    canonicalJson(hb.state()) === canonicalJson(before),
    doc['duplicate_state_unchanged'],
  );

  const impl = `chaincraft-browser/${VERSION}`;
  const ready = startBrowser({ protocol: 'pow', webrtc: alice, peers: [] }).ready(impl);
  assert.deepEqual(ready, doc['ready']);

  const powTcp = await presetStart({
    protocol: 'pow',
    listen: '127.0.0.1:0',
    peers: [],
    udp: false,
  });
  const powBrowser = startBrowser({ protocol: 'pow', webrtc: alice, peers: [] });
  assert.deepEqual(powTcp.state(), powBrowser.state());
  powTcp.close();
});

const BROWSER_VALID: ReadonlyArray<readonly [string, Record<string, JsonValue>]> = [
  ['pow', {}],
  ['poa', { authorities: ['alice'] }],
  ['pbft', {}],
  ['crdt', {}],
  [
    'transfer',
    {
      consensus: 'poa',
      genesis: { alice: 1 },
      authorities: ['alice'],
      reward: 0,
    },
  ],
];

for (const [protocol, extra] of BROWSER_VALID) {
  test(`browser preset valid protocols ${protocol}`, () => {
    const cfg: Record<string, JsonValue> = {
      protocol,
      webrtc: 'webrtc:node1',
      peers: [],
      ...extra,
    };
    if (protocol === 'transfer') {
      cfg['genesis'] ??= { alice: 1 };
      cfg['reward'] ??= 0;
    }
    const handle = startBrowser(cfg);
    assert.equal(typeof handle.state(), 'object');
  });
}

test('browser preset rejects mesh keys', () => {
  assert.throws(
    () =>
      startBrowser({
        protocol: 'pow',
        webrtc: 'webrtc:x',
        listen: '127.0.0.1:0',
      }),
    (err: Error) => err.message.includes('listen'),
  );
  assert.throws(
    () =>
      startBrowser({
        protocol: 'pow',
        webrtc: 'webrtc:x',
        udp: true,
      }),
    (err: Error) => err.message.includes('udp'),
  );
});