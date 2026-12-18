"""Automatic preset blocktime."""

from __future__ import annotations

import time

from chaincraft import preset
from chaincraft.browser_preset import start_browser


def test_browser_pow_auto_blocktime():
    handle = start_browser(
        {
            "protocol": "pow",
            "difficulty": 1,
            "webrtc": "webrtc:auto-pow",
            "peers": [],
            "block_time_ms": 80,
        }
    )
    try:
        before = handle["state"]()["height"]
        time.sleep(0.35)
        assert handle["state"]()["height"] > before
    finally:
        handle["close"]()


def test_node_auto_pause():
    handle = preset.start(
        {
            "protocol": "poa",
            "authorities": ["alice"],
            "listen": "127.0.0.1:0",
            "peers": [],
            "block_time_ms": 60,
        }
    )
    try:
        handle["pause_auto_produce"]()
        h0 = handle["state"]()["height"]
        time.sleep(0.2)
        assert handle["state"]()["height"] == h0
        handle["resume_auto_produce"]()
        time.sleep(0.25)
        assert handle["state"]()["height"] > h0
    finally:
        handle["close"]()