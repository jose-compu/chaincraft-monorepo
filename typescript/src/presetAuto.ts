/** Automatic preset ticks — SPEC/features/node-preset.md § block_time_ms. */

import type { JsonValue } from './canonical.ts';
import { payloadDigest } from './canonical.ts';
import { blockId as powBlockId, meetsWork } from './consensusPow.ts';
import { proposerFor as poaProposerFor } from './consensusPoa.ts';
import { proposerFor as posProposerFor } from './consensusPos.ts';

const PBFT_ROUND_STEPS = [
  { phase: 'pre-prepare', replica: 'r0' },
  { phase: 'prepare', replica: 'r0' },
  { phase: 'prepare', replica: 'r1' },
  { phase: 'prepare', replica: 'r2' },
  { phase: 'commit', replica: 'r0' },
  { phase: 'commit', replica: 'r1' },
  { phase: 'commit', replica: 'r2' },
] as const;

const BEACON_PULSES: JsonValue[] = [
  {
    consensus: 'beacon',
    height: 0,
    output: '3accb300379f9878f003b44970f06547837d3b31479eb9f3e668e6a6192aa52c',
    pk: '02f9308a019258c31049344f85f89d5229b531c845836f99b08601f113bce036f9',
    previous: '0000000000000000000000000000000000000000000000000000000000000000',
    proof:
      '6435f4c6e9937a6be125861ae81d8da258659ee92e85a8483dda0eb2e304aa116ea2ab2c3b4a024408231aa14e18d97ddb4182a335ee2273e10e4ae065ccd61d',
  },
  {
    consensus: 'beacon',
    height: 1,
    output: 'c7a65d01e4bc67de0e9b90f36f559da569037a00dfa8a053914aeb3a85005014',
    pk: '032c8c31fc9f990c6b55e3865a184a4ce50e09481f2eaeb3e60ec1cea13a6ae645',
    previous: '3accb300379f9878f003b44970f06547837d3b31479eb9f3e668e6a6192aa52c',
    proof:
      '348b2925573bda3065c39199e97483ccd1675aed827eabed30ee27589a9e93b13c2ea3be935c53e1b03d46a1d76baddd7b0f57c3436ffee07c06832f5af03ee2',
  },
];

const POET_TICKETS: JsonValue[] = [
  {
    author: 'alice',
    consensus: 'poet',
    payload: 'one',
    proof: '6ff6800f0397aee1c8406dfd6d12ddb502af5335ef18052e18ab3d71438f3a1a',
    wait: 2,
  },
  {
    author: 'bob',
    consensus: 'poet',
    payload: 'two',
    proof: '6a0977045afb8f07bb35a868de75122052e6e8cb77e0ca2ea4d7a9d4081a9588',
    wait: 1,
  },
];

const OURO_BLOCKS: JsonValue[] = [
  {
    consensus: 'ouroboros',
    leader: 'alice',
    output: '2887def627e432ef70dd01740cb622d4defeec4cba8565bd7fa486e74b4f30e5',
    parent: '',
    payload: 'one',
    pk: '02f9308a019258c31049344f85f89d5229b531c845836f99b08601f113bce036f9',
    proof:
      '9a0785017bbe1d24c2b92985abba7ee1c2ac41f36aab918876dcc3a90732c74d5a3001e5b4c0313536cc07714b5bbc72a628a0a6e1118de31e06f3e790996784',
    slot: 1,
  },
  {
    consensus: 'ouroboros',
    leader: 'alice',
    output: '8fc770d30a2ea18ed205174d86fb36c4856b8d2ee3b2f2547684178f1fae7a52',
    parent: '0451901b26bee78dad916f545b817b176a6633c8f48c99e81be7b42e5f0325ba',
    payload: 'two',
    pk: '02f9308a019258c31049344f85f89d5229b531c845836f99b08601f113bce036f9',
    proof:
      '6e98757c8d5792e975bd1688592432d649ea8e1d8a82de53750e3fe95856b16d371a753e174fc5d43df71f15309e99e65c21a5356395978388b47bd6564f7cf9',
    slot: 2,
  },
];

export interface PresetAutoActions {
  state(): JsonValue;
  submit(message: JsonValue): boolean;
  produce?(time: number, producer?: string): JsonValue | undefined;
}

export interface PresetAutoContext {
  poetIdx: number;
  beaconIdx: number;
  ouroIdx: number;
  crdtN: number;
  pubN: number;
  avaInit: boolean;
  avaFlip: boolean;
  pbftSeq: number;
  pbftValue: string;
  pbftDigest: string;
  pbftQueue: Array<{ phase: string; replica: string }> | null;
  transferTime: number;
  actor: string;
}

export function newPresetAutoContext(actor = 'alice'): PresetAutoContext {
  return {
    poetIdx: 0,
    beaconIdx: 0,
    ouroIdx: 0,
    crdtN: 0,
    pubN: 0,
    avaInit: false,
    avaFlip: false,
    pbftSeq: 0,
    pbftValue: '',
    pbftDigest: '',
    pbftQueue: null,
    transferTime: 0,
    actor,
  };
}

function isWireInt(value: JsonValue | undefined): value is number {
  return typeof value === 'number' && Number.isSafeInteger(value);
}

export function parseBlockTimeMs(config: Record<string, JsonValue>): number | undefined {
  const raw = config['block_time_ms'];
  if (raw === undefined) return undefined;
  if (typeof raw === 'number' && !Number.isFinite(raw)) {
    throw new RangeError('block_time_ms must be a positive integer');
  }
  if (!isWireInt(raw) || raw < 1) {
    throw new RangeError('block_time_ms must be a positive integer');
  }
  return raw;
}

function authoritiesFromConfig(config: Record<string, JsonValue>): string[] {
  const auth = config['authorities'];
  if (Array.isArray(auth) && auth.every((a) => typeof a === 'string')) {
    return auth as string[];
  }
  return ['alice', 'bob'];
}

function powDifficulty(config: Record<string, JsonValue>): number {
  const d = config['difficulty'];
  return isWireInt(d) ? d : 2;
}

function ensurePbftRound(ctx: PresetAutoContext, st: Record<string, JsonValue>): void {
  const sequence = typeof st['sequence'] === 'number' ? st['sequence'] : 1;
  if (ctx.pbftSeq !== sequence || !ctx.pbftQueue?.length) {
    ctx.pbftSeq = sequence;
    ctx.pbftValue = `preset-auto-pbft-seq-${sequence}`;
    ctx.pbftDigest = payloadDigest(ctx.pbftValue);
    ctx.pbftQueue = PBFT_ROUND_STEPS.map((step) => ({ ...step }));
  }
}

function minePowBlock(
  st: Record<string, JsonValue>,
  miner: string,
  difficulty: number,
): JsonValue | undefined {
  const parent = typeof st['tip'] === 'string' ? st['tip'] : '';
  const height = (typeof st['height'] === 'number' ? st['height'] : 0) + 1;
  const payload = `auto ${height}`;
  for (let nonce = 0; nonce < 5_000_000; nonce += 1) {
    const id = powBlockId(height, miner, nonce, parent, payload);
    if (meetsWork(id, difficulty)) {
      return { consensus: 'pow', height, miner, nonce, parent, payload };
    }
  }
  return undefined;
}

export function advancePresetAuto(
  config: Record<string, JsonValue>,
  ctx: PresetAutoContext,
  actions: PresetAutoActions,
): boolean {
  const protocol = config['protocol'];
  if (typeof protocol !== 'string') return false;
  const stRaw = actions.state();
  const st =
    stRaw !== null && typeof stRaw === 'object' && !Array.isArray(stRaw)
      ? (stRaw as Record<string, JsonValue>)
      : {};

  if (protocol === 'transfer') {
    const produce = actions.produce;
    if (produce === undefined) return false;
  ctx.transferTime += 1;
    const block = produce(ctx.transferTime, ctx.actor);
    return block !== undefined;
  }

  if (protocol === 'pow') {
    const msg = minePowBlock(st, ctx.actor, powDifficulty(config));
    return msg !== undefined && actions.submit(msg);
  }

  if (protocol === 'poa') {
    const height = (typeof st['height'] === 'number' ? st['height'] : 0) + 1;
    const parent = typeof st['tip'] === 'string' ? st['tip'] : '';
    const authorities = authoritiesFromConfig(config);
    const proposer = poaProposerFor(height, authorities);
    const payload = `auto ${height}`;
    return actions.submit({
      consensus: 'poa',
      height,
      parent,
      payload,
      proposer,
    });
  }

  if (protocol === 'pos') {
    const slot = (typeof st['slot'] === 'number' ? st['slot'] : 0) + 1;
    const payload = `auto slot ${slot}`;
    for (const proposer of ['alice', 'bob', 'carol']) {
      if (proposer !== posProposerFor(slot, 'chaincraft-pos-v1', { alice: 2, bob: 1, carol: 1 })) {
        continue;
      }
      if (actions.submit({ consensus: 'pos', slot, proposer, payload })) return true;
    }
    return false;
  }

  if (protocol === 'pbft') {
    ensurePbftRound(ctx, st);
    const step = ctx.pbftQueue?.shift();
    if (step === undefined) return false;
    const view = typeof st['view'] === 'number' ? st['view'] : 0;
    const msg: Record<string, JsonValue> = {
      consensus: 'pbft',
      phase: step.phase,
      view,
      sequence: ctx.pbftSeq,
      digest: ctx.pbftDigest,
      replica: step.replica,
    };
    if (step.phase === 'pre-prepare') msg['value'] = ctx.pbftValue;
    return actions.submit(msg);
  }

  if (protocol === 'poet') {
    const t = POET_TICKETS[ctx.poetIdx % POET_TICKETS.length];
    ctx.poetIdx += 1;
    return actions.submit({ ...(t as Record<string, JsonValue>) });
  }

  if (protocol === 'avalanche') {
    if (!ctx.avaInit) {
      ctx.avaInit = true;
      return actions.submit({ consensus: 'avalanche', op: 'init', color: 'blue' });
    }
    const votes: JsonValue[] = ctx.avaFlip ? ['blue', 'red'] : ['blue', 'blue'];
    ctx.avaFlip = !ctx.avaFlip;
    return actions.submit({ consensus: 'avalanche', op: 'round', votes });
  }

  if (protocol === 'beacon') {
    const pulse = BEACON_PULSES[ctx.beaconIdx % BEACON_PULSES.length];
    ctx.beaconIdx += 1;
    return pulse !== undefined && actions.submit(pulse);
  }

  if (protocol === 'pox') {
    const blockHeight = typeof st['open_height'] === 'number' ? st['open_height'] : 1;
    return actions.submit({
      consensus: 'pox',
      kind: 'bid',
      miner: 'alice',
      block_height: blockHeight,
      btc_out: 7,
    });
  }

  if (protocol === 'ouroboros') {
    const block = OURO_BLOCKS[ctx.ouroIdx % OURO_BLOCKS.length];
    ctx.ouroIdx += 1;
    return block !== undefined && actions.submit(block);
  }

  if (protocol === 'crdt') {
    ctx.crdtN += 1;
    return actions.submit({
      app: 'crdt',
      op: 'set',
      key: 'note',
      writer: ctx.actor,
      ts: ctx.crdtN,
      value: `auto ${ctx.crdtN}`,
    });
  }

  if (protocol === 'pubsub') {
    ctx.pubN += 1;
    actions.submit({ app: 'pubsub', op: 'subscribe', room: 'playground', author: ctx.actor });
    return actions.submit({
      app: 'pubsub',
      op: 'publish',
      room: 'playground',
      author: ctx.actor,
      text: `auto ${ctx.pubN}`,
      seq: ctx.pubN,
    });
  }

  if (protocol === 'balance') {
    const nonces = st['nonces'];
    const nonce =
      nonces !== null && typeof nonces === 'object' && !Array.isArray(nonces)
        ? ((nonces as Record<string, JsonValue>)['alice'] as number | undefined) ?? 0
        : 0;
    return actions.submit({
      ledger: 'balance',
      sender: 'alice',
      recipient: 'bob',
      amount: 1,
      fee: 0,
      nonce,
    });
  }

  if (protocol === 'utxo') {
    const utxos = st['utxos'];
    const coin =
      Array.isArray(utxos) && utxos[0] !== null && typeof utxos[0] === 'object'
        ? ((utxos[0] as Record<string, JsonValue>)['id'] as string | undefined)
        : undefined;
    const id = coin ?? 'genesis:alice';
    return actions.submit({
      ledger: 'utxo',
      fee: 0,
      inputs: [id],
      outputs: [
        { owner: 'bob', value: 1 },
        { owner: 'alice', value: 49 },
      ],
    });
  }

  return false;
}

export type BrowserAutoTimer = ReturnType<typeof setInterval>;

export interface PresetAutoController {
  blockTimeMs(): number | undefined;
  pauseAutoProduce(): void;
  resumeAutoProduce(): void;
  isAutoProducePaused(): boolean;
  setBlockTimeMs(ms: number): void;
  stopAutoProduce(): void;
}

export function attachPresetAutoProducer(
  config: Record<string, JsonValue>,
  actions: PresetAutoActions,
  actor?: string,
): PresetAutoController & { ctx: PresetAutoContext } {
  const ctx = newPresetAutoContext(actor);
  let blockTimeMs = parseBlockTimeMs(config);
  let paused = false;
  let timer: BrowserAutoTimer | undefined;
  let inFlight = false;

  const runTick = (): void => {
    if (paused || inFlight || blockTimeMs === undefined) return;
    inFlight = true;
    try {
      advancePresetAuto(config, ctx, actions);
    } finally {
      inFlight = false;
    }
  };

  const schedule = (): void => {
    if (timer !== undefined) {
      clearInterval(timer);
      timer = undefined;
    }
    if (blockTimeMs !== undefined && blockTimeMs > 0) {
      timer = setInterval(runTick, blockTimeMs);
    }
  };

  if (blockTimeMs !== undefined) schedule();

  return {
    ctx,
    pauseAutoProduce(): void {
      paused = true;
    },
    resumeAutoProduce(): void {
      paused = false;
    },
    isAutoProducePaused(): boolean {
      return paused;
    },
    setBlockTimeMs(ms: number): void {
      if (!Number.isFinite(ms) || !Number.isSafeInteger(ms) || ms < 1) {
        throw new RangeError('block_time_ms must be a positive integer');
      }
      blockTimeMs = ms;
      schedule();
    },
    blockTimeMs(): number | undefined {
      return blockTimeMs;
    },
    stopAutoProduce(): void {
      if (timer !== undefined) clearInterval(timer);
      timer = undefined;
      blockTimeMs = undefined;
    },
  };
}