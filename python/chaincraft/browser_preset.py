"""Browser preset — SPEC/features/browser-preset.md."""

from __future__ import annotations

import json
from typing import Any, Callable, Dict, List, Optional

from .browser import BrowserMesh, MemoryLink, MAX_LINK_BYTES
from .canonical import CanonicalError
from .channel import parse_address
from .envelope import Envelope, ProtocolError
from .preset_auto import PresetAutoProducer
from .preset_core import build_target

__all__ = ["start_browser"]


def _validate_webrtc_peers(peers: Any) -> None:
    if not isinstance(peers, list):
        raise ValueError("peers must be a list")
    for addr in peers:
        if not isinstance(addr, str) or not addr:
            raise ValueError("invalid peer address")
        parsed = parse_address(addr)
        if not parsed["ok"] or parsed["scheme"] != "webrtc":
            raise ValueError("peers must be webrtc addresses")


def _apply_app(protocol: str, chain: Any, obj: Any, data: Any) -> None:
    if protocol == "transfer":
        if isinstance(data, dict) and data.get("chain") == "transfer":
            chain.accept_block(data)
        elif isinstance(data, dict) and "signature" in data:
            chain.submit(data)
    elif obj is not None and hasattr(obj, "is_valid") and obj.is_valid(data):
        obj.add_message(data)


def start_browser(config: Dict[str, Any]) -> Dict[str, Any]:
    if "listen" in config:
        raise ValueError("unknown config key: listen")
    if "udp" in config:
        raise ValueError("unknown config key: udp")
    webrtc = config.get("webrtc")
    if not isinstance(webrtc, str) or not webrtc:
        raise ValueError("webrtc required")
    local = parse_address(webrtc)
    if not local["ok"] or local["scheme"] != "webrtc":
        raise ValueError("invalid webrtc address")
    peers = config.get("peers", [])
    _validate_webrtc_peers(peers)

    protocol, chain, obj = build_target(config, mesh=False)
    mesh = BrowserMesh()
    mesh.join(local["canonical"])
    for addr in peers:
        parsed = parse_address(addr)
        if parsed["ok"]:
            mesh.join(parsed["canonical"])
    app_type = f"app.{protocol}"
    applied: set[str] = set()
    links: Dict[str, MemoryLink] = {}

    def state() -> Any:
        if chain is not None:
            return chain.state()
        if obj is not None:
            return obj.state()
        return {}

    def _broadcast(env_json: str) -> None:
        for link in links.values():
            link.send(env_json)

    def submit(message: Any) -> bool:
        try:
            env = Envelope.build(app_type, message, ts=0)
        except ProtocolError:
            return False
        if protocol == "transfer":
            if isinstance(message, dict) and message.get("chain") == "transfer":
                if not chain.accept_block(message):
                    return False
            elif not chain.submit(message):
                return False
        elif obj is None or not obj.is_valid(message):
            return False
        else:
            obj.add_message(message)
        _broadcast(env.to_json())
        return True

    def produce(time: int, producer: Optional[str] = None) -> Any:
        if chain is None:
            raise ValueError("not a transfer node")
        prod = producer or "alice"
        block = chain.produce(time, prod)
        if block is not None:
            env = Envelope.build("app.transfer", block, ts=0)
            _broadcast(env.to_json())
        return block

    def attach(addr: str, link: MemoryLink) -> bool:
        parsed = parse_address(addr)
        if not parsed["ok"]:
            return False
        if mesh.attach(parsed["canonical"], link):
            links[parsed["canonical"]] = link
            return True
        return False

    def deliver(from_addr: str, text: str) -> bool:
        parsed = parse_address(from_addr)
        if not parsed["ok"]:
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
        if env.id not in applied and env.type == app_type:
            _apply_app(protocol, chain, obj, env.data)
            applied.add(env.id)
        return mesh.deliver(from_addr, text)

    def take(addr: str) -> List[Dict[str, str]]:
        return mesh.take(addr)

    def ready(impl: str) -> Dict[str, str]:
        return {
            "event": "ready",
            "webrtc": local["canonical"],
            "protocol": protocol,
            "impl": impl,
        }

    out: Dict[str, Any] = {
        "webrtc_addr": local["canonical"],
        "protocol": protocol,
        "state": state,
        "submit": submit,
        "produce": produce if chain is not None else None,
        "attach": attach,
        "deliver": deliver,
        "take": take,
        "ready": ready,
    }
    auto = PresetAutoProducer(
        config,
        state,
        submit,
        produce=produce if chain is not None else None,
    )
    out["pause_auto_produce"] = auto.pause_auto_produce
    out["resume_auto_produce"] = auto.resume_auto_produce
    out["is_auto_produce_paused"] = auto.is_auto_produce_paused
    out["set_block_time_ms"] = auto.set_block_time_ms
    out["block_time_ms"] = auto.block_time_ms

    def close() -> None:
        auto.stop_auto_produce()
        links.clear()

    out["close"] = close
    return out


def start_browser_json(text: str) -> Dict[str, Any]:
    return start_browser(json.loads(text))