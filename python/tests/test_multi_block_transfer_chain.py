"""Multi-block transfer chain unit tests (non-web, PoW + fixed coinbase)."""

from __future__ import annotations

from typing import Any, Dict, List, Mapping

from chaincraft import crypto
from chaincraft.chain import (
    TransferChain,
    block_id,
    sign_transfer,
    transaction_id,
    verify_transfer,
)
from chaincraft.chain_driver import PowDriver, make_driver
from chaincraft.consensus_pow import block_id as pow_block_id, meets_work

SECKEY_ALICE = bytes.fromhex(
    "0000000000000000000000000000000000000000000000000000000000000003"
)
SECKEY_BOB = bytes.fromhex(
    "c9afa9d845ba75166b5c215767b1d6934e50c3db36e89b127b8a622b120f6721"
)
SECKEY_MINER = bytes.fromhex(
    "0000000000000000000000000000000000000000000000000000000000000004"
)
AUX = bytes(32)
ALICE_PK = crypto.public_key(crypto.SCHNORR, SECKEY_ALICE).hex()
BOB_PK = crypto.public_key(crypto.SCHNORR, SECKEY_BOB).hex()
MINER_COINBASE_PK = crypto.public_key(crypto.SCHNORR, SECKEY_MINER).hex()
FAUCET_ALICE = 1000
FAUCET_BOB = 200
COINBASE = 50
MINERS = ("miner_a", "miner_b", "miner_c")
DIFFICULTY = 1


def _faucet_genesis() -> Dict[str, int]:
    return {ALICE_PK: FAUCET_ALICE, BOB_PK: FAUCET_BOB}


def _faucet_supply() -> int:
    return sum(_faucet_genesis().values())


def _new_chain() -> TransferChain:
    driver = make_driver("pow", difficulty=DIFFICULTY)
    return TransferChain(
        _faucet_genesis(),
        reward=0,
        driver=driver,
        reward_schedule={"kind": "fixed", "initial": COINBASE},
    )


def _assert_faucet(st: Mapping[str, Any]) -> None:
    balances = st["balances"]
    assert balances[ALICE_PK] == FAUCET_ALICE
    assert balances[BOB_PK] == FAUCET_BOB


def _sign(sender_pk: str, sk: bytes, recipient: str, amount: int, fee: int, nonce: int):
    return sign_transfer(
        {
            "amount": amount,
            "fee": fee,
            "nonce": nonce,
            "recipient": recipient,
            "sender": sender_pk,
        },
        sk,
        AUX,
    )


def _assert_pow_block(
    block: Dict[str, Any],
    prev_tip: str,
    height: int,
    _driver: PowDriver,
) -> str:
    assert block.get("chain") == "transfer"
    header = block["header"]
    assert header["height"] == height
    assert header["parent"] == prev_tip
    bid = block_id(header)
    proof = block["proof"]
    assert isinstance(proof, dict) and proof.get("consensus") == "pow"
    assert proof.get("payload") == bid
    assert proof.get("miner") == header["producer"]
    assert proof.get("height") == height
    digest = proof.get("id")
    assert isinstance(digest, str) and meets_work(digest, DIFFICULTY)
    recomputed = pow_block_id(
        proof["height"],
        proof["miner"],
        proof["nonce"],
        proof["parent"],
        proof["payload"],
    )
    assert recomputed == digest
    assert proof["id"] == digest
    for tx in block.get("transactions") or []:
        assert verify_transfer(tx)
    return bid


def test_multi_block_transfer_chain_pow_rewards_transfers_replay() -> None:
    chain = _new_chain()
    st0 = chain.state()
    assert st0["height"] == 0
    assert st0["canonical"] == []
    assert st0["total_supply"] == _faucet_supply()
    _assert_faucet(st0)

    blocks: List[Dict[str, Any]] = []
    tip = ""
    for i in range(6):
        miner = MINERS[i % len(MINERS)]
        block = chain.produce(10_000 + i, miner)
        assert block is not None
        tip = _assert_pow_block(block, tip, i + 1, chain.driver)
        blocks.append(block)

    st = chain.state()
    assert st["height"] == 6
    assert len(st["canonical"]) == 6
    _assert_faucet(st)
    assert st["total_supply"] == _faucet_supply() + COINBASE * 6
    assert st["balances"]["miner_a"] == COINBASE * 2
    assert st["balances"]["miner_b"] == COINBASE * 2
    assert st["balances"]["miner_c"] == COINBASE * 2

    block7 = chain.produce(20_000, MINER_COINBASE_PK)
    assert block7 is not None
    tip = _assert_pow_block(block7, tip, 7, chain.driver)
    blocks.append(block7)
    assert block7["transactions"] == []
    st = chain.state()
    _assert_faucet(st)
    assert st["balances"][MINER_COINBASE_PK] == COINBASE

    tx_mined = _sign(MINER_COINBASE_PK, SECKEY_MINER, "carol", 25, 1, 0)
    assert chain.submit(tx_mined) is True
    block8 = chain.produce(20_001, "miner_a")
    assert block8 is not None
    tip = _assert_pow_block(block8, tip, 8, chain.driver)
    blocks.append(block8)
    assert len(block8["transactions"]) == 1
    st = chain.state()
    assert st["balances"][MINER_COINBASE_PK] == COINBASE - 25 - 1
    assert st["balances"]["carol"] == 25
    assert st["balances"]["miner_a"] == COINBASE * 2 + 1 + COINBASE

    tx_ab = _sign(ALICE_PK, SECKEY_ALICE, BOB_PK, 100, 5, 0)
    assert chain.submit(tx_ab) is True
    bad_overspend = _sign(ALICE_PK, SECKEY_ALICE, "carol", 999_999, 0, 0)
    assert chain.submit(bad_overspend) is True
    bad_sig = dict(tx_ab)
    bad_sig["signature"] = "0" * 128
    assert chain.submit(bad_sig) is False

    block9 = chain.produce(20_002, "miner_b")
    assert block9 is not None
    tip = _assert_pow_block(block9, tip, 9, chain.driver)
    blocks.append(block9)
    assert len(block9["transactions"]) == 1
    assert chain.state()["balances"].get("carol") == 25
    assert transaction_id({k: tx_ab[k] for k in tx_ab if k != "signature"}) == transaction_id(
        {k: block9["transactions"][0][k] for k in block9["transactions"][0] if k != "signature"}
    )

    st = chain.state()
    assert st["balances"][ALICE_PK] == FAUCET_ALICE - 100 - 5
    assert st["balances"][BOB_PK] == FAUCET_BOB + 100
    assert st["balances"]["miner_b"] == COINBASE * 2 + 5 + COINBASE

    tx_bc = _sign(BOB_PK, SECKEY_BOB, "carol", 40, 2, 0)
    assert chain.submit(tx_bc) is True
    block10 = chain.produce(20_003, "miner_c")
    assert block10 is not None
    _assert_pow_block(block10, tip, 10, chain.driver)
    blocks.append(block10)
    assert len(block10["transactions"]) == 1
    st = chain.state()
    assert st["balances"][BOB_PK] == FAUCET_BOB + 100 - 40 - 2
    assert st["balances"]["carol"] == 25 + 40
    assert st["balances"]["miner_c"] == COINBASE * 2 + 2 + COINBASE
    assert st["total_supply"] == _faucet_supply() + COINBASE * 10

    snapshot = chain.state()
    replay = _new_chain()
    assert replay.import_blocks(blocks) is True
    assert replay.state() == snapshot