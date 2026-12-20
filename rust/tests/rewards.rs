//! Unit tests for block reward schedules.

use chaincraft::canonical::{JsonValue, MAX_SAFE_INT};
use chaincraft::rewards::{checked_mul, era, legacy_schedule_report, parse_reward_schedule};

#[test]
fn named_schedules_raw_and_mint() {
    let genesis_supply = 100;
    for name in ["fixed", "halving", "tail", "linear", "geometric"] {
        let sched =
            parse_reward_schedule(&JsonValue::String(name.into()), genesis_supply).expect(name);
        assert!(sched.raw(1).is_ok());
        assert!(sched.mint(1, genesis_supply).is_ok());
    }
}

#[test]
fn halving_era_cap() {
    let sched = parse_reward_schedule(&JsonValue::String("halving".into()), 1).expect("sched");
    assert_eq!(era(1, 4), 0);
    assert_eq!(sched.raw(1).unwrap(), 50);
    assert_eq!(sched.raw(1 + 4 * 53).unwrap(), 0);
}

#[test]
fn geometric_matches_reference_steps() {
    let sched = parse_reward_schedule(&JsonValue::String("geometric".into()), 1).expect("sched");
    assert_eq!(sched.raw(5).unwrap(), 64);
}

#[test]
fn linear_decay_overflow_floors() {
    let obj = JsonValue::object([
        ("kind".into(), JsonValue::String("linear".into())),
        ("initial".into(), JsonValue::Number(20)),
        ("decay".into(), JsonValue::Number(MAX_SAFE_INT)),
        ("floor".into(), JsonValue::Number(1)),
    ]);
    let sched = parse_reward_schedule(&obj, 1).expect("sched");
    assert_eq!(sched.raw(2).unwrap(), 1);
}

#[test]
fn cap_limits_mint() {
    let obj = JsonValue::object([
        ("kind".into(), JsonValue::String("fixed".into())),
        ("initial".into(), JsonValue::Number(10)),
        ("cap".into(), JsonValue::Number(105)),
    ]);
    let sched = parse_reward_schedule(&obj, 100).expect("sched");
    assert_eq!(sched.mint(1, 100).unwrap(), 5);
    assert_eq!(sched.mint(1, 105).unwrap(), 0);
}

#[test]
fn legacy_schedule_report_shape() {
    let report = legacy_schedule_report(3);
    assert_eq!(report.get("kind").unwrap().as_str(), Some("legacy"));
    assert_eq!(report.get("reward").unwrap().as_i64(), Some(3));
}

#[test]
fn checked_mul_edges() {
    assert_eq!(checked_mul(0, 5), Some(0));
    assert_eq!(checked_mul(2, 3), Some(6));
    assert!(checked_mul(MAX_SAFE_INT, 2).is_none());
}

#[test]
fn rejects_unknown_name() {
    let err = parse_reward_schedule(&JsonValue::String("missing".into()), 1).unwrap_err();
    assert_eq!(err, "unknown reward schedule name");
}

#[test]
fn mutual_exclusive_constructor() {
    use chaincraft::chain::TransferChain;
    use std::collections::BTreeMap;
    let genesis = BTreeMap::from([("alice".into(), 1)]);
    match TransferChain::new(genesis, 1, Some(JsonValue::String("fixed".into())), None) {
        Err(err) => assert_eq!(err, "reward and reward_schedule are mutually exclusive"),
        Ok(_) => panic!("expected error"),
    }
}
