"""Default block time metadata for presets."""

from __future__ import annotations

import math

import pytest

from chaincraft.preset import default_block_time_ms
from chaincraft.preset_core import BLOCKTIME_DEFAULT_MS, BLOCKTIME_POW_MS


@pytest.mark.parametrize(
    "protocol,expected",
    [
        ("pow", BLOCKTIME_POW_MS),
        ("poa", BLOCKTIME_DEFAULT_MS),
        ("crdt", BLOCKTIME_DEFAULT_MS),
        ("balance", BLOCKTIME_DEFAULT_MS),
    ],
)
def test_default_block_time_ms_protocol(protocol: str, expected: int) -> None:
    assert default_block_time_ms(protocol) == expected


@pytest.mark.parametrize(
    "consensus,expected",
    [
        ("pow", BLOCKTIME_POW_MS),
        ("poa", BLOCKTIME_DEFAULT_MS),
        ("tendermint", BLOCKTIME_DEFAULT_MS),
    ],
)
def test_default_block_time_ms_transfer(consensus: str, expected: int) -> None:
    assert default_block_time_ms("transfer", consensus) == expected


def test_default_block_time_ms_rejects_transfer_without_consensus() -> None:
    with pytest.raises(ValueError, match="consensus"):
        default_block_time_ms("transfer")


def test_block_time_ms_getter_when_configured() -> None:
    from chaincraft import preset

    handle = preset.start(
        {
            "protocol": "pow",
            "listen": "127.0.0.1:0",
            "peers": [],
            "udp": False,
            "block_time_ms": 120,
        }
    )
    try:
        assert handle["block_time_ms"]() == 120
        handle["set_block_time_ms"](90)
        assert handle["block_time_ms"]() == 90
    finally:
        handle["close"]()


def test_block_time_ms_getter_absent_without_config() -> None:
    from chaincraft import preset

    handle = preset.start(
        {"protocol": "pow", "listen": "127.0.0.1:0", "peers": [], "udp": False}
    )
    try:
        assert handle["block_time_ms"]() is None
    finally:
        handle["close"]()


def test_rejects_non_finite_block_time_ms() -> None:
    from chaincraft import preset

    with pytest.raises(ValueError, match="block_time_ms"):
        preset.start(
            {
                "protocol": "pow",
                "listen": "127.0.0.1:0",
                "peers": [],
                "udp": False,
                "block_time_ms": math.inf,
            }
        )