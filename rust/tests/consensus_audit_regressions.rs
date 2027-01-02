//! Regression tests for consensus safety, soundness, and parity audit fixes (1.23.1).

use std::collections::BTreeMap;

use chaincraft::canonical::{JsonValue, MAX_SAFE_INT};
use chaincraft::chain::{block_id as chain_block_id, TransferChain};
use chaincraft::consensus_avalanche::Avalanche;
use chaincraft::consensus_ouroboros::{eligible, Ouroboros};
use chaincraft::consensus_pos::proposer_for;
use chaincraft::consensus_tendermint::Tendermint;
use chaincraft::crypto;
use chaincraft::object::{merkle_digest, ApplicationObject};
use chaincraft::vrf;

#[test]
fn tendermint_precommit_requires_current_round_polka() {
    let mut tm = Tendermint::new(&["r0", "r1", "r2", "r3"]).unwrap();
    let val = "block-a";
    let digest = merkle_digest(&JsonValue::String(val.into())).unwrap();

    // Round 0: propose + quorum prevotes locks on digest at round 0.
    let p0 = tm.proposer_for(1, 0).to_owned();
    tm.add_message(
        &JsonValue::object([
            ("consensus".into(), JsonValue::String("tendermint".into())),
            ("phase".into(), JsonValue::String("propose".into())),
            ("height".into(), JsonValue::Number(1)),
            ("round".into(), JsonValue::Number(0)),
            ("digest".into(), JsonValue::String(digest.clone())),
            ("replica".into(), JsonValue::String(p0)),
            ("value".into(), JsonValue::String(val.into())),
        ]),
        None,
    );
    for r in ["r0", "r1", "r2"] {
        tm.add_message(
            &JsonValue::object([
                ("consensus".into(), JsonValue::String("tendermint".into())),
                ("phase".into(), JsonValue::String("prevote".into())),
                ("height".into(), JsonValue::Number(1)),
                ("round".into(), JsonValue::Number(0)),
                ("digest".into(), JsonValue::String(digest.clone())),
                ("replica".into(), JsonValue::String(r.into())),
            ]),
            None,
        );
    }
    assert_eq!(tm.state_snapshot().locked_round, 0);

    // Tick to round 1.
    tm.add_message(
        &JsonValue::object([
            ("consensus".into(), JsonValue::String("tendermint".into())),
            ("phase".into(), JsonValue::String("tick".into())),
            ("height".into(), JsonValue::Number(1)),
            ("round".into(), JsonValue::Number(0)),
        ]),
        None,
    );
    assert_eq!(tm.state_snapshot().round, 1);

    // Round 1: propose locked digest, send zero prevotes, try to precommit directly.
    let p1 = tm.proposer_for(1, 1).to_owned();
    tm.add_message(
        &JsonValue::object([
            ("consensus".into(), JsonValue::String("tendermint".into())),
            ("phase".into(), JsonValue::String("propose".into())),
            ("height".into(), JsonValue::Number(1)),
            ("round".into(), JsonValue::Number(1)),
            ("digest".into(), JsonValue::String(digest.clone())),
            ("replica".into(), JsonValue::String(p1)),
            ("value".into(), JsonValue::String(val.into())),
        ]),
        None,
    );
    for r in ["r0", "r1", "r2"] {
        tm.add_message(
            &JsonValue::object([
                ("consensus".into(), JsonValue::String("tendermint".into())),
                ("phase".into(), JsonValue::String("precommit".into())),
                ("height".into(), JsonValue::Number(1)),
                ("round".into(), JsonValue::Number(1)),
                ("digest".into(), JsonValue::String(digest.clone())),
                ("replica".into(), JsonValue::String(r.into())),
            ]),
            None,
        );
    }
    assert!(tm.state_snapshot().decided.is_empty());
    assert_eq!(tm.state_snapshot().precommits, 0);

    // Large height/round proposer_for does not overflow i64.
    let _ = tm.proposer_for(i64::MAX, i64::MAX);
}

#[test]
fn avalanche_snowball_requires_consecutive_rounds() {
    let mut av = Avalanche::with_params("snowball", 2, 2, 3).unwrap();
    for color in ["blue", "red", "blue", "red", "blue"] {
        av.add_message(
            &JsonValue::object([
                ("consensus".into(), JsonValue::String("avalanche".into())),
                ("op".into(), JsonValue::String("round".into())),
                (
                    "votes".into(),
                    JsonValue::Array(vec![
                        JsonValue::String(color.into()),
                        JsonValue::String(color.into()),
                    ]),
                ),
            ]),
            None,
        );
    }
    let st = av.state_value();
    let obj = st.as_object().unwrap();
    assert_eq!(obj.get("cnt").and_then(JsonValue::as_i64), Some(1));
    assert_eq!(obj.get("final"), Some(&JsonValue::Bool(false)));

    // Failed round resets cnt to 0.
    av.add_message(
        &JsonValue::object([
            ("consensus".into(), JsonValue::String("avalanche".into())),
            ("op".into(), JsonValue::String("round".into())),
            (
                "votes".into(),
                JsonValue::Array(vec![
                    JsonValue::String("blue".into()),
                    JsonValue::String("red".into()),
                ]),
            ),
        ]),
        None,
    );
    assert_eq!(
        av.state_value()
            .as_object()
            .unwrap()
            .get("cnt")
            .and_then(JsonValue::as_i64),
        Some(0)
    );

    // 3 consecutive blue rounds finalize.
    for i in 0..3 {
        av.add_message(
            &JsonValue::object([
                ("consensus".into(), JsonValue::String("avalanche".into())),
                ("op".into(), JsonValue::String("round".into())),
                (
                    "votes".into(),
                    JsonValue::Array(vec![
                        JsonValue::String("blue".into()),
                        JsonValue::String("blue".into()),
                    ]),
                ),
            ]),
            None,
        );
        let st = av.state_value();
        let finalized = st.as_object().unwrap().get("final");
        assert_eq!(finalized, Some(&JsonValue::Bool(i == 2)));
    }
}

#[test]
fn ouroboros_stake_sum_cap_and_eligible_guards() {
    let sk = [7u8; 32];
    let (_, _, pk) = vrf::evaluate(b"probe", &sk).unwrap();
    let pk_hex = hex::encode(pk);
    let nonce = "00".repeat(32);

    // Sum exceeding MAX_SAFE_INT must be rejected.
    let err = Ouroboros::new(
        &nonce,
        4,
        &[
            ("alice".into(), MAX_SAFE_INT, pk_hex.clone()),
            ("bob".into(), 1, pk_hex),
        ],
    );
    assert!(err.is_err());

    assert!(!eligible(&[0u8; 32], 0, 0));
    assert!(!eligible(&[0u8; 32], 0, 10));
    assert!(!eligible(&[0u8; 32], -1, 10));
    assert!(!eligible(&[0u8; 32], 5, -5));
    assert!(!eligible(&[0u8; 16], 10, 10));
    assert!(eligible(&[0xffu8; 32], 10, 10));
}

#[test]
fn pos_proposer_for_does_not_overflow_i64() {
    let mut vals = BTreeMap::new();
    vals.insert("alice".into(), i64::MAX / 2 + 10);
    vals.insert("bob".into(), i64::MAX / 2 + 10);
    let chosen = proposer_for(1, "seed-overflow", &vals);
    assert!(chosen == "alice" || chosen == "bob");
}

#[test]
fn transfer_chain_rejects_height_skip() {
    let sk = [11u8; 32];
    let res = crypto::sign(crypto::Algorithm::Schnorr, &[0u8; 32], &sk, None).unwrap();
    let alice = hex::encode(res.public_key);
    let mut genesis = BTreeMap::new();
    genesis.insert(alice.clone(), 100i64);
    let mut chain = TransferChain::new(genesis, 0, None, None).unwrap();
    let b1 = chain.produce(1, &alice).unwrap().unwrap();
    let b1_hdr = b1.as_object().unwrap().get("header").unwrap();
    let b1_id = chain_block_id(b1_hdr).unwrap();

    let mut fake_hdr = b1_hdr.as_object().unwrap().clone();
    fake_hdr.insert("height".into(), JsonValue::Number(999));
    fake_hdr.insert("parent".into(), JsonValue::String(b1_id.clone()));
    fake_hdr.insert("time".into(), JsonValue::Number(2));
    let fake_block = JsonValue::object([
        ("chain".into(), JsonValue::String("transfer".into())),
        ("header".into(), JsonValue::Object(fake_hdr)),
        ("transactions".into(), JsonValue::Array(vec![])),
        ("proof".into(), JsonValue::Null),
    ]);
    assert!(!chain.accept_block(&fake_block));
    let st = chain.state();
    let st_obj = st.as_object().unwrap();
    assert_eq!(st_obj.get("height").and_then(JsonValue::as_i64), Some(1));
    assert_eq!(
        st_obj.get("tip").and_then(JsonValue::as_str),
        Some(b1_id.as_str())
    );
}
