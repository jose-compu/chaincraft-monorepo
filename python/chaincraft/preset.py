"""Node preset — SPEC/features/node-preset.md."""

from __future__ import annotations

import json
import threading
from typing import Any, Dict, Mapping, Optional

from .chain import TransferChain
from .mesh import Mesh, parse_listen
from .preset_auto import PresetAutoProducer
from .preset_core import build_target, default_block_time_ms

__all__ = ["start", "default_block_time_ms"]


def start(
    config: Mapping[str, Any],
    on_event: Optional[Any] = None,
) -> Dict[str, Any]:
    if "listen" in config:
        listen = config.get("listen", "127.0.0.1:0")
    else:
        listen = "127.0.0.1:0"
    peers = config.get("peers", [])
    udp = config.get("udp", False)
    protocol, chain, obj = build_target(config, mesh=True)
    if chain is not None:
        mesh = _mesh_for(chain, protocol, listen, peers, udp, on_event=on_event)
        return _transfer_handle(mesh, chain, config)
    mesh = _mesh_for(obj, protocol, listen, peers, udp, on_event=on_event)
    return _object_handle(mesh, obj, protocol, config)


def _mesh_for(
    obj: Any,
    protocol: str,
    listen: str,
    peers: Any,
    udp: bool,
    on_event: Optional[Any] = None,
) -> Mesh:
    lock = threading.Lock()

    def on_app(app_type: str, data: Any) -> None:
        if app_type != f"app.{protocol}":
            return
        with lock:
            if protocol == "transfer":
                if isinstance(data, dict) and data.get("chain") == "transfer":
                    obj.accept_block(data)
                elif isinstance(data, dict) and "signature" in data:
                    obj.submit(data)
            elif hasattr(obj, "is_valid") and obj.is_valid(data):
                obj.add_message(data)

    mesh = Mesh(on_app=on_app, on_event=on_event or (lambda _e: None))
    host, port = parse_listen(listen if isinstance(listen, str) else None)
    mesh.start(host, port)
    if udp:
        mesh.bind_udp()
    if isinstance(peers, list):
        for addr in peers:
            if isinstance(addr, str) and addr:
                mesh.connect(addr)
    return mesh


def _attach_auto(config: Mapping[str, Any], handle: Dict[str, Any]) -> None:
    produce_fn = handle.get("produce")
    auto = PresetAutoProducer(
        config,
        handle["state"],
        handle["submit"],
        produce=produce_fn if callable(produce_fn) else None,
    )
    handle["pause_auto_produce"] = auto.pause_auto_produce
    handle["resume_auto_produce"] = auto.resume_auto_produce
    handle["is_auto_produce_paused"] = auto.is_auto_produce_paused
    handle["set_block_time_ms"] = auto.set_block_time_ms
    handle["block_time_ms"] = auto.block_time_ms
    orig_close = handle["close"]

    def close() -> None:
        auto.stop_auto_produce()
        orig_close()

    handle["close"] = close


def _object_handle(mesh: Mesh, obj: Any, protocol: str, config: Mapping[str, Any]) -> Dict[str, Any]:
    app = f"app.{protocol}"

    def state() -> Any:
        return obj.state()

    def submit(message: Any) -> bool:
        if hasattr(obj, "is_valid"):
            if not obj.is_valid(message):
                return False
            obj.add_message(message)
            mesh.broadcast(app, message)
            return True
        return False

    def connect(addr: str) -> None:
        mesh.connect(addr)

    def close() -> None:
        mesh.close()

    out = {
        "listen_addr": mesh.listen_addr,
        "state": state,
        "submit": submit,
        "connect": connect,
        "close": close,
    }
    _attach_auto(config, out)
    return out


def _transfer_handle(mesh: Mesh, chain: TransferChain, config: Mapping[str, Any]) -> Dict[str, Any]:
    base = _object_handle(mesh, chain, "transfer", config)

    def submit(message: Any) -> bool:
        if isinstance(message, dict) and message.get("chain") == "transfer":
            if chain.accept_block(message):
                mesh.broadcast("app.transfer", message)
                return True
            return False
        if chain.submit(message):
            mesh.broadcast("app.transfer", message)
            return True
        return False

    def produce(time: int, producer: Optional[str] = None) -> Any:
        prod = producer or "alice"
        block = chain.produce(time, prod)
        if block is not None:
            mesh.broadcast("app.transfer", block)
        return block

    base["submit"] = submit
    base["produce"] = produce
    return base


def start_json(text: str) -> Dict[str, Any]:
    config = json.loads(text)
    return start(config)