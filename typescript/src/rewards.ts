/**
 * Block reward schedules — SPEC/features/chain-rewards.md.
 */

import { type JsonValue, MAX_SAFE_INT } from './canonical.ts';

export const BPS = 10_000;

const NAMED_SCHEDULES: Record<string, JsonValue> = {
  fixed: { kind: 'fixed', initial: 1 },
  halving: { kind: 'halving', initial: 50, interval: 4 },
  tail: { kind: 'tail', initial: 50, interval: 4, tail: 1 },
  linear: { kind: 'linear', initial: 20, decay: 2, floor: 1 },
  geometric: { kind: 'geometric', initial: 100, decay_bps: 1000, floor: 1 },
};

const KIND_KEYS: Record<string, readonly string[]> = {
  fixed: ['kind', 'initial', 'cap'],
  halving: ['kind', 'initial', 'interval', 'cap'],
  tail: ['kind', 'initial', 'interval', 'tail', 'cap'],
  linear: ['kind', 'initial', 'decay', 'floor', 'cap'],
  geometric: ['kind', 'initial', 'decay_bps', 'floor', 'cap'],
};

function isInt(value: unknown): value is number {
  return typeof value === 'number' && Number.isSafeInteger(value);
}

export function checkedMul(a: number, b: number): number | undefined {
  if (a === 0 || b === 0) return 0;
  if (a > MAX_SAFE_INT / b) return undefined;
  return a * b;
}

export function era(h: number, interval: number): number {
  return Math.floor((h - 1) / interval);
}

export function legacyScheduleReport(reward: number): Record<string, JsonValue> {
  return { kind: 'legacy', reward };
}

export class RewardSchedule {
  readonly normalized: Record<string, JsonValue>;
  readonly cap: number | undefined;

  constructor(normalized: Record<string, JsonValue>, cap: number | undefined) {
    this.normalized = normalized;
    this.cap = cap;
  }

  raw(h: number): number {
    const kind = this.normalized['kind'];
    if (typeof kind !== 'string') throw new Error('invalid schedule kind');
    if (kind === 'fixed') return this.normalized['initial'] as number;
    if (kind === 'halving') return this.rawHalving(h);
    if (kind === 'tail') {
      const tail = this.normalized['tail'] as number;
      return Math.max(tail, this.rawHalving(h));
    }
    if (kind === 'linear') return this.rawLinear(h);
    if (kind === 'geometric') return this.rawGeometric(h);
    throw new Error('invalid schedule kind');
  }

  private rawHalving(h: number): number {
    const initial = this.normalized['initial'] as number;
    const interval = this.normalized['interval'] as number;
    const e = era(h, interval);
    if (e >= 53) return 0;
    return Math.floor(initial / 2 ** e);
  }

  private rawLinear(h: number): number {
    const initial = this.normalized['initial'] as number;
    const decay = this.normalized['decay'] as number;
    const floor = (this.normalized['floor'] as number | undefined) ?? 0;
    const delta = checkedMul(decay, h - 1);
    if (delta === undefined) return floor;
    if (initial <= delta) return floor;
    return Math.max(floor, initial - delta);
  }

  private rawGeometric(h: number): number {
    const initial = this.normalized['initial'] as number;
    const decayBps = this.normalized['decay_bps'] as number;
    const floor = (this.normalized['floor'] as number | undefined) ?? 0;
    const factor = BigInt(BPS - decayBps);
    const bps = BigInt(BPS);
    const max = BigInt(MAX_SAFE_INT);
    let r = BigInt(initial);
    for (let i = 1; i < h; i++) {
      if (r * factor > max) return floor;
      r = (r * factor) / bps;
      if (r < BigInt(floor)) return floor;
    }
    return Math.max(floor, Number(r));
  }

  mint(h: number, circulatingBefore: number): number {
    const raw = this.raw(h);
    if (this.cap === undefined) return raw;
    const room = this.cap - circulatingBefore;
    if (room <= 0) return 0;
    return Math.min(raw, room);
  }
}

function normalizeObject(obj: Record<string, JsonValue>, genesisSupply: number): RewardSchedule {
  const kind = obj['kind'];
  if (typeof kind !== 'string' || KIND_KEYS[kind] === undefined) {
    throw new Error('unknown reward schedule kind');
  }
  const allowed = new Set(KIND_KEYS[kind]);
  for (const key of Object.keys(obj)) {
    if (!allowed.has(key)) throw new Error(`unknown reward schedule key: ${key}`);
  }
  let cap: number | undefined;
  if ('cap' in obj) {
    const capVal = obj['cap'];
    if (!isInt(capVal) || capVal < genesisSupply || capVal > MAX_SAFE_INT) {
      throw new Error('cap out of range');
    }
    cap = capVal;
  }
  const initial = obj['initial'];
  if (!isInt(initial) || initial < 0 || initial > MAX_SAFE_INT) {
    throw new Error('initial out of range');
  }
  const normalized: Record<string, JsonValue> = { kind, initial };
  if (cap !== undefined) normalized['cap'] = cap;
  if (kind === 'halving') {
    const interval = obj['interval'];
    if (!isInt(interval) || interval < 1) throw new Error('interval must be >= 1');
    normalized['interval'] = interval;
  } else if (kind === 'tail') {
    const interval = obj['interval'];
    const tail = obj['tail'];
    if (!isInt(interval) || interval < 1) throw new Error('interval must be >= 1');
    if (!isInt(tail) || tail < 0) throw new Error('tail must be >= 0');
    normalized['interval'] = interval;
    normalized['tail'] = tail;
  } else if (kind === 'linear') {
    const decay = obj['decay'];
    if (!isInt(decay) || decay < 0) throw new Error('decay must be >= 0');
    normalized['decay'] = decay;
    if ('floor' in obj) {
      const floor = obj['floor'];
      if (!isInt(floor) || floor < 0) throw new Error('floor must be >= 0');
      normalized['floor'] = floor;
    }
  } else if (kind === 'geometric') {
    const decayBps = obj['decay_bps'];
    if (!isInt(decayBps) || decayBps < 0 || decayBps > 9999) {
      throw new Error('decay_bps out of range');
    }
    normalized['decay_bps'] = decayBps;
    if ('floor' in obj) {
      const floor = obj['floor'];
      if (!isInt(floor) || floor < 0) throw new Error('floor must be >= 0');
      normalized['floor'] = floor;
    }
  }
  const sched = new RewardSchedule(normalized, cap);
  if (sched.raw(1) > MAX_SAFE_INT) throw new Error('schedule overflow');
  return sched;
}

export function parseRewardSchedule(
  value: string | Record<string, JsonValue>,
  genesisSupply: number,
): RewardSchedule {
  const obj =
    typeof value === 'string'
      ? (NAMED_SCHEDULES[value] as Record<string, JsonValue> | undefined)
      : value;
  if (obj === undefined) {
    if (typeof value === 'string') throw new Error('unknown reward schedule name');
    throw new Error('reward_schedule must be an object or name');
  }
  return normalizeObject(obj, genesisSupply);
}