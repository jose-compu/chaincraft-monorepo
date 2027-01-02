/** Tendermint object — SPEC/features/consensus-tendermint.md. */

import type { JsonValue } from './canonical.ts';
import { StateMemento } from './memento.ts';
import { BaseSharedObject, merkleDigest } from './object.ts';

export const DEFAULT_REPLICAS = ['r0', 'r1', 'r2', 'r3'] as const;
export const PHASES = ['propose', 'prevote', 'precommit', 'tick'] as const;

const HEX64 = /^[0-9a-f]{64}$/;

function isInt(value: JsonValue | undefined): value is number {
  return typeof value === 'number' && Number.isSafeInteger(value);
}

function asRecord(message: JsonValue): Record<string, JsonValue> | undefined {
  if (message === null || typeof message !== 'object' || Array.isArray(message)) {
    return undefined;
  }
  return message as Record<string, JsonValue>;
}

export class Tendermint extends BaseSharedObject {
  readonly replicas: readonly string[];
  readonly n: number;
  readonly f: number;
  readonly quorum: number;
  height = 1;
  round = 0;
  lockedRound = -1;
  lockedDigest = '';
  private proposal: { digest: string; value: string } | undefined;
  private readonly prevotes = new Map<string, string>();
  private readonly precommits = new Map<string, string>();
  decided: Array<{ digest: string; height: number; round: number }> = [];

  constructor(replicas: readonly string[] = DEFAULT_REPLICAS) {
    super();
    if (replicas.length === 0 || new Set(replicas).size !== replicas.length) {
      throw new RangeError('replicas must be unique non-empty ids');
    }
    if (replicas.some((name) => !name)) {
      throw new RangeError('replicas must be unique non-empty ids');
    }
    this.replicas = [...replicas].sort();
    this.n = this.replicas.length;
    this.f = Math.floor((this.n - 1) / 3);
    this.quorum = Math.floor((2 * this.n) / 3) + 1;
  }

  proposerFor(height: number, round: number): string {
    const idx = (((height - 1) % this.n) + (round % this.n)) % this.n;
    return this.replicas[idx] ?? '';
  }

  override isValid(message: JsonValue): boolean {
    return this.parse(message) !== undefined;
  }

  override addMessage(
    message: JsonValue,
    _frontierState?: StateMemento | undefined,
  ): StateMemento | undefined {
    const parsed = this.parse(message);
    if (parsed === undefined) return this.emitStateMemento();
    if (parsed.kind === 'tick') {
      if (parsed.height === this.height && parsed.round === this.round) {
        this.round += 1;
        this.proposal = undefined;
        this.prevotes.clear();
        this.precommits.clear();
      }
      return this.emitStateMemento();
    }
    if (parsed.height !== this.height || parsed.round !== this.round) {
      return this.emitStateMemento();
    }
    if (parsed.phase === 'propose') {
      if (this.proposal !== undefined) return this.emitStateMemento();
      if (this.lockedDigest && parsed.digest !== this.lockedDigest) {
        return this.emitStateMemento();
      }
      this.proposal = { digest: parsed.digest, value: parsed.value ?? '' };
    } else if (parsed.phase === 'prevote') {
      if (this.proposal === undefined || parsed.digest !== this.proposal.digest) {
        return this.emitStateMemento();
      }
      if (!this.prevotes.has(parsed.replica)) {
        this.prevotes.set(parsed.replica, parsed.digest);
      }
      if (this.count(this.prevotes) >= this.quorum) {
        this.lockedDigest = this.proposal.digest;
        this.lockedRound = this.round;
      }
    } else if (parsed.phase === 'precommit') {
      if (
        this.proposal === undefined ||
        this.lockedDigest !== this.proposal.digest ||
        this.lockedRound !== this.round ||
        parsed.digest !== this.proposal.digest
      ) {
        return this.emitStateMemento();
      }
      if (!this.precommits.has(parsed.replica)) {
        this.precommits.set(parsed.replica, parsed.digest);
      }
      if (this.count(this.precommits) >= this.quorum) {
        this.decided.push({
          digest: parsed.digest,
          height: this.height,
          round: this.round,
        });
        this.height += 1;
        this.round = 0;
        this.proposal = undefined;
        this.prevotes.clear();
        this.precommits.clear();
        this.lockedRound = -1;
        this.lockedDigest = '';
      }
    }
    return this.emitStateMemento();
  }

  override emitStateMemento(): StateMemento {
    return StateMemento.normalize(
      merkleDigest({
        decided: this.decided.map((item) => item.digest),
        height: this.height,
        v: 1,
      }),
      [],
    );
  }

  override getStateDigests(): string[] {
    const head = this.emitStateMemento().canonicalDigest;
    return head ? [head] : [];
  }

  override isMerkelized(): boolean {
    return true;
  }

  state(): {
    decided: Array<{ digest: string; height: number; round: number }>;
    height: number;
    locked_digest: string;
    locked_round: number;
    precommits: number;
    prevotes: number;
    round: number;
  } {
    return {
      decided: this.decided.map((item) => ({ ...item })),
      height: this.height,
      locked_digest: this.lockedDigest,
      locked_round: this.lockedRound,
      precommits: this.count(this.precommits),
      prevotes: this.count(this.prevotes),
      round: this.round,
    };
  }

  private count(votes: Map<string, string>): number {
    const digest = this.proposal?.digest;
    if (!digest) return 0;
    let n = 0;
    for (const d of votes.values()) {
      if (d === digest) n += 1;
    }
    return n;
  }

  private parse(message: JsonValue):
    | { kind: 'tick'; height: number; round: number }
    | {
        kind: 'vote';
        phase: 'propose' | 'prevote' | 'precommit';
        height: number;
        round: number;
        digest: string;
        replica: string;
        value?: string;
      }
    | undefined {
    const record = asRecord(message);
    if (record === undefined || record['consensus'] !== 'tendermint') return undefined;
    const phase = record['phase'];
    const height = record['height'];
    const round = record['round'];
    if (phase !== 'propose' && phase !== 'prevote' && phase !== 'precommit' && phase !== 'tick') {
      return undefined;
    }
    if (!isInt(height) || height < 1) return undefined;
    if (!isInt(round) || round < 0) return undefined;
    if (phase === 'tick') return { kind: 'tick', height, round };
    const digest = record['digest'];
    const replica = record['replica'];
    if (typeof digest !== 'string' || !HEX64.test(digest)) return undefined;
    if (typeof replica !== 'string' || !this.replicas.includes(replica)) return undefined;
    if (phase === 'propose') {
      const value = record['value'];
      if (typeof value !== 'string') return undefined;
      if (digest !== merkleDigest(value)) return undefined;
      if (replica !== this.proposerFor(height, round)) return undefined;
      return { kind: 'vote', phase, height, round, digest, replica, value };
    }
    return { kind: 'vote', phase, height, round, digest, replica };
  }
}