import assert from 'node:assert/strict';
import { test } from 'node:test';

import { MAX_SAFE_INT, type JsonValue } from '../src/canonical.ts';
import {
  RewardSchedule,
  checkedMul,
  era,
  legacyScheduleReport,
  parseRewardSchedule,
} from '../src/rewards.ts';
import { TransferChain } from '../src/chain.ts';

test('named schedules parse', () => {
  const genesisSupply = 100;
  for (const name of ['fixed', 'halving', 'tail', 'linear', 'geometric']) {
    const sched = parseRewardSchedule(name, genesisSupply);
    assert.ok(sched.raw(1) >= 0);
    assert.ok(sched.mint(1, genesisSupply) >= 0);
  }
});

test('halving era 53', () => {
  const sched = parseRewardSchedule('halving', 1);
  assert.equal(era(1, 4), 0);
  assert.equal(sched.raw(1), 50);
  assert.equal(sched.raw(1 + 4 * 53), 0);
});

test('geometric height 5', () => {
  const sched = parseRewardSchedule('geometric', 1);
  assert.equal(sched.raw(5), 64);
});

test('linear overflow floors', () => {
  const sched = parseRewardSchedule(
    { kind: 'linear', initial: 20, decay: MAX_SAFE_INT, floor: 1 },
    1,
  );
  assert.equal(sched.raw(2), 1);
});

test('cap limits mint', () => {
  const sched = parseRewardSchedule({ kind: 'fixed', initial: 10, cap: 105 }, 100);
  assert.equal(sched.mint(1, 100), 5);
  assert.equal(sched.mint(1, 105), 0);
});

test('legacy schedule report', () => {
  assert.deepEqual(legacyScheduleReport(3), { kind: 'legacy', reward: 3 });
});

test('checkedMul', () => {
  assert.equal(checkedMul(0, 5), 0);
  assert.equal(checkedMul(2, 3), 6);
  assert.equal(checkedMul(MAX_SAFE_INT, 2), undefined);
});

test('constructor mutual exclusion', () => {
  assert.throws(
    () => new TransferChain({ alice: 1 }, 1, undefined, 'fixed'),
    /mutually exclusive/,
  );
});

test('geometric uses bigint path', () => {
  const sched = parseRewardSchedule('geometric', 1);
  assert.ok(sched instanceof RewardSchedule);
  const big: JsonValue = {
    kind: 'geometric',
    initial: Number.MAX_SAFE_INTEGER,
    decay_bps: 1,
    floor: 1,
  };
  const huge = parseRewardSchedule(big, 1);
  assert.equal(huge.raw(2), 1);
});