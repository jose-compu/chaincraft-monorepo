/** HotStuff object — SPEC/features/consensus-hotstuff.md. */

import type { JsonValue } from './canonical.ts';
import { StateMemento } from './memento.ts';
import { BaseSharedObject, merkleDigest } from './object.ts';

export const DEFAULT_REPLICAS = ['r0', 'r1', 'r2', 'r3'] as const;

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

export class HotStuff extends BaseSharedObject {
  readonly replicas: readonly string[];
  readonly n: number;
  readonly f: number;
  readonly quorum: number;
  view = 0;
  lockedDigest = '';
  private proposalDigest = '';
  private readonly prepares = new Map<string, string>();
  private readonly precommits = new Map<string, string>();
  private readonly commits = new Map<string, string>();
  private readonly decides = new Map<string, string>();
  prepareQc: string[] = [];
  precommitQc: string[] = [];
  commitQc: string[] = [];
  decided: Array<{ digest: string; view: number }> = [];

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

  leaderFor(view: number): string {
    return this.replicas[view % this.n] ?? '';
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
      if (parsed.view === this.view) {
        this.view += 1;
        this.proposalDigest = '';
        this.prepares.clear();
        this.precommits.clear();
        this.commits.clear();
        this.decides.clear();
        this.prepareQc = [];
        this.precommitQc = [];
        this.commitQc = [];
      }
      return this.emitStateMemento();
    }
    if (parsed.view !== this.view) return this.emitStateMemento();
    const { phase, digest, replica } = parsed;
    if (phase === 'prepare') {
      if (!this.proposalDigest) {
        if (replica !== this.leaderFor(this.view)) return this.emitStateMemento();
        if (this.lockedDigest && digest !== this.lockedDigest) return this.emitStateMemento();
        this.proposalDigest = digest;
        if (!this.prepares.has(replica)) this.prepares.set(replica, digest);
      } else {
        if (digest !== this.proposalDigest) return this.emitStateMemento();
        if (!this.prepares.has(replica)) this.prepares.set(replica, digest);
      }
      if (this.count(this.prepares) >= this.quorum) {
        this.prepareQc = [...this.prepares.keys()].sort();
      }
    } else if (phase === 'pre-commit') {
      if (!this.prepareQc.length || digest !== this.proposalDigest) {
        return this.emitStateMemento();
      }
      if (!this.precommits.has(replica)) this.precommits.set(replica, digest);
      if (this.count(this.precommits) >= this.quorum) {
        this.precommitQc = [...this.precommits.keys()].sort();
        this.lockedDigest = this.proposalDigest;
      }
    } else if (phase === 'commit') {
      if (!this.precommitQc.length || digest !== this.proposalDigest) {
        return this.emitStateMemento();
      }
      if (!this.commits.has(replica)) this.commits.set(replica, digest);
      if (this.count(this.commits) >= this.quorum) {
        this.commitQc = [...this.commits.keys()].sort();
      }
    } else if (phase === 'decide') {
      if (!this.commitQc.length || digest !== this.proposalDigest) {
        return this.emitStateMemento();
      }
      if (!this.decides.has(replica)) this.decides.set(replica, digest);
      if (this.count(this.decides) >= this.quorum) {
        this.decided.push({ digest, view: this.view });
        this.view += 1;
        this.proposalDigest = '';
        this.prepares.clear();
        this.precommits.clear();
        this.commits.clear();
        this.decides.clear();
        this.prepareQc = [];
        this.precommitQc = [];
        this.commitQc = [];
        this.lockedDigest = '';
      }
    }
    return this.emitStateMemento();
  }

  override emitStateMemento(): StateMemento {
    return StateMemento.normalize(
      merkleDigest({
        decided: this.decided.map((item) => item.digest),
        v: 1,
        view: this.view,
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
    commit: number;
    commit_qc: string[];
    decide: number;
    decided: Array<{ digest: string; view: number }>;
    locked_digest: string;
    precommit: number;
    precommit_qc: string[];
    prepare: number;
    prepare_qc: string[];
    view: number;
  } {
    return {
      commit: this.count(this.commits),
      commit_qc: [...this.commitQc],
      decide: this.count(this.decides),
      decided: this.decided.map((item) => ({ ...item })),
      locked_digest: this.lockedDigest,
      precommit: this.count(this.precommits),
      precommit_qc: [...this.precommitQc],
      prepare: this.count(this.prepares),
      prepare_qc: [...this.prepareQc],
      view: this.view,
    };
  }

  private count(votes: Map<string, string>): number {
    if (!this.proposalDigest) return 0;
    let n = 0;
    for (const d of votes.values()) {
      if (d === this.proposalDigest) n += 1;
    }
    return n;
  }

  private parse(message: JsonValue):
    | { kind: 'tick'; view: number }
    | {
        kind: 'vote';
        phase: 'prepare' | 'pre-commit' | 'commit' | 'decide';
        view: number;
        digest: string;
        replica: string;
      }
    | undefined {
    const record = asRecord(message);
    if (record === undefined || record['consensus'] !== 'hotstuff') return undefined;
    const phase = record['phase'];
    const view = record['view'];
    if (
      phase !== 'prepare' &&
      phase !== 'pre-commit' &&
      phase !== 'commit' &&
      phase !== 'decide' &&
      phase !== 'tick'
    ) {
      return undefined;
    }
    if (!isInt(view) || view < 0) return undefined;
    if (phase === 'tick') return { kind: 'tick', view };
    const digest = record['digest'];
    const replica = record['replica'];
    if (typeof digest !== 'string' || !HEX64.test(digest)) return undefined;
    if (typeof replica !== 'string' || !this.replicas.includes(replica)) return undefined;
    if ('value' in record) {
      if (phase !== 'prepare') return undefined;
      const value = record['value'];
      if (typeof value !== 'string') return undefined;
      if (digest !== merkleDigest(value)) return undefined;
      if (replica !== this.leaderFor(view)) return undefined;
    } else if (phase === 'prepare' && replica === this.leaderFor(view)) {
      return undefined;
    }
    return { kind: 'vote', phase, view, digest, replica };
  }
}