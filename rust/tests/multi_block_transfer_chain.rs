//! Multi-block transfer chain unit tests (non-web, PoW + fixed coinbase).

use std::collections::BTreeMap;

use chaincraft::canonical::JsonValue;
use chaincraft::chain::{block_id, sign_transfer, transaction_id, verify_transfer, TransferChain};
use chaincraft::chain_driver::make_driver;
use chaincraft::consensus_pow::{block_id as pow_block_id, meets_work};
use chaincraft::crypto::{public_key_hex, Algorithm};

const SECKEY_ALICE: &str =
    "0000000000000000000000000000000000000000000000000000000000000003";
const SECKEY_BOB: &str =
    "c9afa9d845ba75166b5c215767b1d6934e50c3db36e89b127b8a622b120f6721";
const SECKEY_MINER: &str =
    "0000000000000000000000000000000000000000000000000000000000000004";
const AUX: [u8; 32] = [0u8; 32];
const FAUCET_ALICE: i64 = 1000;
const FAUCET_BOB: i64 = 200;
const COINBASE: i64 = 50;
const DIFFICULTY: i64 = 1;

fn alice_pk() -> String {
    public_key_hex(Algorithm::Schnorr, &hex::decode(SECKEY_ALICE).unwrap()).unwrap()
}

fn bob_pk() -> String {
    public_key_hex(Algorithm::Schnorr, &hex::decode(SECKEY_BOB).unwrap()).unwrap()
}

fn miner_coinbase_pk() -> String {
    public_key_hex(Algorithm::Schnorr, &hex::decode(SECKEY_MINER).unwrap()).unwrap()
}

fn faucet_genesis() -> BTreeMap<String, i64> {
    BTreeMap::from([(alice_pk(), FAUCET_ALICE), (bob_pk(), FAUCET_BOB)])
}

fn faucet_supply() -> i64 {
    FAUCET_ALICE + FAUCET_BOB
}

fn new_chain() -> TransferChain {
    let schedule = JsonValue::object([
        ("kind".into(), JsonValue::String("fixed".into())),
        ("initial".into(), JsonValue::Number(COINBASE)),
    ]);
    let opts = JsonValue::object([("difficulty".into(), JsonValue::Number(DIFFICULTY))]);
    let driver = make_driver("pow", &opts).expect("driver");
    TransferChain::new(faucet_genesis(), 0, Some(schedule), Some(driver)).expect("chain")
}

fn assert_faucet(state: &JsonValue) {
    assert_eq!(bal(state, &alice_pk()), FAUCET_ALICE);
    assert_eq!(bal(state, &bob_pk()), FAUCET_BOB);
}

fn sign_tx(
    sender_pk: &str,
    sk_hex: &str,
    recipient: &str,
    amount: i64,
    fee: i64,
    nonce: i64,
) -> JsonValue {
    let body = JsonValue::object([
        ("amount".into(), JsonValue::Number(amount)),
        ("fee".into(), JsonValue::Number(fee)),
        ("nonce".into(), JsonValue::Number(nonce)),
        ("recipient".into(), JsonValue::String(recipient.into())),
        ("sender".into(), JsonValue::String(sender_pk.into())),
    ]);
    sign_transfer(
        &body,
        &hex::decode(sk_hex).unwrap(),
        Some(&AUX),
    )
    .expect("sign")
}

fn bal(state: &JsonValue, account: &str) -> i64 {
    state
        .as_object()
        .unwrap()
        .get("balances")
        .unwrap()
        .as_object()
        .unwrap()
        .get(account)
        .and_then(JsonValue::as_i64)
        .unwrap_or(0)
}

fn supply(state: &JsonValue) -> i64 {
    state
        .as_object()
        .unwrap()
        .get("total_supply")
        .unwrap()
        .as_i64()
        .unwrap()
}

fn assert_pow_block(block: &JsonValue, prev_tip: &str, height: i64) -> String {
    let obj = block.as_object().unwrap();
    assert_eq!(obj.get("chain").unwrap().as_str(), Some("transfer"));
    let header = obj.get("header").unwrap();
    let hdr = header.as_object().unwrap();
    assert_eq!(hdr.get("height").unwrap().as_i64(), Some(height));
    assert_eq!(hdr.get("parent").unwrap().as_str(), Some(prev_tip));
    let bid = block_id(header).unwrap();
    let proof = obj.get("proof").unwrap().as_object().unwrap();
    assert_eq!(proof.get("consensus").unwrap().as_str(), Some("pow"));
    assert_eq!(proof.get("payload").unwrap().as_str(), Some(bid.as_str()));
    assert_eq!(
        proof.get("miner").unwrap().as_str(),
        hdr.get("producer").unwrap().as_str()
    );
    let digest = proof.get("id").unwrap().as_str().unwrap();
    assert!(meets_work(digest, DIFFICULTY as u32));
    let height = proof.get("height").unwrap().as_i64().unwrap();
    let miner = proof.get("miner").unwrap().as_str().unwrap();
    let nonce = proof.get("nonce").unwrap().as_i64().unwrap();
    let parent = proof.get("parent").unwrap().as_str().unwrap();
    let payload = proof.get("payload").unwrap().as_str().unwrap();
    let recomputed = pow_block_id(height, miner, nonce, parent, payload);
    assert_eq!(recomputed, digest);
    let txs = obj.get("transactions").unwrap().as_array().unwrap();
    for tx in txs {
        assert!(verify_transfer(tx));
    }
    bid
}

#[test]
fn multi_block_transfer_chain_pow_rewards_transfers_replay() {
    let miners = ["miner_a", "miner_b", "miner_c"];
    let alice = alice_pk();
    let bob = bob_pk();
    let miner_pk = miner_coinbase_pk();

    let mut chain = new_chain();
    let st0 = chain.state();
    assert_eq!(st0.as_object().unwrap().get("height").unwrap().as_i64(), Some(0));
    assert_faucet(&st0);
    assert_eq!(supply(&st0), faucet_supply());

    let mut blocks: Vec<JsonValue> = Vec::new();
    let mut tip = String::new();
    for i in 0..6 {
        let miner = miners[i % miners.len()];
        let block = chain
            .produce(10_000 + i as i64, miner)
            .expect("produce")
            .expect("block");
        tip = assert_pow_block(&block, &tip, i as i64 + 1);
        blocks.push(block);
    }
    let st = chain.state();
    assert_eq!(st.as_object().unwrap().get("height").unwrap().as_i64(), Some(6));
    assert_faucet(&st);
    assert_eq!(supply(&st), faucet_supply() + COINBASE * 6);
    assert_eq!(bal(&st, "miner_a"), COINBASE * 2);
    assert_eq!(bal(&st, "miner_b"), COINBASE * 2);
    assert_eq!(bal(&st, "miner_c"), COINBASE * 2);

    let block7 = chain
        .produce(20_000, &miner_pk)
        .expect("produce")
        .expect("block7");
    tip = assert_pow_block(&block7, &tip, 7);
    blocks.push(block7);
    let st = chain.state();
    assert_faucet(&st);
    assert_eq!(bal(&st, &miner_pk), COINBASE);

    let tx_mined = sign_tx(&miner_pk, SECKEY_MINER, "carol", 25, 1, 0);
    assert!(chain.submit(&tx_mined));
    let block8 = chain
        .produce(20_001, "miner_a")
        .expect("produce")
        .expect("block8");
    tip = assert_pow_block(&block8, &tip, 8);
    blocks.push(block8.clone());
    assert_eq!(
        block8
            .as_object()
            .unwrap()
            .get("transactions")
            .unwrap()
            .as_array()
            .unwrap()
            .len(),
        1
    );
    let st = chain.state();
    assert_eq!(bal(&st, &miner_pk), COINBASE - 25 - 1);
    assert_eq!(bal(&st, "carol"), 25);
    assert_eq!(bal(&st, "miner_a"), COINBASE * 2 + 1 + COINBASE);

    let tx_ab = sign_tx(&alice, SECKEY_ALICE, &bob, 100, 5, 0);
    assert!(chain.submit(&tx_ab));
    let bad_overspend = sign_tx(&alice, SECKEY_ALICE, "carol", 999_999, 0, 0);
    assert!(chain.submit(&bad_overspend));
    let mut bad_sig = tx_ab.as_object().unwrap().clone();
    bad_sig.insert("signature".into(), JsonValue::String("0".repeat(128)));
    assert!(!chain.submit(&JsonValue::Object(bad_sig)));

    let block9 = chain
        .produce(20_002, "miner_b")
        .expect("produce")
        .expect("block9");
    tip = assert_pow_block(&block9, &tip, 9);
    blocks.push(block9.clone());
    let txs9 = block9
        .as_object()
        .unwrap()
        .get("transactions")
        .unwrap()
        .as_array()
        .unwrap();
    assert_eq!(txs9.len(), 1);
    assert_eq!(bal(&chain.state(), "carol"), 25);
    let tx_ab_id = transaction_id(
        &JsonValue::Object({
            let mut m = tx_ab.as_object().unwrap().clone();
            m.remove("signature");
            m
        }),
    )
    .unwrap();
    let mut inc = txs9[0].as_object().unwrap().clone();
    inc.remove("signature");
    assert_eq!(transaction_id(&JsonValue::Object(inc)).unwrap(), tx_ab_id);

    let st = chain.state();
    assert_eq!(bal(&st, &alice), FAUCET_ALICE - 100 - 5);
    assert_eq!(bal(&st, &bob), FAUCET_BOB + 100);
    assert_eq!(bal(&st, "miner_b"), COINBASE * 2 + 5 + COINBASE);

    let tx_bc = sign_tx(&bob, SECKEY_BOB, "carol", 40, 2, 0);
    assert!(chain.submit(&tx_bc));
    let block10 = chain
        .produce(20_003, "miner_c")
        .expect("produce")
        .expect("block10");
    assert_pow_block(&block10, &tip, 10);
    blocks.push(block10);

    let st = chain.state();
    assert_eq!(bal(&st, &bob), FAUCET_BOB + 100 - 40 - 2);
    assert_eq!(bal(&st, "carol"), 25 + 40);
    assert_eq!(bal(&st, "miner_c"), COINBASE * 2 + 2 + COINBASE);
    assert_eq!(supply(&st), faucet_supply() + COINBASE * 10);

    let snapshot = chain.state();
    let mut replay = new_chain();
    assert!(replay.import_blocks(&blocks));
    assert_eq!(replay.state(), snapshot);
}