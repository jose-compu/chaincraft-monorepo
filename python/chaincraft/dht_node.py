"""DHT mesh client — DhtTable on top of the Level 0 node."""

from __future__ import annotations

import json
import sys
import threading
from typing import Any, Callable, Dict, Optional

from . import IMPL
from .dht import WIRE_TYPE, DhtTable
from .envelope import ProtocolError
from .mesh import MAX_STDIN_LINE, Mesh, emit, parse_listen


class DhtClient:
    def __init__(self, self_id: str, broadcast: Callable[[str, Any], str]) -> None:
        self._self_id = self_id
        self._broadcast = broadcast
        self.table = DhtTable(self_id)

    def on_app(self, type_name: str, data: Any) -> None:
        if type_name == WIRE_TYPE and self.table.is_valid(data):
            self.table.receive(data)

    def handle_command(self, cmd: Dict[str, Any]) -> Optional[Dict[str, Any]]:
        name = cmd.get("cmd")
        if name == "state":
            return {"event": "dht.state", "state": self.table.state()}
        if name == "ping":
            message = {
                "app": "dht",
                "from": self._self_id,
                "op": "ping",
                "to": cmd["to"],
            }
        elif name == "store":
            message = {
                "app": "dht",
                "from": self._self_id,
                "op": "store",
                "key": cmd["key"],
                "value": cmd["value"],
            }
        elif name == "find_node":
            message = {
                "app": "dht",
                "from": self._self_id,
                "op": "find_node",
                "target": cmd["target"],
            }
        elif name == "find_value":
            message = {
                "app": "dht",
                "from": self._self_id,
                "op": "find_value",
                "key": cmd["key"],
            }
        else:
            return None
        if not self.table.is_valid(message):
            raise ValueError("invalid dht message")
        self.table.receive(message)
        digest = self._broadcast(WIRE_TYPE, message)
        return {"event": "dht.sent", "id": digest}


def main() -> int:
    self_id = sys.argv[1] if len(sys.argv) > 1 else "0" * 64
    listen_arg = sys.argv[2] if len(sys.argv) > 2 else None
    out_lock = threading.Lock()
    mesh = Mesh(IMPL, on_event=lambda e: emit(e, out_lock))
    try:
        client = DhtClient(self_id, mesh.broadcast)
    except ProtocolError as exc:
        emit({"event": "error", "message": str(exc)}, out_lock)
        return 1
    mesh.on_app = client.on_app
    host, port = parse_listen(listen_arg)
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
                dht_event = client.handle_command(cmd)
                if dht_event is not None:
                    emit(dht_event, out_lock)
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