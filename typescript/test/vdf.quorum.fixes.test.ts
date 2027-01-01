import assert from 'node:assert/strict';
import test from 'node:test';

import { HotStuff, PBFT, Tendermint, merkleDigest, vdf } from '../src/index.ts';

function modPow(base: bigint, exp: bigint, mod: bigint): bigint {
  let result = 1n;
  let b = ((base % mod) + mod) % mod;
  let e = exp;
  while (e > 0n) {
    if (e & 1n) result = (result * b) % mod;
    b = (b * b) % mod;
    e >>= 1n;
  }
  return result;
}

function collapsedShortcut(seed: Uint8Array, t: number): bigint {
  const P = vdf.P;
  const Q = (P - 1n) / 2n;
  let x = 0n;
  for (const b of seed) x = (x << 8n) + BigInt(b);
  x %= P;
  if (modPow(x, Q, P) !== 1n) x = (P - x) % P;
  const exp = modPow((P + 1n) / 4n, BigInt(t), Q);
  return modPow(x, exp, P);
}

test('vdf rejects collapsed-exponent shortcut (#170)', () => {
  const enc = new TextEncoder();
  for (const [text, t] of [
    ['demo', 16],
    ['TestVDF', 8],
  ] as const) {
    const seed = enc.encode(text);
    const real = vdf.evaluate(seed, t);
    const shortcut = collapsedShortcut(seed, t);
    assert.notEqual(real, shortcut);
    assert.equal(vdf.verify(seed, t, real), true);
    assert.equal(vdf.verify(seed, t, shortcut), false);
  }
});

test('vdf bijection and boundary seeds (#170)', () => {
  const empty = new Uint8Array();
  const emptyProof = vdf.evaluate(empty, 4);
  assert.notEqual(emptyProof, 0n);
  assert.equal(vdf.verify(empty, 4, emptyProof), true);
  assert.equal(vdf.verify(empty, 4, 0n), false);

  const pMinus1Hex = (vdf.P - 0x9e3779b97f4a7c15n).toString(16).padStart(64, '0');
  const pMinus1 = new Uint8Array(32);
  for (let i = 0; i < 32; i++) {
    pMinus1[i] = Number.parseInt(pMinus1Hex.slice(i * 2, i * 2 + 2), 16);
  }
  const proof = vdf.evaluate(pMinus1, 3);
  assert.equal(vdf.verify(pMinus1, 3, proof), true);
  assert.equal(vdf.verify(pMinus1, 3, (vdf.P - proof) % vdf.P), false);
  assert.equal(vdf.verify(pMinus1, 3, (proof + 1n) % vdf.P), false);
});

test('BFT quorum strictly greater than 2N/3 (#171)', () => {
  for (let n = 1; n <= 12; n++) {
    const replicas = Array.from({ length: n }, (_, i) => `r${i}`);
    const expected = Math.floor((2 * n) / 3) + 1;
    assert.equal(new Tendermint(replicas).quorum, expected);
    assert.equal(new PBFT(replicas).quorum, expected);
    assert.equal(new HotStuff(replicas).quorum, expected);
    const f = Math.floor((n - 1) / 3);
    assert.ok(2 * expected - n > f);
  }
});

test('Tendermint N=5 prevents split decision with 3 votes (#171)', () => {
  const replicas = ['r0', 'r1', 'r2', 'r3', 'r4'];
  const run = (voters: string[], value: string) => {
    const node = new Tendermint(replicas);
    const digest = merkleDigest(value);
    node.addMessage({
      consensus: 'tendermint',
      height: 1,
      round: 0,
      phase: 'propose',
      replica: 'r0',
      digest,
      value,
    });
    for (const phase of ['prevote', 'precommit'] as const) {
      for (const replica of voters) {
        node.addMessage({
          consensus: 'tendermint',
          height: 1,
          round: 0,
          phase,
          replica,
          digest,
        });
      }
    }
    return node.decided.map((d) => d.digest);
  };

  assert.deepEqual(run(['r0', 'r1', 'r2'], 'A'), []);
  assert.deepEqual(run(['r0', 'r3', 'r4'], 'B'), []);
  assert.deepEqual(run(['r0', 'r1', 'r2', 'r3'], 'A'), [merkleDigest('A')]);
});
