"""Unit tests for reward schedule math."""

from chaincraft.rewards import BPS, RewardSchedule, parse_reward_schedule


def test_geometric_heights_1_2_3():
    sched = parse_reward_schedule(
        {"kind": "geometric", "initial": 100, "decay_bps": 1000, "floor": 1},
        genesis_supply=1,
    )
    assert sched.raw(1) == 100
    assert sched.raw(2) == 90
    assert sched.raw(3) == 81


def test_halving_interval_2():
    sched = parse_reward_schedule(
        {"kind": "halving", "initial": 50, "interval": 2},
        genesis_supply=1,
    )
    assert sched.raw(1) == 50
    assert sched.raw(2) == 50
    assert sched.raw(3) == 25


def test_tail_floor():
    sched = parse_reward_schedule(
        {"kind": "tail", "initial": 50, "interval": 4, "tail": 1},
        genesis_supply=1,
    )
    assert sched.raw(20) >= 1


def test_cap_clips_mint():
    sched = parse_reward_schedule(
        {"kind": "fixed", "initial": 100, "cap": 150},
        genesis_supply=100,
    )
    assert sched.mint(1, 100) == 50
    assert sched.mint(1, 150) == 0


def test_named_presets():
    for name in ("fixed", "halving", "tail", "linear", "geometric"):
        sched = parse_reward_schedule(name, genesis_supply=1)
        assert isinstance(sched, RewardSchedule)
        assert sched.raw(1) >= 0