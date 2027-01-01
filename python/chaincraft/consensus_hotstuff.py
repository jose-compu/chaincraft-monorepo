"""HotStuff object — SPEC/features/consensus-hotstuff.md."""

from __future__ import annotations

import re
from typing import Any, Dict, List, Optional, Sequence

from .memento import StateMemento
from .object import SharedObject, merkle_digest

__all__ = ["DEFAULT_REPLICAS", "PHASES", "HotStuff"]

DEFAULT_REPLICAS = ("r0", "r1", "r2", "r3")
PHASES = ("prepare", "pre-commit", "commit", "decide", "tick")
_HEX64 = re.compile(r"^[0-9a-f]{64}$")


def _is_int(value: Any) -> bool:
    return isinstance(value, int) and value is not True and value is not False


class HotStuff(SharedObject):
    def __init__(self, replicas: Optional[Sequence[str]] = None) -> None:
        names = list(replicas) if replicas is not None else list(DEFAULT_REPLICAS)
        if not names or len(set(names)) != len(names) or any(not n for n in names):
            raise ValueError("replicas must be unique non-empty ids")
        self.replicas = sorted(names)
        self.n = len(self.replicas)
        self.f = (self.n - 1) // 3
        self.quorum = (2 * self.n) // 3 + 1
        self.view = 0
        self.locked_digest: str = ""
        self._proposal_digest: str = ""
        self._prepares: Dict[str, str] = {}
        self._precommits: Dict[str, str] = {}
        self._commits: Dict[str, str] = {}
        self._decides: Dict[str, str] = {}
        self.prepare_qc: List[str] = []
        self.precommit_qc: List[str] = []
        self.commit_qc: List[str] = []
        self.decided: List[Dict[str, Any]] = []

    def leader_for(self, view: int) -> str:
        return self.replicas[view % self.n]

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
            view = parsed[1]
            if view == self.view:
                self.view += 1
                self._proposal_digest = ""
                self._prepares = {}
                self._precommits = {}
                self._commits = {}
                self._decides = {}
                self.prepare_qc = []
                self.precommit_qc = []
                self.commit_qc = []
            return self.emit_state_memento()

        _, view, phase, digest, replica = parsed
        if view != self.view:
            return self.emit_state_memento()

        if phase == "prepare":
            if not self._proposal_digest:
                if replica != self.leader_for(view):
                    return self.emit_state_memento()
                if self.locked_digest and digest != self.locked_digest:
                    return self.emit_state_memento()
                self._proposal_digest = digest
                self._prepares.setdefault(replica, digest)
            else:
                if digest != self._proposal_digest:
                    return self.emit_state_memento()
                self._prepares.setdefault(replica, digest)
            if self._count(self._prepares) >= self.quorum:
                self.prepare_qc = sorted(self._prepares.keys())
        elif phase == "pre-commit":
            if not self.prepare_qc:
                return self.emit_state_memento()
            if digest != self._proposal_digest:
                return self.emit_state_memento()
            self._precommits.setdefault(replica, digest)
            if self._count(self._precommits) >= self.quorum:
                self.precommit_qc = sorted(self._precommits.keys())
                self.locked_digest = self._proposal_digest
        elif phase == "commit":
            if not self.precommit_qc:
                return self.emit_state_memento()
            if digest != self._proposal_digest:
                return self.emit_state_memento()
            self._commits.setdefault(replica, digest)
            if self._count(self._commits) >= self.quorum:
                self.commit_qc = sorted(self._commits.keys())
        elif phase == "decide":
            if not self.commit_qc:
                return self.emit_state_memento()
            if digest != self._proposal_digest:
                return self.emit_state_memento()
            self._decides.setdefault(replica, digest)
            if self._count(self._decides) >= self.quorum:
                self.decided.append({"digest": digest, "view": self.view})
                self.view += 1
                self._proposal_digest = ""
                self._prepares = {}
                self._precommits = {}
                self._commits = {}
                self._decides = {}
                self.prepare_qc = []
                self.precommit_qc = []
                self.commit_qc = []
                self.locked_digest = ""
        return self.emit_state_memento()

    def emit_state_memento(self) -> StateMemento:
        return StateMemento.normalize(
            merkle_digest(
                {
                    "decided": [item["digest"] for item in self.decided],
                    "v": 1,
                    "view": self.view,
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
            "commit": self._count(self._commits),
            "commit_qc": list(self.commit_qc),
            "decide": self._count(self._decides),
            "decided": list(self.decided),
            "locked_digest": self.locked_digest,
            "precommit": self._count(self._precommits),
            "precommit_qc": list(self.precommit_qc),
            "prepare": self._count(self._prepares),
            "prepare_qc": list(self.prepare_qc),
            "view": self.view,
        }

    def _count(self, votes: Dict[str, str]) -> int:
        if not self._proposal_digest:
            return 0
        return sum(1 for d in votes.values() if d == self._proposal_digest)

    def _parse(self, message: Any):
        if not isinstance(message, dict):
            return None
        if message.get("consensus") != "hotstuff":
            return None
        phase = message.get("phase")
        if phase not in PHASES:
            return None
        view = message.get("view")
        if not _is_int(view) or view < 0:
            return None
        if phase == "tick":
            return ("tick", view)

        digest = message.get("digest")
        replica = message.get("replica")
        if not isinstance(digest, str) or not _HEX64.match(digest):
            return None
        if not isinstance(replica, str) or replica not in self.replicas:
            return None
        if "value" in message:
            value = message.get("value")
            if phase != "prepare":
                return None
            if not isinstance(value, str):
                return None
            if digest != merkle_digest(value):
                return None
            if replica != self.leader_for(view):
                return None
        elif phase == "prepare" and replica == self.leader_for(view):
            return None
        return ("vote", view, phase, digest, replica)