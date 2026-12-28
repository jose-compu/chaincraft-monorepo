"""Reticulum signed announces, multi-hop path table, and transport relays — SPEC/features/channel-reticulum-transport.md."""

from __future__ import annotations

import hashlib
import re
from typing import Any, Dict, List, Optional

from . import crypto
from .canonical import canonical_bytes
from .envelope import ProtocolError
from .hybrid import LinkMesh

__all__ = [
    "ANNOUNCE_DOMAIN",
    "MAX_HOPS",
    "DEFAULT_ANNOUNCE_TTL",
    "announce_digest",
    "create_announce",
    "verify_announce",
    "forward_announce",
    "PathTable",
    "path_request",
    "TransportRelay",
    "ReticulumMeshBridge",
]

ANNOUNCE_DOMAIN = b"channel.reticulum.announce"
MAX_HOPS = 16
DEFAULT_ANNOUNCE_TTL = 3600

_HEX32 = re.compile(r"^[0-9a-f]{32}$")
_HEX64 = re.compile(r"^[0-9a-f]{64}$")
_HEX128 = re.compile(r"^[0-9a-f]{128}$")
_SEGMENTS = frozenset({"auto", "rnode"})
_ANNOUNCE_KEYS = frozenset(
    {"box_pub", "destination", "expires_at", "hops", "segment", "sign_pub", "signature", "timestamp"}
)


def _is_nonneg_int(val: Any) -> bool:
    return not isinstance(val, bool) and isinstance(val, int) and val >= 0


def announce_digest(
    destination: str,
    sign_pub: str,
    box_pub: str,
    timestamp: int,
    expires_at: int,
) -> bytes:
    body = {
        "box_pub": box_pub,
        "destination": destination,
        "expires_at": expires_at,
        "sign_pub": sign_pub,
        "timestamp": timestamp,
    }
    return hashlib.sha256(ANNOUNCE_DOMAIN + b":" + canonical_bytes(body)).digest()


def create_announce(
    destination: str,
    sign_sec: bytes,
    box_pub: str,
    segment: str,
    timestamp: int,
    ttl: int = DEFAULT_ANNOUNCE_TTL,
) -> Dict[str, Any]:
    if not isinstance(destination, str) or _HEX32.fullmatch(destination) is None:
        raise ProtocolError("destination must be 32 lowercase hex")
    if not isinstance(box_pub, str) or _HEX64.fullmatch(box_pub) is None:
        raise ProtocolError("box_pub must be 64 lowercase hex")
    if segment not in _SEGMENTS:
        raise ProtocolError("segment must be auto or rnode")
    if not _is_nonneg_int(timestamp):
        raise ProtocolError("timestamp must be a non-negative integer")
    if not _is_nonneg_int(ttl) or ttl < 1:
        raise ProtocolError("ttl must be positive")
    expires_at = timestamp + ttl
    sign_pub = crypto.public_key(crypto.ED25519, sign_sec).hex()
    msg32 = announce_digest(destination, sign_pub, box_pub, timestamp, expires_at)
    sig_bytes, _ = crypto.sign(crypto.ED25519, msg32, sign_sec)
    return {
        "box_pub": box_pub,
        "destination": destination,
        "expires_at": expires_at,
        "hops": 0,
        "segment": segment,
        "sign_pub": sign_pub,
        "signature": sig_bytes.hex(),
        "timestamp": timestamp,
    }


def verify_announce(announce: Dict[str, Any], now: int) -> bool:
    if not isinstance(announce, dict) or set(announce.keys()) != _ANNOUNCE_KEYS:
        return False
    if not _is_nonneg_int(now):
        return False
    dest = announce["destination"]
    sign_pub = announce["sign_pub"]
    box_pub = announce["box_pub"]
    segment = announce["segment"]
    hops = announce["hops"]
    timestamp = announce["timestamp"]
    expires_at = announce["expires_at"]
    signature = announce["signature"]

    if not isinstance(dest, str) or _HEX32.fullmatch(dest) is None:
        return False
    if not isinstance(sign_pub, str) or _HEX64.fullmatch(sign_pub) is None:
        return False
    if not isinstance(box_pub, str) or _HEX64.fullmatch(box_pub) is None:
        return False
    if segment not in _SEGMENTS:
        return False
    if not _is_nonneg_int(hops) or hops > MAX_HOPS:
        return False
    if not _is_nonneg_int(timestamp) or not _is_nonneg_int(expires_at):
        return False
    if expires_at <= timestamp or now > expires_at:
        return False
    if not isinstance(signature, str) or _HEX128.fullmatch(signature) is None:
        return False

    msg32 = announce_digest(dest, sign_pub, box_pub, timestamp, expires_at)
    return crypto.verify(
        crypto.ED25519,
        msg32,
        bytes.fromhex(signature),
        bytes.fromhex(sign_pub),
    )


def forward_announce(
    announce: Dict[str, Any],
    next_segment: str,
    now: int,
) -> Optional[Dict[str, Any]]:
    if next_segment not in _SEGMENTS:
        return None
    if not verify_announce(announce, now):
        return None
    next_hops = announce["hops"] + 1
    if next_hops > MAX_HOPS:
        return None
    out = dict(announce)
    out["hops"] = next_hops
    out["segment"] = next_segment
    return out


def path_request(destination: str, requester: str, request_id: str) -> Dict[str, str]:
    if not isinstance(destination, str) or _HEX32.fullmatch(destination) is None:
        raise ProtocolError("destination must be 32 lowercase hex")
    if not isinstance(requester, str) or _HEX32.fullmatch(requester) is None:
        raise ProtocolError("requester must be 32 lowercase hex")
    if not isinstance(request_id, str) or not request_id:
        raise ProtocolError("request_id must be non-empty string")
    return {
        "destination": destination,
        "kind": "path_request",
        "request_id": request_id,
        "requester": requester,
    }


class PathTable:
    def __init__(self) -> None:
        self._entries: Dict[str, Dict[str, Any]] = {}

    def ingest(self, announce: Dict[str, Any], via_hop: str, now: int) -> bool:
        if not verify_announce(announce, now):
            return False
        if not isinstance(via_hop, str) or _HEX32.fullmatch(via_hop) is None:
            return False
        dest = announce["destination"]
        hops = announce["hops"]
        if hops == 0 and via_hop != dest:
            return False

        existing = self._entries.get(dest)
        replace = False
        if existing is None or now > existing["expires_at"]:
            replace = True
        elif hops < existing["hops"]:
            replace = True
        elif hops == existing["hops"]:
            if announce["timestamp"] > existing["timestamp"]:
                replace = True
            elif announce["timestamp"] == existing["timestamp"] and via_hop < existing["next_hop"]:
                replace = True

        if not replace:
            return False

        self._entries[dest] = {
            "box_pub": announce["box_pub"],
            "destination": dest,
            "expires_at": announce["expires_at"],
            "hops": hops,
            "next_hop": via_hop,
            "segment": announce["segment"],
            "sign_pub": announce["sign_pub"],
            "timestamp": announce["timestamp"],
        }
        return True

    def lookup(self, destination: str, now: int) -> Optional[Dict[str, Any]]:
        if not isinstance(destination, str) or _HEX32.fullmatch(destination) is None:
            return None
        entry = self._entries.get(destination)
        if entry is None or now > entry["expires_at"]:
            return None
        return dict(entry)

    def prune(self, now: int) -> int:
        expired = [k for k, v in self._entries.items() if now > v["expires_at"]]
        for k in expired:
            del self._entries[k]
        return len(expired)

    def entries(self, now: int) -> List[Dict[str, Any]]:
        active = [dict(v) for v in self._entries.values() if now <= v["expires_at"]]
        active.sort(key=lambda e: e["destination"])
        return active

    def path_response(
        self,
        request: Dict[str, Any],
        now: int,
        relay_id: str,
        out_segment: str,
    ) -> Optional[Dict[str, Any]]:
        if not isinstance(request, dict) or request.get("kind") != "path_request":
            return None
        if not isinstance(relay_id, str) or _HEX32.fullmatch(relay_id) is None:
            return None
        if out_segment not in _SEGMENTS:
            return None
        dest = request.get("destination")
        req_id = request.get("request_id")
        if not isinstance(dest, str) or not isinstance(req_id, str) or not req_id:
            return None
        entry = self.lookup(dest, now)
        if entry is None or entry["hops"] + 1 > MAX_HOPS:
            return None
        return {
            "box_pub": entry["box_pub"],
            "destination": entry["destination"],
            "expires_at": entry["expires_at"],
            "hops": entry["hops"] + 1,
            "kind": "path_response",
            "relay": relay_id,
            "request_id": req_id,
            "segment": out_segment,
            "sign_pub": entry["sign_pub"],
            "timestamp": entry["timestamp"],
        }


class TransportRelay:
    def __init__(self, relay_id: str, table: Optional[PathTable] = None) -> None:
        if not isinstance(relay_id, str) or _HEX32.fullmatch(relay_id) is None:
            raise ProtocolError("relay_id must be 32 lowercase hex")
        self.relay_id = relay_id
        self.table = table if table is not None else PathTable()
        self._seen: set[str] = set()

    def forward(self, packet_id: str, destination: str, now: int) -> Dict[str, str]:
        if not isinstance(packet_id, str) or not packet_id:
            raise ProtocolError("packet_id must be non-empty")
        if packet_id in self._seen:
            return {"action": "drop", "next_hop": "", "reason": "duplicate", "segment": ""}
        entry = self.table.lookup(destination, now)
        if entry is None:
            return {"action": "drop", "next_hop": "", "reason": "no_path", "segment": ""}
        self._seen.add(packet_id)
        if entry["hops"] == 0:
            return {
                "action": "deliver",
                "next_hop": destination,
                "reason": "",
                "segment": entry["segment"],
            }
        return {
            "action": "forward",
            "next_hop": entry["next_hop"],
            "reason": "",
            "segment": entry["segment"],
        }


class ReticulumMeshBridge:
    def __init__(self, relay: TransportRelay) -> None:
        self.relay = relay
        self._gateways: Dict[str, str] = {}

    def register_gateway(self, destination: str, mesh_addr: str) -> None:
        if not isinstance(destination, str) or _HEX32.fullmatch(destination) is None:
            raise ProtocolError("destination must be 32 lowercase hex")
        if not isinstance(mesh_addr, str) or not mesh_addr:
            raise ProtocolError("mesh_addr must be non-empty")
        self._gateways[destination] = mesh_addr

    def route_gossip(
        self,
        mesh: LinkMesh,
        src_mesh_addr: str,
        destination: str,
        packet_id: str,
        type_name: str,
        data: Any,
        now: int,
    ) -> Dict[str, Any]:
        decision = self.relay.forward(packet_id, destination, now)
        if decision["action"] == "drop":
            return {
                "action": "drop",
                "envelope_id": "",
                "gateway": "",
                "next_hop": "",
                "routed": False,
            }
        next_hop = decision["next_hop"]
        gateway = self._gateways.get(next_hop, "")
        env_id = mesh.gossip(src_mesh_addr, type_name, data)
        if env_id is None:
            return {
                "action": "drop",
                "envelope_id": "",
                "gateway": gateway,
                "next_hop": next_hop,
                "routed": False,
            }
        return {
            "action": decision["action"],
            "envelope_id": env_id,
            "gateway": gateway,
            "next_hop": next_hop,
            "routed": True,
        }
