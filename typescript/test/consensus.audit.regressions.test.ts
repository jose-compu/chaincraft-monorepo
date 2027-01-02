/** Regression tests for consensus safety, soundness, and parity audit fixes (1.23.1). */

import assert from 'node:assert/strict';
import { test } from 'node:test';

import {
  Avalanche,
  Ouroboros,
  Tendermint,
  TransferChain,
  merkleDigest,
} from '../src/index.ts';
import { blockId as chainBlockId } from '../src/chain.ts';
import { eligible } from '../src/consensusOuroboros.ts';
import { proposerFor } from '../src/consensusPos.ts';
import { SCHNORR, sign } from '../src/crypto.ts';
import { bytesToHex } from '../src/canonical.ts';

test('tendermint precommit requires current-round polka', () => {
  const tm = new Tendermint(['r0', 'r1', 'r2', 'r3']);
  const val = 'block-a';
  const digest = merkleDigest(val);

  tm.addMessage({
    consensus: 'tendermint',
    phase: 'propose',
    height: 1,
    round: 0,
    digest,
    replica: tm.proposerFor(1, 0),
    value: val,
  });
  for (const r of ['r0', 'r1', 'r2']) {
    tm.addMessage({
      consensus: 'tendermint',
      phase: 'prevote',
      height: 1,
      round: 0,
      digest,
      replica: r,
    });
  }
  assert.equal(tm.lockedRound, 0);

  tm.addMessage({ consensus: 'tendermint', phase: 'tick', height: 1, round: 0 });
  assert.equal(tm.round, 1);

  tm.addMessage({
    consensus: 'tendermint',
    phase: 'propose',
    height: 1,
    round: 1,
    digest,
    replica: tm.proposerFor(1, 1),
    value: val,
  });
  for (const r of ['r0', 'r1', 'r2']) {
    tm.addMessage({
      consensus: 'tendermint',
      phase: 'precommit',
      height: 1,
      round: 1,
      digest,
      replica: r,
    });
  }
  assert.equal(tm.decided.length, 0);
  assert.equal(tm.state().precommits, 0);

  // Large height and round do not lose precision in proposerFor.
  const large = tm.proposerFor(Number.MAX_SAFE_INTEGER, Number.MAX_SAFE_INTEGER - 1);
  assert.ok(tm.replicas.includes(large));
});

test('avalanche snowball requires consecutive rounds not cumulative confidence', () => {
  const av = new Avalanche('snowball', 2, 2, 3);
  for (const color of ['blue', 'red', 'blue', 'red', 'blue']) {
    av.addMessage({ consensus: 'avalanche', op: 'round', votes: [color, color] });
  }
  assert.deepEqual(av.state().d, { blue: 3, red: 2 });
  assert.equal(av.state().cnt, 1);
  assert.equal(av.state().final, false);

  av.addMessage({ consensus: 'avalanche', op: 'round', votes: ['blue', 'red'] });
  assert.equal(av.state().cnt, 0);
  assert.equal(av.state().final, false);

  for (let i = 0; i < 3; i += 1) {
    av.addMessage({ consensus: 'avalanche', op: 'round', votes: ['blue', 'blue'] });
    assert.equal(av.state().final, i === 2);
  }
});

test('ouroboros rejects non-hex pk and guards eligible()', () => {
  const nonce = '00'.repeat(32);
  assert.throws(
    () => new Ouroboros(nonce, 4, [{ id: 'alice', stake: 10, pk: 'z'.repeat(66) }]),
    RangeError,
  );
  assert.equal(eligible(new Uint8Array(32), 0, 0), false);
  assert.equal(eligible(new Uint8Array(32), 0, 10), false);
  assert.equal(eligible(new Uint8Array(32), -1, 10), false);
  assert.equal(eligible(new Uint8Array(16), 10, 10), false);
  assert.equal(eligible(new Uint8Array(32).fill(0xff), 10, 10), true);
});

test('pos proposerFor handles large stakes without float64 precision loss', () => {
  const large = 2 ** 52;
  const proposer = proposerFor(1, 'seed-large', { alice: large, bob: large, carol: large });
  assert.ok(['alice', 'bob', 'carol'].includes(proposer));
});

test('transfer chain rejects height skip fork hijack', () => {
  const sk = new Uint8Array(32).fill(11);
  const { publicKey } = sign(SCHNORR, new Uint8Array(32), sk);
  const alice = bytesToHex(publicKey);
  const chain = new TransferChain({ [alice]: 100 });
  const b1 = chain.produce(1, alice) as Record<string, unknown>;
  assert.ok(b1 !== undefined);
  const b1Header = b1['header'] as Record<string, unknown>;
  const b1Id = chainBlockId(b1Header as Record<string, string | number>);
  const st1 = chain.state() as Record<string, unknown>;
  assert.equal(st1['height'], 1);

  const fakeBlock = {
    chain: 'transfer',
    header: { ...b1Header, height: 999, parent: b1Id, time: 2 },
    transactions: [],
    proof: null,
  };
  assert.equal(chain.acceptBlock(fakeBlock as never), false);
  const st2 = chain.state() as Record<string, unknown>;
  assert.equal(st2['height'], 1);
  assert.equal(st2['tip'], b1Id);
});
