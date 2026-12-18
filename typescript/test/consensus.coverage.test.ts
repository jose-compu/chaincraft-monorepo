/** Extra consensus engine coverage: twin convergence, mementos, and rejections. */

import assert from 'node:assert/strict';
import { existsSync, readFileSync } from 'node:fs';
import { dirname, join } from 'node:path';
import { test } from 'node:test';
import { fileURLToPath } from 'node:url';

import type { JsonValue } from '../src/canonical.ts';
import { parseJson } from '../src/canonical.ts';
import {
  Avalanche,
  CanonicalError,
  HotStuff,
  Ouroboros,
  PBFT,
  ProofOfAuthority,
  ProofOfElapsedTime,
  ProofOfStake,
  ProofOfTransfer,
  ProofOfWork,
  RandomnessBeacon,
  Tendermint,
  merkleDigest,
} from '../src/index.ts';

const VECTORS = join(
  dirname(fileURLToPath(import.meta.url)),
  '..',
  '..',
  'conformance',
  'vectors',
);

const ENGINE_VECTORS: ReadonlyArray<readonly [string, string]> = [
  ['pow', 'consensus-pow.json'],
  ['poa', 'consensus-poa.json'],
  ['pos', 'consensus-pos.json'],
  ['pbft', 'consensus-pbft.json'],
  ['poet', 'consensus-poet.json'],
  ['avalanche', 'consensus-avalanche.json'],
  ['beacon', 'consensus-beacon.json'],
  ['pox', 'consensus-pox.json'],
  ['ouroboros', 'consensus-ouroboros.json'],
  ['tendermint', 'consensus-tendermint.json'],
  ['hotstuff', 'consensus-hotstuff.json'],
];

type ConsensusObject = {
  isValid(message: JsonValue): boolean;
  addMessage(message: JsonValue): unknown;
  state(): JsonValue;
  emitStateMemento(): { canonicalDigest: string };
  isMerkelized(): boolean;
  getStateDigests(): string[];
};

function load(name: string): Record<string, unknown> {
  const path = join(VECTORS, name);
  return JSON.parse(readFileSync(path, 'utf8')) as Record<string, unknown>;
}

function tryLoad(name: string): Record<string, unknown> | null {
  const path = join(VECTORS, name);
  if (!existsSync(path)) return null;
  return load(name);
}

function makeEngine(engine: string): ConsensusObject {
  const docCache = new Map<string, Record<string, unknown>>();

  const docFor = (vector: string): Record<string, unknown> => {
    let doc = docCache.get(vector);
    if (doc === undefined) {
      doc = load(vector);
      docCache.set(vector, doc);
    }
    return doc;
  };

  switch (engine) {
    case 'pow': {
      const difficulty = docFor('consensus-pow.json')['difficulty'] as number;
      return new ProofOfWork(difficulty);
    }
    case 'poa': {
      const authorities = docFor('consensus-poa.json')['authorities'] as string[];
      return new ProofOfAuthority(authorities);
    }
    case 'pos':
      return new ProofOfStake();
    case 'pbft':
      return new PBFT();
    case 'poet': {
      const seed = docFor('consensus-poet.json')['seed'] as string;
      return new ProofOfElapsedTime(seed);
    }
    case 'avalanche':
      return new Avalanche('snowball');
    case 'beacon':
      return new RandomnessBeacon();
    case 'pox': {
      const doc = docFor('consensus-pox.json');
      const stackers = (doc['stackers'] as Array<{ locker: string; amount: number }>).map(
        (s) => ({ locker: s.locker, amount: s.amount }),
      );
      return new ProofOfTransfer(
        doc['seed'] as string,
        doc['cycle_length'] as number,
        stackers,
      );
    }
    case 'ouroboros': {
      const doc = docFor('consensus-ouroboros.json');
      const stakeholders = (
        doc['stakeholders'] as Array<{ id: string; stake: number; pk: string }>
      ).map((s) => ({ id: s.id, stake: s.stake, pk: s.pk }));
      return new Ouroboros(doc['nonce'] as string, doc['epoch_length'] as number, stakeholders);
    }
    case 'tendermint':
      return new Tendermint();
    case 'hotstuff':
      return new HotStuff();
    default:
      throw new Error(`unknown engine ${engine}`);
  }
}

function parseReplayMessage(json: string): JsonValue | undefined {
  try {
    return parseJson(json);
  } catch (err) {
    if (err instanceof CanonicalError) return undefined;
    throw err;
  }
}

function avalancheFromCase(caseDoc: Record<string, unknown>): Avalanche {
  const steps = caseDoc['steps'] as Array<Record<string, unknown>>;
  const phase = steps[0]!['phase'] as string;
  return new Avalanche(phase);
}

function replayTwin(
  steps: Array<Record<string, unknown>>,
  factory: () => ConsensusObject,
): void {
  const left = factory();
  const right = factory();
  assert.equal(
    left.emitStateMemento().canonicalDigest,
    right.emitStateMemento().canonicalDigest,
  );
  for (const [index, step] of steps.entries()) {
    const message = parseReplayMessage(String(step['message_json']));
    if (message === undefined) {
      assert.equal(step['accepted'], false, `step ${index}`);
      continue;
    }
    const accepted = left.isValid(message);
    assert.equal(accepted, step['accepted'], `step ${index}`);
    assert.equal(right.isValid(message), accepted);
    if (accepted) {
      left.addMessage(message);
      right.addMessage(message);
    }
    assert.deepEqual(left.state(), right.state(), `step ${index}`);
    assert.equal(
      left.emitStateMemento().canonicalDigest,
      right.emitStateMemento().canonicalDigest,
      `step ${index}`,
    );
  }
}

for (const [engine, vector] of ENGINE_VECTORS) {
  const doc = tryLoad(vector);
  if (doc === null) {
    test.skip(`${vector} not generated`);
    continue;
  }
  const replay = (doc['replay'] as Array<Record<string, unknown>> | undefined) ?? [];
  for (const caseDoc of replay) {
    const name = String(caseDoc['name'] ?? 'unnamed');
    test(`replay twin convergence ${engine}:${name}`, () => {
      const factory =
        engine === 'avalanche'
          ? () => avalancheFromCase(caseDoc)
          : () => makeEngine(engine);
      replayTwin(caseDoc['steps'] as Array<Record<string, unknown>>, factory);
    });
  }
}

for (const [engine] of ENGINE_VECTORS) {
  test(`empty memento matches pair ${engine}`, () => {
    const a = makeEngine(engine);
    const b = makeEngine(engine);
    const da = a.emitStateMemento().canonicalDigest;
    const db = b.emitStateMemento().canonicalDigest;
    assert.equal(da, db);
    if (engine !== 'pos') {
      assert.ok(da);
    }
    assert.equal(a.isMerkelized(), true);
  });

  test(`rejects non-object ${engine}`, () => {
    const obj = makeEngine(engine);
    for (const bad of [null, [], '', 1, true] as JsonValue[]) {
      assert.equal(obj.isValid(bad), false);
    }
  });

  test(`rejects wrong consensus tag ${engine}`, () => {
    const obj = makeEngine(engine);
    assert.equal(obj.isValid({ consensus: 'not-a-real-engine', phase: 'x' }), false);
  });
}

test('pbft duplicate prepare does not double count', () => {
  const obj = new PBFT();
  const digest = merkleDigest('hello');
  const base = {
    consensus: 'pbft',
    digest,
    sequence: 1,
    view: 0,
  };
  const pre = {
    ...base,
    phase: 'pre-prepare',
    replica: 'r0',
    value: 'hello',
  };
  const prep = { ...base, phase: 'prepare', replica: 'r0' };
  assert.ok(obj.isValid(pre) && obj.addMessage(pre));
  assert.ok(obj.isValid(prep) && obj.addMessage(prep));
  assert.ok(obj.isValid(prep) && obj.addMessage(prep));
  assert.equal((obj.state() as { prepares: number }).prepares, 1);
});

test('pbft unknown replica rejected', () => {
  const obj = new PBFT();
  const digest = merkleDigest('v');
  const msg = {
    consensus: 'pbft',
    phase: 'prepare',
    replica: 'r9',
    sequence: 1,
    view: 0,
    digest,
  };
  assert.equal(obj.isValid(msg), false);
});

test('tendermint wrong height round ignored', () => {
  const obj = new Tendermint();
  const digest = merkleDigest('v');
  const msg = {
    consensus: 'tendermint',
    phase: 'prevote',
    replica: 'r0',
    height: 9,
    round: 0,
    digest,
  };
  assert.equal(obj.isValid(msg), true);
  const before = obj.state();
  obj.addMessage(msg);
  assert.deepEqual(obj.state(), before);
});

test('pow rejects bad work', () => {
  const obj = new ProofOfWork(4);
  const msg = {
    consensus: 'pow',
    height: 1,
    id: 'f'.repeat(64),
    miner: 'alice',
    nonce: 0,
    parent: '',
    payload: 'x',
  };
  assert.equal(obj.isValid(msg), false);
});

test('avalanche constructor bounds', () => {
  assert.throws(() => new Avalanche('nope'), RangeError);
  assert.throws(() => new Avalanche('slush', 0), RangeError);
  assert.throws(() => new Avalanche('slush', 2, 1), RangeError);
});

test('hotstuff empty merkle head stable', () => {
  const a = new HotStuff();
  const b = new HotStuff();
  assert.deepEqual(a.getStateDigests(), b.getStateDigests());
});