#!/usr/bin/env python3
"""Live mixed-runtime transfer chain — Rust, Python, and TypeScript on one mesh.

Mines PoW blocks (difficulty 1), includes signed transfers in blocks, syncs state
across all three nodes, and rejects an overspend without altering balances.
"""

from __future__ import annotations

import json
import os
import sys
import tempfile
import time
from pathlib import Path
from typing import Any, Dict, List, Optional, Tuple

RUNNER = Path(__file__).resolve().parent
REPO = RUNNER.parent.parent
sys.path.insert(0, str(RUNNER))
sys.path.insert(0, str(REPO / "python"))

from chaincraft import crypto
from chaincraft.chain import sign_transfer, verify_transfer

from run_interop import (
    BOLD,
    DIM,
    GREEN,
    RED,
    RESET,
    LANGUAGES,
    Node,
    REPO as INTEROP_REPO,
)

assert REPO == INTEROP_REPO

SECKEY_ALICE = bytes.fromhex(
    "0000000000000000000000000000000000000000000000000000000000000003"
)
SECKEY_BOB = bytes.fromhex(
    "c9afa9d845ba75166b5c215767b1d6934e50c3db36e89b127b8a622b120f6721"
)
SECKEY_CAROL = bytes.fromhex(
    "0000000000000000000000000000000000000000000000000000000000000005"
)
AUX = bytes(32)
ALICE_PK = crypto.public_key(crypto.SCHNORR, SECKEY_ALICE).hex()
BOB_PK = crypto.public_key(crypto.SCHNORR, SECKEY_BOB).hex()
CAROL_PK = crypto.public_key(crypto.SCHNORR, SECKEY_CAROL).hex()

FAUCET_ALICE = 1000
FAUCET_BOB = 200
COINBASE = 50
DIFFICULTY = 1
MINERS = ("miner_a", "miner_b", "miner_c")
TARGET_HEIGHT = 8
MESH_SETTLE_S = 1.5


def _rust_preset_bin() -> List[str]:
    env = os.environ.get("CHAINCRAFT_RUST_PRESET_NODE")
    if env:
        return [env]
    return [
        "cargo",
        "run",
        "--quiet",
        "--bin",
        "chaincraft-preset-node",
        "--",
    ]


def _base_config() -> Dict[str, Any]:
    return {
        "protocol": "transfer",
        "consensus": "pow",
        "genesis": {ALICE_PK: FAUCET_ALICE, BOB_PK: FAUCET_BOB},
        "reward_schedule": {"kind": "fixed", "initial": COINBASE},
        "listen": "127.0.0.1:0",
        "peers": [],
        "udp": False,
    }


def _command_table(config_paths: Dict[str, Path]) -> Dict[str, Dict[str, Any]]:
    return {
        "python": {
            "cmd": [
                sys.executable,
                "-m",
                "chaincraft.preset_node",
                str(config_paths["python"]),
            ],
            "cwd": REPO / "python",
            "env_extra": {},
        },
        "rust": {
            "cmd": _rust_preset_bin() + [str(config_paths["rust"])],
            "cwd": REPO / "rust",
            "env_extra": {},
        },
        "typescript": {
            "cmd": [
                "npm",
                "run",
                "--silent",
                "preset-node",
                "--",
                str(config_paths["typescript"]),
            ],
            "cwd": REPO / "typescript",
            "env_extra": {},
        },
    }


class PresetNode(Node):
    def state(self, timeout: float = 10.0) -> Dict[str, Any]:
        self.send({"cmd": "state"})
        event = self.wait_event("state", timeout=timeout)
        st = event.get("state")
        if not isinstance(st, dict):
            raise AssertionError(f"{self.language} state not an object")
        return st

    def submit_tx(self, tx: Dict[str, Any], timeout: float = 10.0) -> bool:
        self.send({"cmd": "submit", "tx": tx})
        event = self.wait_event("submitted", timeout=timeout)
        return bool(event.get("ok"))

    def produce_block(
        self, time_val: int, producer: str, timeout: float = 60.0
    ) -> Optional[Dict[str, Any]]:
        self.send({"cmd": "produce", "time": time_val, "producer": producer})
        event = self.wait_event("produced", timeout=timeout)
        block = event.get("block")
        if block is None:
            return None
        if not isinstance(block, dict):
            raise AssertionError(f"{self.language} produced non-object block")
        return block


def _sign(
    sender_pk: str, sk: bytes, recipient: str, amount: int, fee: int, nonce: int
) -> Dict[str, Any]:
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


def _nonce(st: Dict[str, Any], account: str) -> int:
    nonces = st.get("nonces") or {}
    return int(nonces.get(account, 0))


def _wait_states_match(
    nodes: Dict[str, PresetNode], timeout: float = 30.0
) -> Dict[str, Dict[str, Any]]:
    deadline = time.monotonic() + timeout
    last: Dict[str, Dict[str, Any]] = {}
    while time.monotonic() < deadline:
        last = {lang: nodes[lang].state(timeout=5.0) for lang in LANGUAGES}
        heights = {lang: last[lang].get("height") for lang in LANGUAGES}
        tips = {lang: last[lang].get("tip") for lang in LANGUAGES}
        if len(set(heights.values())) == 1 and len(set(tips.values())) == 1:
            ref = last["python"]
            if all(last[lang] == ref for lang in LANGUAGES):
                return last
        time.sleep(0.25)
    raise AssertionError(f"state did not converge: {last}")


def _connect_mesh(nodes: Dict[str, PresetNode]) -> None:
    pairs = (
        ("typescript", "python"),
        ("rust", "python"),
        ("rust", "typescript"),
    )
    for src, dst in pairs:
        print(f"  connect {src} -> {dst} ({nodes[dst].addr})", flush=True)
        nodes[src].send({"cmd": "connect", "addr": nodes[dst].addr})
        nodes[src].wait_event("connected", timeout=15.0)
    time.sleep(MESH_SETTLE_S)


def _current_height(nodes: Dict[str, PresetNode]) -> int:
    return int(nodes["python"].state().get("height", 0))


def _produce_round_robin(
    nodes: Dict[str, PresetNode],
    blocks: int,
    time_base: int,
    label: str,
) -> int:
    order = ("rust", "python", "typescript")
    t = time_base
    start_h = _current_height(nodes)
    for i in range(blocks):
        lang = order[i % len(order)]
        height = start_h + i + 1
        miner = MINERS[i % len(MINERS)]
        block = nodes[lang].produce_block(t, miner)
        if block is None:
            raise AssertionError(f"{lang} failed to produce block {height}")
        t += 1
        _wait_states_match(nodes, timeout=60.0)
        st = nodes[lang].state()
        if st.get("height") != height:
            raise AssertionError(f"height mismatch after {lang} produce: {st.get('height')} != {height}")
        print(f"  {label} height {height} via {lang}", flush=True)
    return t


def main() -> int:
    print(f"{BOLD}Mixed-runtime transfer chain{RESET}  (PoW d={DIFFICULTY}, 3 nodes)\n")
    configs: Dict[str, Path] = {}
    tmp = tempfile.TemporaryDirectory(prefix="chaincraft-mixed-transfer-")
    base = _base_config()
    for lang in LANGUAGES:
        path = Path(tmp.name) / f"{lang}.json"
        path.write_text(json.dumps(base, separators=(",", ":")), encoding="utf-8")
        configs[lang] = path

    nodes: Dict[str, PresetNode] = {}
    try:
        table = _command_table(configs)
        for language in LANGUAGES:
            print(f"  starting {language} preset ...", flush=True)
            node = PresetNode(language, table[language])
            ready = node.wait_event("ready", timeout=90.0)
            node.addr = ready["addr"]
            node.impl = ready.get("impl", "")
            print(f"    {language:<12} {node.impl:<28} {node.addr}")
            nodes[language] = node

        _connect_mesh(nodes)

        print("\n  mining bootstrap blocks", flush=True)
        t_cursor = _produce_round_robin(nodes, 3, time_base=10_000, label="bootstrap")

        print("\n  cross-runtime transfers (mempool)", flush=True)
        tx_rust = _sign(ALICE_PK, SECKEY_ALICE, BOB_PK, 100, 5, 0)
        assert verify_transfer(tx_rust)
        assert nodes["rust"].submit_tx(tx_rust), "rust alice->bob submit"
        tx_py = _sign(BOB_PK, SECKEY_BOB, CAROL_PK, 40, 2, 0)
        assert nodes["python"].submit_tx(tx_py), "python bob->carol submit"

        bad = _sign(ALICE_PK, SECKEY_ALICE, CAROL_PK, 9_999_999, 0, 0)
        assert not nodes["python"].submit_tx(bad), "overspend must be rejected"

        print("  mining blocks to include transfers", flush=True)
        include_mined = 0
        order = ("rust", "python", "typescript")
        start_h = _current_height(nodes)
        for i in range(3):
            lang = order[i % len(order)]
            block = nodes[lang].produce_block(t_cursor, MINERS[i % len(MINERS)])
            if block is None:
                raise AssertionError(f"{lang} failed during include phase")
            txs = block.get("transactions") or []
            if txs:
                include_mined += len(txs)
            t_cursor += 1
            _wait_states_match(nodes, timeout=60.0)
            print(f"  include height {start_h + i + 1} via {lang} txs={len(txs)}", flush=True)
        assert include_mined >= 2, "expected at least two transfers in mined blocks"

        tx_ts = _sign(CAROL_PK, SECKEY_CAROL, ALICE_PK, 10, 1, 0)
        assert nodes["typescript"].submit_tx(tx_ts), "typescript carol->alice submit"
        bad2 = _sign(ALICE_PK, SECKEY_ALICE, CAROL_PK, 9_999_999, 0, 1)
        assert not nodes["rust"].submit_tx(bad2), "overspend after nonce bump must fail"

        remaining = TARGET_HEIGHT - _current_height(nodes)
        print(f"  mining final {remaining} blocks to height {TARGET_HEIGHT}", flush=True)
        t_cursor = _produce_round_robin(
            nodes, remaining, time_base=t_cursor, label="final"
        )
        final = _wait_states_match(nodes)

        for lang in LANGUAGES:
            st = final[lang]
            assert _nonce(st, ALICE_PK) == 1, f"{lang}: alice nonce (mined transfer, overspend rejected)"
            assert _nonce(st, BOB_PK) == 1, f"{lang}: bob nonce"
            assert _nonce(st, CAROL_PK) == 1, f"{lang}: carol nonce"
            assert len(st.get("canonical") or []) == TARGET_HEIGHT, f"{lang}: canonical length"

        bal = final["python"]["balances"]
        assert bal[ALICE_PK] == FAUCET_ALICE - 100 - 5 + 10
        assert bal[BOB_PK] == FAUCET_BOB + 100 - 40 - 2
        assert bal.get(CAROL_PK, 0) == 40 - 10 - 1
        for lang in LANGUAGES:
            assert final[lang]["balances"] == bal
            assert final[lang]["height"] == TARGET_HEIGHT
            assert final[lang]["tip"] == final["python"]["tip"]

        print(f"\n{GREEN}{BOLD}Mixed-runtime transfer chain passed.{RESET}")
        print(
            f"  height={TARGET_HEIGHT} tip={final['python']['tip']} "
            f"alice={bal[ALICE_PK]} bob={bal[BOB_PK]} carol={bal.get(CAROL_PK, 0)}"
        )
        return 0
    except Exception as exc:
        print(f"\n{RED}{BOLD}Mixed transfer failed:{RESET} {exc}")
        for language, node in nodes.items():
            err = node.stderr_tail()
            if err:
                print(f"\n{DIM}--- {language} stderr ---{RESET}\n{err}", flush=True)
        return 1
    finally:
        tmp.cleanup()
        for node in nodes.values():
            node.close()


if __name__ == "__main__":
    raise SystemExit(main())