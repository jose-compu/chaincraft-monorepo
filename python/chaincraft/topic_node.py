"""Topic pub/sub mesh client — TopicGroup on top of the Level 0 node."""

from __future__ import annotations

import json
import sys
import threading
from typing import Any, Callable, Dict, Optional

from . import IMPL, box
from .canonical import canonical_bytes
from .envelope import ProtocolError
from .mesh import MAX_STDIN_LINE, Mesh, emit, parse_listen
from .topic import WIRE_TYPE, TopicGroup, relay_targets


def _topic_aad(peer: str, topic: str, seq: int) -> bytes:
    return canonical_bytes(
        {
            "app": "topic",
            "op": "publish",
            "peer": peer,
            "seq": seq,
            "topic": topic,
        }
    )


class TopicClient:
    def __init__(self, broadcast: Callable[[str, Any], str]) -> None:
        self._broadcast = broadcast
        self.group = TopicGroup()
        self.mode = "flood"
        self.peers: set[str] = set()

    def on_app(self, type_name: str, data: Any) -> None:
        if type_name == WIRE_TYPE and self.group.is_valid(data):
            self.group.receive(data)

    def handle_command(self, cmd: Dict[str, Any]) -> Optional[Dict[str, Any]]:
        name = cmd.get("cmd")
        if name == "mode":
            mode = cmd.get("mode")
            if mode not in ("flood", "scoped"):
                raise ValueError("mode must be flood or scoped")
            self.mode = mode
            return {"event": "topic.mode", "mode": self.mode}
        if name == "peer_add":
            peer = cmd["peer"]
            self.peers.add(peer)
            return {"event": "topic.peer", "peer": peer}
        if name == "relay":
            topic = cmd["topic"]
            peers = cmd.get("peers", sorted(self.peers))
            targets = relay_targets(self.mode, topic, self.group.subscriber_map(), peers)
            return {"event": "topic.relay", "targets": targets}
        if name == "subscribe":
            message = {
                "app": "topic",
                "op": "subscribe",
                "peer": cmd["peer"],
                "topic": cmd["topic"],
            }
            if "pk" in cmd:
                message["pk"] = cmd["pk"]
        elif name == "unsubscribe":
            message = {
                "app": "topic",
                "op": "unsubscribe",
                "peer": cmd["peer"],
                "topic": cmd["topic"],
            }
        elif name == "publish":
            peer = cmd["peer"]
            topic = cmd["topic"]
            seq = cmd["seq"]
            if all(k in cmd for k in ("to", "sk", "nonce")):
                sealed = box.seal(
                    cmd["text"].encode("utf-8"),
                    bytes.fromhex(cmd["nonce"]),
                    bytes.fromhex(cmd["to"]),
                    bytes.fromhex(cmd["sk"]),
                    aad=_topic_aad(peer, topic, seq),
                )
                message = {
                    "app": "topic",
                    "box": sealed.hex(),
                    "op": "publish",
                    "peer": peer,
                    "seq": seq,
                    "topic": topic,
                }
            else:
                message = {
                    "app": "topic",
                    "op": "publish",
                    "peer": peer,
                    "topic": topic,
                    "seq": seq,
                    "text": cmd["text"],
                }
        elif name == "open":
            peer = cmd["peer"]
            topic = cmd["topic"]
            seq = cmd["seq"]
            plain = box.open_box(
                bytes.fromhex(cmd["box"]),
                bytes.fromhex(cmd["pk"]),
                bytes.fromhex(cmd["sk"]),
                aad=_topic_aad(peer, topic, seq),
            )
            if plain is None:
                return {"event": "topic.open_failed"}
            return {"event": "topic.opened", "text": plain.decode("utf-8")}
        elif name == "state":
            return {"event": "topic.state", "state": self.group.state()}
        else:
            return None
        if not self.group.is_valid(message):
            raise ValueError("invalid topic message")
        self.group.receive(message)
        digest = self._broadcast(WIRE_TYPE, message)
        return {"event": "topic.sent", "id": digest}


def main() -> int:
    out_lock = threading.Lock()
    mesh = Mesh(IMPL, on_event=lambda e: emit(e, out_lock))
    client = TopicClient(mesh.broadcast)
    mesh.on_app = client.on_app
    host, port = parse_listen(sys.argv[1] if len(sys.argv) > 1 else None)
    mesh.start(host, port)
    emit({"event": "ready", "addr": mesh.listen_addr, "impl": IMPL}, out_lock)
    try:
        for line in sys.stdin:
            if len(line) > MAX_STDIN_LINE:
                emit({"event": "error", "message": "line too long"}, out_lock)
                continue
            line = line.strip()
            if not line:
                continue
            try:
                cmd: Dict[str, Any] = json.loads(line)
                topic_event = client.handle_command(cmd)
                if topic_event is not None:
                    emit(topic_event, out_lock)
                elif cmd.get("cmd") == "connect":
                    mesh.connect(cmd["addr"])
                    emit({"event": "connected", "addr": cmd["addr"]}, out_lock)
                elif cmd.get("cmd") == "send":
                    digest = mesh.broadcast(cmd["type"], cmd["data"])
                    emit({"event": "sent", "id": digest}, out_lock)
                elif cmd.get("cmd") == "ids":
                    emit({"event": "ids", "ids": mesh.ids()}, out_lock)
                elif cmd.get("cmd") == "quit":
                    break
                else:
                    emit(
                        {"event": "error", "message": f"unknown cmd {cmd.get('cmd')}"},
                        out_lock,
                    )
            except (
                ValueError,
                OSError,
                ProtocolError,
                TypeError,
                KeyError,
                json.JSONDecodeError,
            ) as exc:
                emit({"event": "error", "message": str(exc)}, out_lock)
    finally:
        mesh.close()
    return 0


if __name__ == "__main__":
    raise SystemExit(main())