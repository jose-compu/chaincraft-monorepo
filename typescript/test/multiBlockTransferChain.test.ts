import assert from 'node:assert/strict';
import { test } from 'node:test';

import { type JsonValue, hexToBytes } from '../src/canonical.ts';
import {
  TransferChain,
  blockId,
  signTransfer,
  transactionId,
  verifyTransfer,
} from '../src/chain.ts';
import { makeDriver } from '../src/chainDriver.ts';
import { blockId as powBlockId, meetsWork } from '../src/consensusPow.ts';
import { SCHNORR, publicKeyHex } from '../src/crypto.ts';

const SECKEY_ALICE = hexToBytes(
  '0000000000000000000000000000000000000000000000000000000000000003',
);
const SECKEY_BOB = hexToBytes(
  'c9afa9d845ba75166b5c215767b1d6934e50c3db36e89b127b8a622b120f6721',
);
const SECKEY_MINER = hexToBytes(
  '0000000000000000000000000000000000000000000000000000000000000004',
);
const AUX = new Uint8Array(32);
const FAUCET_ALICE = 1000;
const FAUCET_BOB = 200;
const COINBASE = 50;
const MINERS = ['miner_a', 'miner_b', 'miner_c'] as const;
const DIFFICULTY = 1;

const ALICE_PK = publicKeyHex(SCHNORR, SECKEY_ALICE);
const BOB_PK = publicKeyHex(SCHNORR, SECKEY_BOB);
const MINER_COINBASE_PK = publicKeyHex(SCHNORR, SECKEY_MINER);

function faucetGenesis(): Record<string, number> {
  return { [ALICE_PK]: FAUCET_ALICE, [BOB_PK]: FAUCET_BOB };
}

function faucetSupply(): number {
  return FAUCET_ALICE + FAUCET_BOB;
}

function newChain(): TransferChain {
  const driver = makeDriver('pow', { difficulty: DIFFICULTY });
  return new TransferChain(faucetGenesis(), 0, driver, { kind: 'fixed', initial: COINBASE });
}

function assertFaucet(state: JsonValue): void {
  assert.equal(bal(state, ALICE_PK), FAUCET_ALICE);
  assert.equal(bal(state, BOB_PK), FAUCET_BOB);
}

function signTx(
  senderPk: string,
  sk: Uint8Array,
  recipient: string,
  amount: number,
  fee: number,
  nonce: number,
): JsonValue {
  return signTransfer({ amount, fee, nonce, recipient, sender: senderPk }, sk, AUX);
}

function bal(state: JsonValue, account: string): number {
  const st = state as Record<string, JsonValue>;
  const balances = st['balances'] as Record<string, number>;
  return balances[account] ?? 0;
}

function supply(state: JsonValue): number {
  return (state as Record<string, JsonValue>)['total_supply'] as number;
}

function assertPowBlock(block: JsonValue, prevTip: string, height: number): string {
  const obj = block as Record<string, JsonValue>;
  assert.equal(obj['chain'], 'transfer');
  const header = obj['header'] as Record<string, JsonValue>;
  assert.equal(header['height'], height);
  assert.equal(header['parent'], prevTip);
  const bid = blockId(header);
  const proof = obj['proof'] as Record<string, JsonValue>;
  assert.equal(proof['consensus'], 'pow');
  assert.equal(proof['payload'], bid);
  assert.equal(proof['miner'], header['producer']);
  const digest = proof['id'] as string;
  assert.ok(meetsWork(digest, DIFFICULTY));
  const recomputed = powBlockId(
    proof['height'] as number,
    proof['miner'] as string,
    proof['nonce'] as number,
    proof['parent'] as string,
    proof['payload'] as string,
  );
  assert.equal(recomputed, digest);
  const txs = (obj['transactions'] as JsonValue[]) ?? [];
  for (const tx of txs) assert.ok(verifyTransfer(tx));
  return bid;
}

test('multi-block transfer chain pow rewards transfers replay', () => {
  const chain = newChain();
  const st0 = chain.state();
  assert.equal((st0 as Record<string, JsonValue>)['height'], 0);
  assertFaucet(st0);
  assert.equal(supply(st0), faucetSupply());

  const blocks: JsonValue[] = [];
  let tip = '';
  for (let i = 0; i < 6; i++) {
    const miner = MINERS[i % MINERS.length]!;
    const block = chain.produce(10_000 + i, miner);
    assert.ok(block);
    tip = assertPowBlock(block!, tip, i + 1);
    blocks.push(block!);
  }
  let st = chain.state();
  assert.equal((st as Record<string, JsonValue>)['height'], 6);
  assertFaucet(st);
  assert.equal(supply(st), faucetSupply() + COINBASE * 6);
  assert.equal(bal(st, 'miner_a'), COINBASE * 2);
  assert.equal(bal(st, 'miner_b'), COINBASE * 2);
  assert.equal(bal(st, 'miner_c'), COINBASE * 2);

  const block7 = chain.produce(20_000, MINER_COINBASE_PK);
  assert.ok(block7);
  tip = assertPowBlock(block7!, tip, 7);
  blocks.push(block7!);
  st = chain.state();
  assertFaucet(st);
  assert.equal(bal(st, MINER_COINBASE_PK), COINBASE);

  const txMined = signTx(MINER_COINBASE_PK, SECKEY_MINER, 'carol', 25, 1, 0);
  assert.equal(chain.submit(txMined), true);
  const block8 = chain.produce(20_001, 'miner_a');
  assert.ok(block8);
  tip = assertPowBlock(block8!, tip, 8);
  blocks.push(block8!);
  st = chain.state();
  assert.equal(bal(st, MINER_COINBASE_PK), COINBASE - 25 - 1);
  assert.equal(bal(st, 'carol'), 25);
  assert.equal(bal(st, 'miner_a'), COINBASE * 2 + 1 + COINBASE);

  const txAb = signTx(ALICE_PK, SECKEY_ALICE, BOB_PK, 100, 5, 0);
  assert.equal(chain.submit(txAb), true);
  const badOverspend = signTx(ALICE_PK, SECKEY_ALICE, 'carol', 999_999, 0, 0);
  assert.equal(chain.submit(badOverspend), true);
  const badSig = { ...(txAb as Record<string, JsonValue>), signature: '0'.repeat(128) };
  assert.equal(chain.submit(badSig), false);

  const block9 = chain.produce(20_002, 'miner_b');
  assert.ok(block9);
  tip = assertPowBlock(block9!, tip, 9);
  blocks.push(block9!);
  const txs9 = (block9 as Record<string, JsonValue>)['transactions'] as JsonValue[];
  assert.equal(txs9.length, 1);
  assert.equal(bal(chain.state(), 'carol'), 25);

  st = chain.state();
  assert.equal(bal(st, ALICE_PK), FAUCET_ALICE - 100 - 5);
  assert.equal(bal(st, BOB_PK), FAUCET_BOB + 100);
  assert.equal(bal(st, 'miner_b'), COINBASE * 2 + 5 + COINBASE);

  const txBc = signTx(BOB_PK, SECKEY_BOB, 'carol', 40, 2, 0);
  assert.equal(chain.submit(txBc), true);
  const block10 = chain.produce(20_003, 'miner_c');
  assert.ok(block10);
  assertPowBlock(block10!, tip, 10);
  blocks.push(block10!);

  st = chain.state();
  assert.equal(bal(st, BOB_PK), FAUCET_BOB + 100 - 40 - 2);
  assert.equal(bal(st, 'carol'), 25 + 40);
  assert.equal(bal(st, 'miner_c'), COINBASE * 2 + 2 + COINBASE);
  assert.equal(supply(st), faucetSupply() + COINBASE * 10);

  const snapshot = chain.state();
  const replay = newChain();
  assert.equal(replay.importBlocks(blocks), true);
  assert.deepEqual(replay.state(), snapshot);
});