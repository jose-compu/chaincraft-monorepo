"""Browser mesh over a string link — SPEC/features/channel-browser.md."""

from __future__ import annotations

from typing import Any, Callable, Dict, List, Optional

from .canonical import CanonicalError
from .channel import parse_address
from .envelope import Envelope, ProtocolError

__all__ = ["BrowserMesh", "MemoryLink", "MAX_LINK_BYTES"]

MAX_LINK_BYTES = 65507


class MemoryLink:
    def __init__(self, send: Optional[Callable[[str], None]] = None) -> None:
        self._send = send
        self._peer: Optional[MemoryLink] = None
        self.pending: List[str] = []

    @staticmethod
    def pair(a: "MemoryLink", b: "MemoryLink") -> None:
        a._peer = b
        b._peer = a

    def send(self, text: str) -> None:
        if self._send is not None:
            self._send(text)
        elif self._peer is not None:
            self._peer.pending.append(text)


class BrowserMesh:
    def __init__(self) -> None:
        self._order: List[str] = []
        self._links: Dict[str, MemoryLink] = {}
        self._inbox: Dict[str, List[Dict[str, str]]] = {}
        self._seen: set[str] = set()

    def join(self, addr: str) -> bool:
        parsed = parse_address(addr)
        if not parsed["ok"] or parsed["scheme"] != "webrtc":
            return False
        canonical = parsed["canonical"]
        if canonical in self._inbox:
            return False
        self._order.append(canonical)
        self._inbox[canonical] = []
        return True

    def attach(self, addr: str, link: MemoryLink) -> bool:
        parsed = parse_address(addr)
        if not parsed["ok"]:
            return False
        canonical = parsed["canonical"]
        if canonical not in self._inbox or canonical in self._links:
            return False
        self._links[canonical] = link
        return True

    def send(self, local: str, type_name: str, data: Any) -> Optional[str]:
        source = self._canonical(local)
        if source is None or source not in self._inbox:
            return None
        link = self._links.get(source)
        if link is None:
            return None
        try:
            env = Envelope.build(type_name, data, ts=0)
        except ProtocolError:
            return None
        link.send(env.to_json())
        return env.id

    def deliver(self, from_addr: str, text: str) -> bool:
        sender = self._canonical(from_addr)
        if sender is None:
            return False
        if not isinstance(text, str):
            return False
        size = len(text.encode("utf-8"))
        if size < 1 or size > MAX_LINK_BYTES:
            return False
        try:
            env = Envelope.parse(text, now_ms=0)
        except (ProtocolError, CanonicalError):
            return False
        if env.id in self._seen:
            return True
        self._seen.add(env.id)
        item = {"id": env.id, "type": env.type, "from": sender}
        for member in self._order:
            if member == sender:
                continue
            self._inbox[member].append(dict(item))
        return True

    def drain_link(self, addr: str) -> List[str]:
        parsed = parse_address(addr)
        if not parsed["ok"]:
            return []
        link = self._links.get(parsed["canonical"])
        if link is None:
            return []
        out = list(link.pending)
        link.pending.clear()
        return out

    def take(self, addr: str) -> List[Dict[str, str]]:
        canonical = self._canonical(addr)
        if canonical is None:
            return []
        box = self._inbox.get(canonical)
        if box is None:
            return []
        out = list(box)
        box.clear()
        return out

    @staticmethod
    def _canonical(addr: str) -> Optional[str]:
        parsed = parse_address(addr)
        if not parsed["ok"]:
            return None
        return parsed["canonical"]