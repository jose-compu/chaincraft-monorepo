"""Automatic preset ticks — SPEC/features/node-preset.md § block_time_ms."""

from __future__ import annotations

import threading
from dataclasses import dataclass, field
from typing import Any, Callable, Dict, Mapping, MutableMapping, Optional

from .canonical import payload_digest
from .consensus_poa import proposer_for as poa_proposer_for
from .consensus_pos import proposer_for as pos_proposer_for, DEFAULT_VALIDATORS, DEFAULT_SEED
from .consensus_pow import block_id as pow_block_id, meets_work

_PBFT_ROUND_STEPS = [
    ("pre-prepare", "r0"),
    ("prepare", "r0"),
    ("prepare", "r1"),
    ("prepare", "r2"),
    ("commit", "r0"),
    ("commit", "r1"),
    ("commit", "r2"),
]

_BEACON_PULSES = [
    {
        "consensus": "beacon",
        "height": 0,
        "output": "3accb300379f9878f003b44970f06547837d3b31479eb9f3e668e6a6192aa52c",
        "pk": "02f9308a019258c31049344f85f89d5229b531c845836f99b08601f113bce036f9",
        "previous": "0000000000000000000000000000000000000000000000000000000000000000",
        "proof": "6435f4c6e9937a6be125861ae81d8da258659ee92e85a8483dda0eb2e304aa116ea2ab2c3b4a024408231aa14e18d97ddb4182a335ee2273e10e4ae065ccd61d",
    },
    {
        "consensus": "beacon",
        "height": 1,
        "output": "c7a65d01e4bc67de0e9b90f36f559da569037a00dfa8a053914aeb3a85005014",
        "pk": "032c8c31fc9f990c6b55e3865a184a4ce50e09481f2eaeb3e60ec1cea13a6ae645",
        "previous": "3accb300379f9878f003b44970f06547837d3b31479eb9f3e668e6a6192aa52c",
        "proof": "348b2925573bda3065c39199e97483ccd1675aed827eabed30ee27589a9e93b13c2ea3be935c53e1b03d46a1d76baddd7b0f57c3436ffee07c06832f5af03ee2",
    },
]

_POET_TICKETS = [
    {
        "author": "alice",
        "consensus": "poet",
        "payload": "one",
        "proof": "6ff6800f0397aee1c8406dfd6d12ddb502af5335ef18052e18ab3d71438f3a1a",
        "wait": 2,
    },
    {
        "author": "bob",
        "consensus": "poet",
        "payload": "two",
        "proof": "6a0977045afb8f07bb35a868de75122052e6e8cb77e0ca2ea4d7a9d4081a9588",
        "wait": 1,
    },
]

_OURO_BLOCKS = [
    {
        "consensus": "ouroboros",
        "leader": "alice",
        "output": "2887def627e432ef70dd01740cb622d4defeec4cba8565bd7fa486e74b4f30e5",
        "parent": "",
        "payload": "one",
        "pk": "02f9308a019258c31049344f85f89d5229b531c845836f99b08601f113bce036f9",
        "proof": "9a0785017bbe1d24c2b92985abba7ee1c2ac41f36aab918876dcc3a90732c74d5a3001e5b4c0313536cc07714b5bbc72a628a0a6e1118de31e06f3e790996784",
        "slot": 1,
    },
    {
        "consensus": "ouroboros",
        "leader": "alice",
        "output": "8fc770d30a2ea18ed205174d86fb36c4856b8d2ee3b2f2547684178f1fae7a52",
        "parent": "0451901b26bee78dad916f545b817b176a6633c8f48c99e81be7b42e5f0325ba",
        "payload": "two",
        "pk": "02f9308a019258c31049344f85f89d5229b531c845836f99b08601f113bce036f9",
        "proof": "6e98757c8d5792e975bd1688592432d649ea8e1d8a82de53750e3fe95856b16d371a753e174fc5d43df71f15309e99e65c21a5356395978388b47bd6564f7cf9",
        "slot": 2,
    },
]


def is_wire_int(value: Any) -> bool:
    return isinstance(value, int) and value is not True and value is not False


def parse_block_time_ms(config: Mapping[str, Any]) -> Optional[int]:
    raw = config.get("block_time_ms")
    if raw is None:
        return None
    if not is_wire_int(raw) or raw < 1:
        raise ValueError("block_time_ms must be a positive integer")
    return raw


@dataclass
class PresetAutoContext:
    poet_idx: int = 0
    beacon_idx: int = 0
    ouro_idx: int = 0
    crdt_n: int = 0
    pub_n: int = 0
    ava_init: bool = False
    ava_flip: bool = False
    pbft_seq: int = 0
    pbft_value: str = ""
    pbft_digest: str = ""
    pbft_queue: Optional[list] = None
    transfer_time: int = 0
    actor: str = "alice"


def _authorities(config: Mapping[str, Any]) -> list:
    auth = config.get("authorities")
    if isinstance(auth, list) and all(isinstance(a, str) for a in auth):
        return list(auth)
    return ["alice", "bob"]


def _pow_difficulty(config: Mapping[str, Any]) -> int:
    d = config.get("difficulty")
    return d if is_wire_int(d) else 2


def _ensure_pbft(ctx: PresetAutoContext, st: Dict[str, Any]) -> None:
    sequence = st.get("sequence", 1)
    if ctx.pbft_seq != sequence or not ctx.pbft_queue:
        ctx.pbft_seq = sequence
        ctx.pbft_value = f"preset-auto-pbft-seq-{sequence}"
        ctx.pbft_digest = payload_digest(ctx.pbft_value)
        ctx.pbft_queue = [{"phase": p, "replica": r} for p, r in _PBFT_ROUND_STEPS]


def _mine_pow(st: Dict[str, Any], miner: str, difficulty: int) -> Optional[Dict[str, Any]]:
    parent = st.get("tip") or ""
    height = int(st.get("height") or 0) + 1
    payload = f"auto {height}"
    for nonce in range(5_000_000):
        bid = pow_block_id(height, miner, nonce, parent, payload)
        if meets_work(bid, difficulty):
            return {
                "consensus": "pow",
                "height": height,
                "miner": miner,
                "nonce": nonce,
                "parent": parent,
                "payload": payload,
            }
    return None


def advance_preset_auto(
    config: Mapping[str, Any],
    ctx: PresetAutoContext,
    state: Callable[[], Any],
    submit: Callable[[Any], bool],
    produce: Optional[Callable[[int, Optional[str]], Any]] = None,
) -> bool:
    protocol = config.get("protocol")
    if not isinstance(protocol, str):
        return False
    st_raw = state()
    st = st_raw if isinstance(st_raw, dict) else {}

    if protocol == "transfer":
        if produce is None:
            return False
        ctx.transfer_time += 1
        block = produce(ctx.transfer_time, ctx.actor)
        return block is not None

    if protocol == "pow":
        msg = _mine_pow(st, ctx.actor, _pow_difficulty(config))
        return msg is not None and submit(msg)

    if protocol == "poa":
        height = int(st.get("height") or 0) + 1
        parent = st.get("tip") or ""
        authorities = _authorities(config)
        proposer = poa_proposer_for(height, authorities)
        payload = f"auto {height}"
        return submit(
            {
                "consensus": "poa",
                "height": height,
                "parent": parent,
                "payload": payload,
                "proposer": proposer,
            }
        )

    if protocol == "pos":
        slot = int(st.get("slot") or 0) + 1
        payload = f"auto slot {slot}"
        for proposer in ("alice", "bob", "carol"):
            if proposer != pos_proposer_for(slot, DEFAULT_SEED, DEFAULT_VALIDATORS):
                continue
            if submit({"consensus": "pos", "slot": slot, "proposer": proposer, "payload": payload}):
                return True
        return False

    if protocol == "pbft":
        _ensure_pbft(ctx, st)
        if not ctx.pbft_queue:
            return False
        step = ctx.pbft_queue.pop(0)
        view = st.get("view", 0)
        msg: Dict[str, Any] = {
            "consensus": "pbft",
            "phase": step["phase"],
            "view": view,
            "sequence": ctx.pbft_seq,
            "digest": ctx.pbft_digest,
            "replica": step["replica"],
        }
        if step["phase"] == "pre-prepare":
            msg["value"] = ctx.pbft_value
        return submit(msg)

    if protocol == "poet":
        t = _POET_TICKETS[ctx.poet_idx % len(_POET_TICKETS)]
        ctx.poet_idx += 1
        return submit(dict(t))

    if protocol == "avalanche":
        if not ctx.ava_init:
            ctx.ava_init = True
            return submit({"consensus": "avalanche", "op": "init", "color": "blue"})
        votes = ["blue", "red"] if ctx.ava_flip else ["blue", "blue"]
        ctx.ava_flip = not ctx.ava_flip
        return submit({"consensus": "avalanche", "op": "round", "votes": votes})

    if protocol == "beacon":
        pulse = _BEACON_PULSES[ctx.beacon_idx % len(_BEACON_PULSES)]
        ctx.beacon_idx += 1
        return submit(dict(pulse))

    if protocol == "pox":
        block_height = st.get("open_height", 1)
        return submit(
            {
                "consensus": "pox",
                "kind": "bid",
                "miner": "alice",
                "block_height": block_height,
                "btc_out": 7,
            }
        )

    if protocol == "ouroboros":
        block = _OURO_BLOCKS[ctx.ouro_idx % len(_OURO_BLOCKS)]
        ctx.ouro_idx += 1
        return submit(dict(block))

    if protocol == "crdt":
        ctx.crdt_n += 1
        return submit(
            {
                "app": "crdt",
                "op": "set",
                "key": "note",
                "writer": ctx.actor,
                "ts": ctx.crdt_n,
                "value": f"auto {ctx.crdt_n}",
            }
        )

    if protocol == "pubsub":
        ctx.pub_n += 1
        submit({"app": "pubsub", "op": "subscribe", "room": "playground", "author": ctx.actor})
        return submit(
            {
                "app": "pubsub",
                "op": "publish",
                "room": "playground",
                "author": ctx.actor,
                "text": f"auto {ctx.pub_n}",
                "seq": ctx.pub_n,
            }
        )

    if protocol == "balance":
        nonces = st.get("nonces") if isinstance(st.get("nonces"), dict) else {}
        nonce = nonces.get("alice", 0)
        return submit(
            {
                "ledger": "balance",
                "sender": "alice",
                "recipient": "bob",
                "amount": 1,
                "fee": 0,
                "nonce": nonce,
            }
        )

    if protocol == "utxo":
        utxos = st.get("utxos")
        coin = "genesis:alice"
        if isinstance(utxos, list) and utxos and isinstance(utxos[0], dict):
            coin = utxos[0].get("id", coin)
        return submit(
            {
                "ledger": "utxo",
                "fee": 0,
                "inputs": [coin],
                "outputs": [{"owner": "bob", "value": 1}, {"owner": "alice", "value": 49}],
            }
        )

    return False


class PresetAutoProducer:
    def __init__(
        self,
        config: Mapping[str, Any],
        state: Callable[[], Any],
        submit: Callable[[Any], bool],
        produce: Optional[Callable[[int, Optional[str]], Any]] = None,
        actor: str = "alice",
    ) -> None:
        self._config = dict(config)
        self._state = state
        self._submit = submit
        self._produce = produce
        self._ctx = PresetAutoContext(actor=actor)
        self._paused = False
        self._in_flight = False
        self._stop = threading.Event()
        self._thread: Optional[threading.Thread] = None
        self._block_time_ms: Optional[int] = parse_block_time_ms(config)
        if self._block_time_ms is not None:
            self._start_thread()

    def _tick(self) -> None:
        if self._paused or self._in_flight or self._block_time_ms is None:
            return
        self._in_flight = True
        try:
            advance_preset_auto(self._config, self._ctx, self._state, self._submit, self._produce)
        finally:
            self._in_flight = False

    def _loop(self) -> None:
        while not self._stop.is_set():
            if self._block_time_ms is not None:
                self._tick()
            self._stop.wait(self._block_time_ms / 1000.0 if self._block_time_ms else 0.05)

    def _start_thread(self) -> None:
        self._stop.clear()
        if self._thread is None or not self._thread.is_alive():
            self._thread = threading.Thread(target=self._loop, name="preset-auto", daemon=True)
            self._thread.start()

    def pause_auto_produce(self) -> None:
        self._paused = True

    def resume_auto_produce(self) -> None:
        self._paused = False

    def is_auto_produce_paused(self) -> bool:
        return self._paused

    def set_block_time_ms(self, ms: int) -> None:
        if not is_wire_int(ms) or ms < 1:
            raise ValueError("block_time_ms must be a positive integer")
        self._block_time_ms = ms
        self._start_thread()

    def block_time_ms(self) -> Optional[int]:
        return self._block_time_ms

    def stop_auto_produce(self) -> None:
        self._stop.set()
        if self._thread is not None:
            self._thread.join(timeout=2.0)
            self._thread = None
        self._block_time_ms = None