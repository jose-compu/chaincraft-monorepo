/** Node preset — SPEC/features/node-preset.md. */

import type { JsonValue } from './canonical.ts';
import { TransferChain } from './chain.ts';
import { makeDriver, OURO_EPOCH, OURO_NONCE, ouroTable } from './chainDriver.ts';
import { Avalanche } from './consensusAvalanche.ts';
import { RandomnessBeacon } from './consensusBeacon.ts';
import { Ouroboros } from './consensusOuroboros.ts';
import { PBFT } from './consensusPbft.ts';
import { ProofOfAuthority } from './consensusPoa.ts';
import { ProofOfElapsedTime } from './consensusPoet.ts';
import { ProofOfStake } from './consensusPos.ts';
import { ProofOfWork } from './consensusPow.ts';
import { ProofOfTransfer } from './consensusPox.ts';
import { CrdtKv } from './crdt.ts';
import { BalanceLedger, DEFAULT_ALLOCATIONS as BALANCE_DEFAULT } from './ledgerBalance.ts';
import { UtxoLedger, DEFAULT_ALLOCATIONS as UTXO_DEFAULT } from './ledgerUtxo.ts';
import { PubSub } from './pubsub.ts';

const CONSENSUS = new Set([
  'pow',
  'poa',
  'pos',
  'pbft',
  'poet',
  'avalanche',
  'beacon',
  'pox',
  'ouroboros',
]);

export const PROTOCOLS = new Set(['transfer', 'balance', 'utxo', 'crdt', 'pubsub', ...CONSENSUS]);

export const BLOCKTIME_POW_MS = 3000;
export const BLOCKTIME_DEFAULT_MS = 2000;

const TRANSFER_CONSENSUS = new Set([
  'pow',
  'poa',
  'pos',
  'pbft',
  'poet',
  'avalanche',
  'beacon',
  'pox',
  'ouroboros',
  'tendermint',
  'hotstuff',
]);

/** Recommended automatic block interval for a preset protocol (does not start timers). */
export function defaultBlockTimeMs(protocol: string, consensus?: string): number {
  if (protocol === 'transfer') {
    if (consensus === undefined) throw new RangeError('consensus required for transfer');
    if (!TRANSFER_CONSENSUS.has(consensus)) throw new RangeError('invalid consensus');
    return consensus === 'pow' ? BLOCKTIME_POW_MS : BLOCKTIME_DEFAULT_MS;
  }
  if (!PROTOCOLS.has(protocol)) throw new RangeError('invalid protocol');
  return protocol === 'pow' ? BLOCKTIME_POW_MS : BLOCKTIME_DEFAULT_MS;
}

const CONSENSUS_EXTRA: Record<string, ReadonlySet<string>> = {
  pow: new Set(['difficulty']),
  poa: new Set(['authorities']),
  pbft: new Set(['replicas']),
  poet: new Set(['seed']),
  pox: new Set(['seed', 'cycle_length', 'stackers']),
};

function isWireInt(value: JsonValue | undefined): value is number {
  return typeof value === 'number' && Number.isSafeInteger(value);
}

function meshAllowed(protocol: string): Set<string> {
  const base = new Set(['protocol', 'listen', 'peers', 'udp', 'block_time_ms']);
  const extra = CONSENSUS_EXTRA[protocol];
  if (extra !== undefined) {
    for (const key of extra) base.add(key);
  }
  return base;
}

function browserAllowed(protocol: string): Set<string> {
  const base = new Set(['protocol', 'webrtc', 'peers', 'block_time_ms']);
  const extra = CONSENSUS_EXTRA[protocol];
  if (extra !== undefined) {
    for (const key of extra) base.add(key);
  }
  return base;
}

export type PresetObject =
  | BalanceLedger
  | UtxoLedger
  | CrdtKv
  | PubSub
  | ProofOfWork
  | ProofOfAuthority
  | ProofOfStake
  | PBFT
  | ProofOfElapsedTime
  | Avalanche
  | RandomnessBeacon
  | ProofOfTransfer
  | Ouroboros;

export function isValidObject(obj: PresetObject, message: JsonValue): boolean {
  return obj.isValid(message);
}

export function addObjectMessage(obj: PresetObject, message: JsonValue): void {
  obj.addMessage(message);
}

export function rejectUnknown(config: Record<string, JsonValue>, allowed: ReadonlySet<string>): void {
  for (const key of Object.keys(config)) {
    if (!allowed.has(key)) throw new Error(`unknown config key: ${key}`);
  }
}

export function jsonI64Map(value: JsonValue): Record<string, number> {
  const obj = value !== null && typeof value === 'object' && !Array.isArray(value)
    ? (value as Record<string, JsonValue>)
    : undefined;
  if (obj === undefined) throw new Error('genesis must be an object');
  const map: Record<string, number> = {};
  for (const [k, v] of Object.entries(obj)) {
    if (typeof v !== 'number' || !Number.isSafeInteger(v)) {
      throw new Error('genesis values must be integers');
    }
    map[k] = v;
  }
  return map;
}

export function jsonBool(value: JsonValue | undefined): boolean | undefined {
  return typeof value === 'boolean' ? value : undefined;
}

export function consensusObject(protocol: string, config: Record<string, JsonValue>): PresetObject {
  switch (protocol) {
    case 'poa': {
      const authorities = stringList(config['authorities']) ?? ['alice'];
      return new ProofOfAuthority(authorities);
    }
    case 'pow': {
      const difficulty =
        typeof config['difficulty'] === 'number' && Number.isSafeInteger(config['difficulty'])
          ? config['difficulty']
          : 2;
      return new ProofOfWork(difficulty);
    }
    case 'pos':
      return new ProofOfStake();
    case 'pbft': {
      const replicas = stringList(config['replicas']);
      return replicas === undefined ? new PBFT() : new PBFT(replicas);
    }
    case 'poet': {
      const seed =
        typeof config['seed'] === 'string' ? config['seed'] : 'chaincraft-poet-genesis';
      return new ProofOfElapsedTime(seed);
    }
    case 'avalanche':
      return new Avalanche('slush');
    case 'beacon':
      return new RandomnessBeacon();
    case 'pox': {
      const defaultSeed = '0'.repeat(64);
      const seed = typeof config['seed'] === 'string' ? config['seed'] : defaultSeed;
      const cycle =
        typeof config['cycle_length'] === 'number' && Number.isSafeInteger(config['cycle_length'])
          ? config['cycle_length']
          : 3;
      const stackers =
        config['stackers'] === undefined
          ? [{ locker: 'alice', amount: 100 }]
          : parseStackers(config['stackers']);
      return new ProofOfTransfer(seed, cycle, stackers);
    }
    case 'ouroboros':
      return new Ouroboros(OURO_NONCE, OURO_EPOCH, ouroTable());
    default:
      throw new Error('invalid protocol');
  }
}

function stringList(value: JsonValue | undefined): string[] | undefined {
  if (!Array.isArray(value)) return undefined;
  const out: string[] = [];
  for (const item of value) {
    if (typeof item !== 'string') return undefined;
    out.push(item);
  }
  return out;
}

function parseStackers(value: JsonValue | undefined): { locker: string; amount: number }[] {
  if (!Array.isArray(value) || value.length === 0) {
    throw new RangeError('stackers must be non-empty');
  }
  const out: { locker: string; amount: number }[] = [];
  for (const item of value) {
    if (Array.isArray(item)) {
      throw new RangeError('stackers entry must be an object');
    }
    if (item === null || typeof item !== 'object') {
      throw new RangeError('stackers entry must be an object');
    }
    const locker = (item as Record<string, JsonValue>)['locker'];
    const amount = (item as Record<string, JsonValue>)['amount'];
    if (typeof locker !== 'string' || locker.length === 0) {
      throw new RangeError('each locker must be a non-empty string');
    }
    if (!isWireInt(amount) || amount < 1) {
      throw new RangeError('each amount must be an integer >= 1');
    }
    out.push({ locker, amount });
  }
  return out;
}

export function validateConsensusConfig(
  protocol: string,
  config: Record<string, JsonValue>,
  mesh: boolean = true,
): void {
  rejectUnknown(config, mesh ? meshAllowed(protocol) : browserAllowed(protocol));
  if (config['block_time_ms'] !== undefined) {
    const bt = config['block_time_ms'];
    if (typeof bt === 'number' && !Number.isFinite(bt)) {
      throw new RangeError('block_time_ms must be a positive integer');
    }
    if (!isWireInt(bt) || bt < 1) {
      throw new RangeError('block_time_ms must be a positive integer');
    }
  }
  if (protocol === 'pow' && config['difficulty'] !== undefined) {
    const difficulty = config['difficulty'];
    if (!isWireInt(difficulty) || difficulty < 1 || difficulty > 64) {
      throw new RangeError('difficulty must be in 1..64');
    }
  }
  if (protocol === 'poa' && config['authorities'] !== undefined) {
    const authorities = config['authorities'];
    if (!Array.isArray(authorities) || authorities.length === 0) {
      throw new RangeError('authorities must be non-empty');
    }
    const seen = new Set<string>();
    for (const authority of authorities) {
      if (typeof authority !== 'string' || authority.length === 0) {
        throw new RangeError('each authority must be a non-empty string');
      }
      if (seen.has(authority)) throw new RangeError('authorities must be distinct');
      seen.add(authority);
    }
  }
  if (protocol === 'pbft' && config['replicas'] !== undefined) {
    const replicas = stringList(config['replicas']);
    if (replicas === undefined || replicas.length === 0 || new Set(replicas).size !== replicas.length) {
      throw new RangeError('replicas must be unique non-empty ids');
    }
  }
  if (protocol === 'poet' && config['seed'] !== undefined) {
    const seed = config['seed'];
    if (typeof seed !== 'string' || seed.length === 0) {
      throw new RangeError('seed must be a non-empty string');
    }
  }
  if (protocol === 'pox') {
    if (config['seed'] !== undefined) {
      const seed = config['seed'];
      if (typeof seed !== 'string' || !/^[0-9a-f]{64}$/.test(seed)) {
        throw new RangeError('seed must be 64 lowercase hex characters');
      }
    }
    if (config['cycle_length'] !== undefined) {
      const cycle = config['cycle_length'];
      if (!isWireInt(cycle) || cycle < 1) {
        throw new RangeError('cycle_length must be an integer >= 1');
      }
    }
    if (config['stackers'] !== undefined) {
      parseStackers(config['stackers']);
    }
  }
}

export interface PresetTarget {
  readonly protocol: string;
  readonly chain: TransferChain | undefined;
  readonly object: PresetObject | undefined;
}

export function buildTarget(map: Record<string, JsonValue>, mesh: boolean): PresetTarget {
  const protocol = map['protocol'];
  if (typeof protocol !== 'string' || !PROTOCOLS.has(protocol)) {
    throw new Error('invalid protocol');
  }
  if (protocol === 'transfer') {
    const keys = mesh
      ? new Set([
          'protocol',
          'consensus',
          'genesis',
          'reward',
          'reward_schedule',
          'authorities',
          'listen',
          'peers',
          'udp',
          'block_time_ms',
        ])
      : new Set([
          'protocol',
          'consensus',
          'genesis',
          'reward',
          'reward_schedule',
          'authorities',
          'webrtc',
          'peers',
          'block_time_ms',
        ]);
    rejectUnknown(map, keys);
    if (map['reward'] !== undefined && map['reward_schedule'] !== undefined) {
      throw new Error('reward and reward_schedule are mutually exclusive');
    }
    const consensus = map['consensus'];
    if (typeof consensus !== 'string') throw new Error('consensus required for transfer');
    const genesisVal = map['genesis'];
    if (genesisVal === undefined) throw new Error('genesis required');
    const genesis = jsonI64Map(genesisVal);
    const reward =
      typeof map['reward'] === 'number' && Number.isSafeInteger(map['reward']) ? map['reward'] : 0;
    const rewardSchedule = map['reward_schedule'];
    const opts: JsonValue = {};
    if (consensus === 'poa') {
      const authorities = map['authorities'];
      if (!Array.isArray(authorities) || authorities.length === 0) {
        throw new Error('authorities required for poa');
      }
      (opts as Record<string, JsonValue>)['authorities'] = authorities;
    }
    const driver = makeDriver(consensus, opts);
    const chain = new TransferChain(
      genesis,
      reward,
      driver,
      rewardSchedule === undefined
        ? undefined
        : typeof rewardSchedule === 'string'
          ? rewardSchedule
          : rewardSchedule,
    );
    return { protocol, chain, object: undefined };
  }
  if (protocol === 'balance') {
    const keys = mesh
      ? new Set(['protocol', 'genesis', 'listen', 'peers', 'udp', 'block_time_ms'])
      : new Set(['protocol', 'genesis', 'webrtc', 'peers', 'block_time_ms']);
    rejectUnknown(map, keys);
    const genesis = map['genesis'] === undefined ? { ...BALANCE_DEFAULT } : jsonI64Map(map['genesis']);
    return { protocol, chain: undefined, object: new BalanceLedger(genesis) };
  }
  if (protocol === 'utxo') {
    const keys = mesh
      ? new Set(['protocol', 'genesis', 'listen', 'peers', 'udp', 'block_time_ms'])
      : new Set(['protocol', 'genesis', 'webrtc', 'peers', 'block_time_ms']);
    rejectUnknown(map, keys);
    const genesis = map['genesis'] === undefined ? { ...UTXO_DEFAULT } : jsonI64Map(map['genesis']);
    return { protocol, chain: undefined, object: new UtxoLedger(genesis) };
  }
  if (protocol === 'crdt') {
    const keys = mesh
      ? new Set(['protocol', 'listen', 'peers', 'udp', 'block_time_ms'])
      : new Set(['protocol', 'webrtc', 'peers', 'block_time_ms']);
    rejectUnknown(map, keys);
    return { protocol, chain: undefined, object: new CrdtKv() };
  }
  if (protocol === 'pubsub') {
    const keys = mesh
      ? new Set(['protocol', 'listen', 'peers', 'udp', 'block_time_ms'])
      : new Set(['protocol', 'webrtc', 'peers', 'block_time_ms']);
    rejectUnknown(map, keys);
    return { protocol, chain: undefined, object: new PubSub() };
  }
  validateConsensusConfig(protocol, map, mesh);
  return { protocol, chain: undefined, object: consensusObject(protocol, map) };
}
