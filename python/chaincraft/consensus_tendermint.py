"""Tendermint object — SPEC/features/consensus-tendermint.md."""

from __future__ import annotations

import re
from typing import Any, Dict, List, Optional, Sequence, Tuple

from .memento import StateMemento
from .object import SharedObject, merkle_digest

__all__ = ["DEFAULT_REPLICAS", "PHASES", "Tendermint"]

DEFAULT_REPLICAS = ("r0", "r1", "r2", "r3")
PHASES = ("propose", "prevote", "precommit", "tick")
_HEX64 = re.compile(r"^[0-9a-f]{64}$")


def _is_int(value: Any) -> bool:
    return isinstance(value, int) and value is not True and value is not False


class Tendermint(SharedObject):
    def __init__(self, replicas: Optional[Sequence[str]] = None) -> None:
        names = list(replicas) if replicas is not None else list(DEFAULT_REPLICAS)
        if not names or len(set(names)) != len(names) or any(not n for n in names):
            raise ValueError("replicas must be unique non-empty ids")
        self.replicas = sorted(names)
        self.n = len(self.replicas)
        self.f = (self.n - 1) // 3
        self.quorum = (2 * self.n) // 3 + 1
        self.height = 1
        self.round = 0
        self.locked_round = -1
        self.locked_digest: str = ""
        self._proposal: Optional[Tuple[str, str]] = None
        self._prevotes: Dict[str, str] = {}
        self._precommits: Dict[str, str] = {}
        self.decided: List[Dict[str, Any]] = []

    def proposer_for(self, height: int, round: int) -> str:
        return self.replicas[(height - 1 + round) % self.n]

    def is_valid(self, message: Any) -> bool:
        return self._parse(message) is not None

    def add_message(
        self, message: Any, frontier_state: Optional[StateMemento] = None
    ) -> Optional[StateMemento]:
        parsed = self._parse(message)
        if parsed is None:
            return self.emit_state_memento()
        kind = parsed[0]
        if kind == "tick":
            _, height, round_ = parsed
            if height == self.height and round_ == self.round:
                self.round += 1
                self._proposal = None
                self._prevotes = {}
                self._precommits = {}
            return self.emit_state_memento()

        _, height, round_, phase, digest, replica, value = parsed
        if height != self.height or round_ != self.round:
            return self.emit_state_memento()

        if phase == "propose":
            if self._proposal is not None:
                return self.emit_state_memento()
            if self.locked_digest and digest != self.locked_digest:
                return self.emit_state_memento()
            self._proposal = (digest, value)
        elif phase == "prevote":
            if not self._proposal or digest != self._proposal[0]:
                return self.emit_state_memento()
            self._prevotes.setdefault(replica, digest)
            if self._count(self._prevotes) >= self.quorum:
                self.locked_digest = digest
                self.locked_round = self.round
        elif phase == "precommit":
            if (
                not self._proposal
                or self.locked_digest != self._proposal[0]
                or self.locked_round != self.round
            ):
                return self.emit_state_memento()
            if digest != self._proposal[0]:
                return self.emit_state_memento()
            self._precommits.setdefault(replica, digest)
            if self._count(self._precommits) >= self.quorum:
                self.decided.append(
                    {
                        "digest": digest,
                        "height": self.height,
                        "round": self.round,
                    }
                )
                self.height += 1
                self.round = 0
                self._proposal = None
                self._prevotes = {}
                self._precommits = {}
                self.locked_round = -1
                self.locked_digest = ""
        return self.emit_state_memento()

    def emit_state_memento(self) -> StateMemento:
        return StateMemento.normalize(
            merkle_digest(
                {
                    "decided": [item["digest"] for item in self.decided],
                    "height": self.height,
                    "v": 1,
                }
            ),
            [],
        )

    def get_state_digests(self) -> List[str]:
        head = self.emit_state_memento().canonical_digest
        return [head] if head else []

    def is_merkelized(self) -> bool:
        return True

    def state(self) -> Dict[str, Any]:
        return {
            "decided": list(self.decided),
            "height": self.height,
            "locked_digest": self.locked_digest,
            "locked_round": self.locked_round,
            "precommits": self._count(self._precommits),
            "prevotes": self._count(self._prevotes),
            "round": self.round,
        }

    def _stored_digest(self) -> str:
        return self._proposal[0] if self._proposal else ""

    def _count(self, votes: Dict[str, str]) -> int:
        digest = self._stored_digest()
        if not digest:
            return 0
        return sum(1 for d in votes.values() if d == digest)

    def _parse(self, message: Any):
        if not isinstance(message, dict):
            return None
        if message.get("consensus") != "tendermint":
            return None
        phase = message.get("phase")
        if phase not in PHASES:
            return None
        height = message.get("height")
        round_ = message.get("round")
        if not _is_int(height) or height < 1:
            return None
        if not _is_int(round_) or round_ < 0:
            return None
        if phase == "tick":
            return ("tick", height, round_)

        digest = message.get("digest")
        replica = message.get("replica")
        if not isinstance(digest, str) or not _HEX64.match(digest):
            return None
        if not isinstance(replica, str) or replica not in self.replicas:
            return None
        if phase == "propose":
            value = message.get("value")
            if not isinstance(value, str):
                return None
            if digest != merkle_digest(value):
                return None
            if replica != self.proposer_for(height, round_):
                return None
            return ("vote", height, round_, phase, digest, replica, value)
        if phase in ("prevote", "precommit"):
            return ("vote", height, round_, phase, digest, replica, None)
        return None