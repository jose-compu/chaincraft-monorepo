"""Shared node and browser preset object construction (no mesh import)."""

from __future__ import annotations

from typing import Any, Dict, List, Mapping, Optional, Set, Tuple, Union

from .chain import TransferChain
from .chain_driver import make_driver
from .crdt import CrdtKv
from .ledger_balance import BalanceLedger
from .ledger_utxo import UtxoLedger
from .pubsub import PubSub

CONSENSUS = frozenset(
    {
        "pow",
        "poa",
        "pos",
        "pbft",
        "poet",
        "avalanche",
        "beacon",
        "pox",
        "ouroboros",
    }
)
PROTOCOLS = {"transfer", "balance", "utxo", "crdt", "pubsub"} | CONSENSUS

BLOCKTIME_POW_MS = 3000
BLOCKTIME_DEFAULT_MS = 2000

TRANSFER_CONSENSUS = frozenset(
    {
        "pow",
        "poa",
        "pos",
        "pbft",
        "poet",
        "avalanche",
        "beacon",
        "pox",
        "ouroboros",
        "tendermint",
        "hotstuff",
    }
)


def default_block_time_ms(protocol: str, consensus: Optional[str] = None) -> int:
    """Recommended automatic block interval for a preset protocol (does not start timers)."""
    if protocol == "transfer":
        if consensus is None:
            raise ValueError("consensus required for transfer")
        if consensus not in TRANSFER_CONSENSUS:
            raise ValueError("invalid consensus")
        return BLOCKTIME_POW_MS if consensus == "pow" else BLOCKTIME_DEFAULT_MS
    if protocol not in PROTOCOLS:
        raise ValueError("invalid protocol")
    return BLOCKTIME_POW_MS if protocol == "pow" else BLOCKTIME_DEFAULT_MS


CONSENSUS_EXTRA: Dict[str, Set[str]] = {
    "pow": {"difficulty"},
    "poa": {"authorities"},
    "pbft": {"replicas"},
    "poet": {"seed"},
    "pox": {"seed", "cycle_length", "stackers"},
}


def is_wire_int(value: Any) -> bool:
    return isinstance(value, int) and value is not True and value is not False


def reject_unknown(config: Mapping[str, Any], allowed: Set[str]) -> None:
    for key in config:
        if key not in allowed:
            raise ValueError(f"unknown config key: {key}")


def string_list(value: Any) -> List[str]:
    if not isinstance(value, list):
        raise ValueError("invalid list")
    out: List[str] = []
    for item in value:
        if not isinstance(item, str) or not item:
            raise ValueError("invalid list entry")
        out.append(item)
    return out


def parse_stackers(value: Any) -> List[Tuple[str, int]]:
    if not isinstance(value, list) or not value:
        raise ValueError("stackers must be non-empty")
    out: List[Tuple[str, int]] = []
    for item in value:
        if isinstance(item, (list, tuple)):
            raise ValueError("stackers entry must be an object")
        if not isinstance(item, dict):
            raise ValueError("stackers entry must be an object")
        locker = item.get("locker")
        amount = item.get("amount")
        if not isinstance(locker, str) or not locker:
            raise ValueError("each locker must be a non-empty string")
        if not is_wire_int(amount) or amount < 1:
            raise ValueError("each amount must be an integer >= 1")
        out.append((locker, amount))
    return out


def mesh_allowed(protocol: str) -> Set[str]:
    return {"protocol", "listen", "peers", "udp", "block_time_ms"} | CONSENSUS_EXTRA.get(
        protocol, set()
    )


def browser_allowed(protocol: str) -> Set[str]:
    return {"protocol", "webrtc", "peers", "block_time_ms"} | CONSENSUS_EXTRA.get(protocol, set())


def validate_consensus_config(protocol: str, config: Mapping[str, Any], *, mesh: bool) -> None:
    allowed = mesh_allowed(protocol) if mesh else browser_allowed(protocol)
    reject_unknown(config, allowed)
    if "block_time_ms" in config:
        bt = config["block_time_ms"]
        if not is_wire_int(bt) or bt < 1:
            raise ValueError("block_time_ms must be a positive integer")
    if protocol == "pow" and "difficulty" in config:
        difficulty = config["difficulty"]
        if not is_wire_int(difficulty) or not (1 <= difficulty <= 64):
            raise ValueError("difficulty must be in 1..64")
    if protocol == "poa" and "authorities" in config:
        authorities = config["authorities"]
        if not isinstance(authorities, list) or not authorities:
            raise ValueError("authorities must be non-empty")
        seen: set[str] = set()
        for authority in authorities:
            if not isinstance(authority, str) or not authority:
                raise ValueError("each authority must be a non-empty string")
            if authority in seen:
                raise ValueError("authorities must be distinct")
            seen.add(authority)
    if protocol == "pbft" and "replicas" in config:
        replicas = config["replicas"]
        if not isinstance(replicas, list):
            raise ValueError("replicas must be unique non-empty ids")
        names = string_list(replicas)
        if not names or len(set(names)) != len(names):
            raise ValueError("replicas must be unique non-empty ids")
    if protocol == "poet" and "seed" in config:
        seed = config["seed"]
        if not isinstance(seed, str) or not seed:
            raise ValueError("seed must be a non-empty string")
    if protocol == "pox":
        if "seed" in config:
            seed = config["seed"]
            if not isinstance(seed, str):
                raise ValueError("seed must be 64 lowercase hex characters")
            import re

            if not re.match(r"^[0-9a-f]{64}$", seed):
                raise ValueError("seed must be 64 lowercase hex characters")
        if "cycle_length" in config:
            cycle = config["cycle_length"]
            if not is_wire_int(cycle) or cycle < 1:
                raise ValueError("cycle_length must be an integer >= 1")
        if "stackers" in config:
            parse_stackers(config["stackers"])


def consensus_object(protocol: str, config: Mapping[str, Any]) -> Any:
    if protocol == "poa":
        from .consensus_poa import ProofOfAuthority

        authorities = config.get("authorities", ["alice"])
        return ProofOfAuthority(authorities)
    if protocol == "pow":
        from .consensus_pow import ProofOfWork

        return ProofOfWork(config.get("difficulty", 2))
    if protocol == "pos":
        from .consensus_pos import ProofOfStake

        return ProofOfStake()
    if protocol == "pbft":
        from .consensus_pbft import PBFT

        return PBFT(config.get("replicas"))
    if protocol == "poet":
        from .consensus_poet import ProofOfElapsedTime

        return ProofOfElapsedTime(config.get("seed", "chaincraft-poet-genesis"))
    if protocol == "avalanche":
        from .consensus_avalanche import Avalanche

        return Avalanche()
    if protocol == "beacon":
        from .consensus_beacon import RandomnessBeacon

        return RandomnessBeacon()
    if protocol == "pox":
        from .consensus_pox import ProofOfTransfer

        stackers_raw = config.get("stackers")
        if stackers_raw is None:
            stackers: List[Tuple[str, int]] = [("alice", 100)]
        else:
            stackers = parse_stackers(stackers_raw)
        return ProofOfTransfer(
            config.get("seed", "0" * 64),
            config.get("cycle_length", 3),
            stackers,
        )
    if protocol == "ouroboros":
        from .chain_driver import _ouro_table, _OURO_EPOCH, _OURO_NONCE
        from .consensus_ouroboros import Ouroboros

        return Ouroboros(_OURO_NONCE, _OURO_EPOCH, _ouro_table())
    raise ValueError("invalid protocol")


PresetTarget = Union[TransferChain, Any]


def build_target(config: Mapping[str, Any], *, mesh: bool) -> Tuple[str, Optional[TransferChain], Optional[Any]]:
    if not isinstance(config, dict):
        raise ValueError("config must be an object")
    protocol = config.get("protocol")
    if not isinstance(protocol, str) or protocol not in PROTOCOLS:
        raise ValueError("invalid protocol")
    if protocol == "transfer":
        transfer_keys = (
            {
                "protocol",
                "consensus",
                "genesis",
                "reward",
                "reward_schedule",
                "authorities",
                "listen",
                "peers",
                "udp",
                "block_time_ms",
            }
            if mesh
            else {
                "protocol",
                "consensus",
                "genesis",
                "reward",
                "reward_schedule",
                "authorities",
                "webrtc",
                "peers",
                "block_time_ms",
            }
        )
        reject_unknown(config, transfer_keys)
        if "reward" in config and "reward_schedule" in config:
            raise ValueError("reward and reward_schedule are mutually exclusive")
        consensus = config.get("consensus")
        if not isinstance(consensus, str):
            raise ValueError("consensus required for transfer")
        genesis = config.get("genesis")
        if not isinstance(genesis, dict):
            raise ValueError("genesis required")
        reward = config.get("reward", 0)
        reward_schedule = config.get("reward_schedule")
        opts: Dict[str, Any] = {}
        if consensus == "poa":
            authorities = config.get("authorities")
            if not isinstance(authorities, list) or not authorities:
                raise ValueError("authorities required for poa")
            opts["authorities"] = authorities
        driver = make_driver(consensus, **opts)
        chain = TransferChain(
            genesis,
            reward=reward,
            driver=driver,
            reward_schedule=reward_schedule,
        )
        return protocol, chain, None
    if protocol == "balance":
        keys = (
            {"protocol", "genesis", "listen", "peers", "udp", "block_time_ms"}
            if mesh
            else {"protocol", "genesis", "webrtc", "peers", "block_time_ms"}
        )
        reject_unknown(config, keys)
        genesis = config.get("genesis", {"alice": 100})
        return protocol, None, BalanceLedger(genesis)
    if protocol == "utxo":
        keys = (
            {"protocol", "genesis", "listen", "peers", "udp", "block_time_ms"}
            if mesh
            else {"protocol", "genesis", "webrtc", "peers", "block_time_ms"}
        )
        reject_unknown(config, keys)
        genesis = config.get("genesis", {"alice": 100})
        return protocol, None, UtxoLedger(genesis)
    if protocol == "crdt":
        keys = (
            {"protocol", "listen", "peers", "udp", "block_time_ms"}
            if mesh
            else {"protocol", "webrtc", "peers", "block_time_ms"}
        )
        reject_unknown(config, keys)
        return protocol, None, CrdtKv()
    if protocol == "pubsub":
        keys = (
            {"protocol", "listen", "peers", "udp", "block_time_ms"}
            if mesh
            else {"protocol", "webrtc", "peers", "block_time_ms"}
        )
        reject_unknown(config, keys)
        return protocol, None, PubSub()
    validate_consensus_config(protocol, config, mesh=mesh)
    return protocol, None, consensus_object(protocol, config)