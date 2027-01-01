//! Sloth VDF — SPEC/features/crypto-vdf.md.

use num_bigint::BigUint;
use num_traits::{One, Zero};

const STEP_C: u64 = 0x9e37_79b9_7f4a_7c15;

fn modulus() -> BigUint {
    BigUint::parse_bytes(
        b"64106875808534963770974826322234655855469213855659218736479077548818158667371",
        10,
    )
    .unwrap()
}

pub fn evaluate(seed: &[u8], t: u32) -> Result<BigUint, String> {
    if t < 1 {
        return Err("t must be a positive integer".into());
    }
    let p = modulus();
    let step_c = BigUint::from(STEP_C);
    let exp_residue = (&p - BigUint::one()) >> 1;
    let exp_sqrt = (&p + BigUint::one()) >> 2;
    let mut x = BigUint::from_bytes_be(seed) % &p;
    for _ in 0..t {
        x = sloth_step(&x, &p, &step_c, &exp_residue, &exp_sqrt);
    }
    Ok(x)
}

pub fn verify(seed: &[u8], t: u32, proof: &BigUint) -> bool {
    if t < 1 {
        return false;
    }
    let p = modulus();
    if proof >= &p {
        return false;
    }
    let x = BigUint::from_bytes_be(seed) % &p;
    let p_minus_c = &p - BigUint::from(STEP_C);
    let mut y = proof.clone();
    for _ in 0..t {
        let odd = y.bit(0);
        let sq = (&y * &y) % &p;
        let u = if odd && !sq.is_zero() { &p - &sq } else { sq };
        y = (u + &p_minus_c) % &p;
    }
    y == x
}

pub fn proof_to_hex(proof: &BigUint) -> String {
    if proof.is_zero() {
        "0".into()
    } else {
        proof.to_str_radix(16)
    }
}

pub fn hex_to_proof(text: &str) -> Result<BigUint, String> {
    BigUint::parse_bytes(text.as_bytes(), 16).ok_or_else(|| "invalid hex".into())
}

fn sloth_step(
    x: &BigUint,
    p: &BigUint,
    step_c: &BigUint,
    exp_residue: &BigUint,
    exp_sqrt: &BigUint,
) -> BigUint {
    let one = BigUint::one();
    let u = (x + step_c) % p;
    if u.is_zero() {
        return BigUint::zero();
    }
    if u.modpow(exp_residue, p) == one {
        let r = u.modpow(exp_sqrt, p);
        if r.bit(0) {
            p - r
        } else {
            r
        }
    } else {
        let r = (p - &u).modpow(exp_sqrt, p);
        if r.bit(0) {
            r
        } else {
            p - r
        }
    }
}
