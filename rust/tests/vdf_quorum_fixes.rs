//! Regression tests for #170 (VDF delay soundness) and #171 (BFT quorum threshold).

use chaincraft::canonical::JsonValue;
use chaincraft::consensus_hotstuff::HotStuff;
use chaincraft::consensus_pbft::Pbft;
use chaincraft::consensus_tendermint::Tendermint;
use chaincraft::object::{merkle_digest, ApplicationObject};
use chaincraft::vdf;
use num_bigint::BigUint;
use num_traits::One;
use std::collections::BTreeMap;

const STEP_C: u64 = 0x9e37_79b9_7f4a_7c15;

fn modulus() -> BigUint {
    BigUint::parse_bytes(
        b"64106875808534963770974826322234655855469213855659218736479077548818158667371",
        10,
    )
    .unwrap()
}

fn collapsed_shortcut(seed: &[u8], t: u32) -> BigUint {
    let p = modulus();
    let q = (&p - BigUint::one()) >> 1;
    let sqrt_exp: BigUint = (&p + BigUint::one()) >> 2;
    let mut x = BigUint::from_bytes_be(seed) % &p;
    if x.modpow(&q, &p) != BigUint::one() {
        x = (&p - &x) % &p;
    }
    let collapsed = sqrt_exp.modpow(&BigUint::from(t), &q);
    x.modpow(&collapsed, &p)
}

#[test]
fn vdf_rejects_collapsed_exponent_shortcut() {
    for (seed, t) in [(b"demo".as_slice(), 16u32), (b"TestVDF".as_slice(), 8u32)] {
        let real_proof = vdf::evaluate(seed, t).unwrap();
        let shortcut = collapsed_shortcut(seed, t);
        assert_ne!(real_proof, shortcut);
        assert!(vdf::verify(seed, t, &real_proof));
        assert!(!vdf::verify(seed, t, &shortcut));
    }
}

#[test]
fn vdf_bijection_and_boundary_seeds() {
    let p = modulus();
    let empty_proof = vdf::evaluate(b"", 4).unwrap();
    assert_ne!(empty_proof, BigUint::from(0u32));
    assert!(vdf::verify(b"", 4, &empty_proof));
    assert!(!vdf::verify(b"", 4, &BigUint::from(0u32)));

    // Boundary seed x = P - STEP_C exercises u = (x + STEP_C) % P == 0.
    let p_minus_c = (&p - BigUint::from(STEP_C)).to_bytes_be();
    let p_proof = vdf::evaluate(&p_minus_c, 3).unwrap();
    assert!(vdf::verify(&p_minus_c, 3, &p_proof));
    let neg_proof = (&p - &p_proof) % &p;
    assert!(!vdf::verify(&p_minus_c, 3, &neg_proof));
    let plus_one = (&p_proof + BigUint::one()) % &p;
    assert!(!vdf::verify(&p_minus_c, 3, &plus_one));
}

#[test]
fn bft_quorum_strictly_above_two_thirds() {
    let names: Vec<String> = (0..12).map(|i| format!("r{i}")).collect();
    for n in 1..=12 {
        let refs: Vec<&str> = names[..n].iter().map(String::as_str).collect();
        let expected = (2 * n) / 3 + 1;
        assert_eq!(Tendermint::new(&refs).unwrap().quorum_size(), expected);
        assert_eq!(Pbft::new(&refs).unwrap().quorum_size(), expected);
        assert_eq!(HotStuff::new(&refs).unwrap().quorum_size(), expected);
        let f = (n - 1) / 3;
        assert!(2 * expected - n > f);
    }
}

fn tm_msg(phase: &str, replica: &str, digest: &str, value: Option<&str>) -> JsonValue {
    let mut map = BTreeMap::new();
    map.insert("consensus".into(), JsonValue::String("tendermint".into()));
    map.insert("height".into(), JsonValue::Number(1));
    map.insert("round".into(), JsonValue::Number(0));
    map.insert("phase".into(), JsonValue::String(phase.into()));
    map.insert("replica".into(), JsonValue::String(replica.into()));
    map.insert("digest".into(), JsonValue::String(digest.into()));
    if let Some(v) = value {
        map.insert("value".into(), JsonValue::String(v.into()));
    }
    JsonValue::Object(map)
}

#[test]
fn tendermint_n5_prevents_split_decision() {
    let replicas = ["r0", "r1", "r2", "r3", "r4"];
    let run = |voters: &[&str], value: &str| -> usize {
        let mut node = Tendermint::new(&replicas).unwrap();
        let digest = merkle_digest(&JsonValue::String(value.into())).unwrap();
        node.add_message(&tm_msg("propose", "r0", &digest, Some(value)), None);
        for phase in ["prevote", "precommit"] {
            for r in voters {
                node.add_message(&tm_msg(phase, r, &digest, None), None);
            }
        }
        node.state_snapshot().decided.len()
    };

    assert_eq!(run(&["r0", "r1", "r2"], "A"), 0);
    assert_eq!(run(&["r0", "r3", "r4"], "B"), 0);
    assert_eq!(run(&["r0", "r1", "r2", "r3"], "A"), 1);
}
