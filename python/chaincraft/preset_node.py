"""JSON-lines CLI for a node.preset transfer mesh — live mixed-runtime interop."""

from __future__ import annotations

import json
import sys
import threading
from pathlib import Path

from . import IMPL
from .mesh import MAX_STDIN_LINE, emit
from .preset import start


def main() -> int:
    if len(sys.argv) < 2:
        emit({"event": "error", "message": "usage: preset_node CONFIG.json"})
        return 2
    path = Path(sys.argv[1])
    config = json.loads(path.read_text(encoding="utf-8"))
    out_lock = threading.Lock()
    handle = start(config, on_event=lambda e: emit(e, out_lock))
    emit(
        {
            "event": "ready",
            "addr": handle["listen_addr"],
            "impl": IMPL,
            "protocol": "transfer",
        },
        out_lock,
    )
    try:
        for line in sys.stdin:
            if len(line) > MAX_STDIN_LINE:
                emit({"event": "error", "message": "line too long"}, out_lock)
                continue
            line = line.strip()
            if not line:
                continue
            try:
                cmd = json.loads(line)
            except json.JSONDecodeError:
                emit({"event": "error", "message": "invalid json"}, out_lock)
                continue
            name = cmd.get("cmd")
            if name == "connect":
                handle["connect"](cmd["addr"])
                emit({"event": "connected", "addr": cmd["addr"]}, out_lock)
            elif name == "submit":
                tx = cmd.get("tx", cmd.get("message"))
                ok = bool(handle["submit"](tx))
                emit({"event": "submitted", "ok": ok}, out_lock)
            elif name == "produce":
                time_val = int(cmd["time"])
                producer = cmd.get("producer")
                block = handle["produce"](time_val, producer)
                emit({"event": "produced", "block": block}, out_lock)
            elif name == "state":
                st = handle["state"]()
                emit({"event": "state", "state": st}, out_lock)
            elif name == "quit":
                break
            else:
                emit({"event": "error", "message": f"unknown cmd {name}"}, out_lock)
    finally:
        handle["close"]()
    return 0


if __name__ == "__main__":
    raise SystemExit(main())