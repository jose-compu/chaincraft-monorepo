"""Chat mesh client — ChatGroup on top of the Level 0 node."""

from __future__ import annotations

import json
import sys
import threading
from typing import Any, Callable, Dict, Optional

from . import IMPL, box
from .canonical import canonical_bytes
from .chat import WIRE_TYPE, ChatGroup
from .envelope import ProtocolError
from .mesh import MAX_STDIN_LINE, Mesh, emit, parse_listen


def _chat_aad(author: str, group: str, seq: int) -> bytes:
    return canonical_bytes(
        {
            "app": "chat",
            "author": author,
            "group": group,
            "op": "post",
            "seq": seq,
        }
    )


class ChatClient:
    def __init__(self, broadcast: Callable[[str, Any], str]) -> None:
        self._broadcast = broadcast
        self.group = ChatGroup()

    def on_app(self, type_name: str, data: Any) -> None:
        if type_name == WIRE_TYPE and self.group.is_valid(data):
            self.group.receive(data)

    def handle_command(self, cmd: Dict[str, Any]) -> Optional[Dict[str, Any]]:
        name = cmd.get("cmd")
        if name == "join":
            message = {
                "app": "chat",
                "author": cmd["author"],
                "group": cmd["group"],
                "op": "join",
            }
            if "pk" in cmd:
                message["pk"] = cmd["pk"]
        elif name == "leave":
            message = {
                "app": "chat",
                "author": cmd["author"],
                "group": cmd["group"],
                "op": "leave",
            }
        elif name == "post":
            author = cmd["author"]
            group = cmd["group"]
            seq = cmd["seq"]
            if all(k in cmd for k in ("to", "sk", "nonce")):
                recipient = bytes.fromhex(cmd["to"])
                sender_secret = bytes.fromhex(cmd["sk"])
                nonce = bytes.fromhex(cmd["nonce"])
                plaintext = cmd["text"].encode("utf-8")
                sealed = box.seal(
                    plaintext,
                    nonce,
                    recipient,
                    sender_secret,
                    aad=_chat_aad(author, group, seq),
                )
                message = {
                    "app": "chat",
                    "author": author,
                    "box": sealed.hex(),
                    "group": group,
                    "op": "post",
                    "seq": seq,
                }
            else:
                message = {
                    "app": "chat",
                    "author": author,
                    "group": group,
                    "op": "post",
                    "seq": seq,
                    "text": cmd["text"],
                }
        elif name == "open":
            author = cmd["author"]
            group = cmd["group"]
            seq = cmd["seq"]
            boxed = bytes.fromhex(cmd["box"])
            recipient_secret = bytes.fromhex(cmd["sk"])
            sender_public = bytes.fromhex(cmd["pk"])
            plain = box.open_box(
                boxed,
                sender_public,
                recipient_secret,
                aad=_chat_aad(author, group, seq),
            )
            if plain is None:
                return {"event": "chat.open_failed"}
            return {"event": "chat.opened", "text": plain.decode("utf-8")}
        elif name == "state":
            return {"event": "chat.state", "state": self.group.state()}
        else:
            return None
        if not self.group.is_valid(message):
            raise ValueError("invalid chat message")
        self.group.receive(message)
        digest = self._broadcast(WIRE_TYPE, message)
        return {"event": "chat.sent", "id": digest}

    def local_message(self, cmd: Dict[str, Any]) -> Dict[str, Any]:
        event = self.handle_command(cmd)
        if event is None:
            raise ValueError(f"unknown cmd {cmd.get('cmd')}")
        return event


def main() -> int:
    out_lock = threading.Lock()
    mesh = Mesh(IMPL, on_event=lambda e: emit(e, out_lock))
    client = ChatClient(mesh.broadcast)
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
                chat_event = client.handle_command(cmd)
                if chat_event is not None:
                    emit(chat_event, out_lock)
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