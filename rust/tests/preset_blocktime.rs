//! Default block time metadata for presets.

use chaincraft::canonical::{parse_json, JsonValue};
use chaincraft::preset::{default_block_time_ms, start, BLOCKTIME_DEFAULT_MS, BLOCKTIME_POW_MS};

fn j(text: &str) -> JsonValue {
    parse_json(text).expect("json")
}

#[test]
fn default_block_time_pow() {
    assert_eq!(
        default_block_time_ms("pow", None).unwrap(),
        BLOCKTIME_POW_MS
    );
    assert_eq!(
        default_block_time_ms("transfer", Some("pow")).unwrap(),
        BLOCKTIME_POW_MS
    );
    assert_eq!(
        default_block_time_ms("transfer", Some("poa")).unwrap(),
        BLOCKTIME_DEFAULT_MS
    );
}

#[test]
fn default_block_time_transfer_requires_consensus() {
    assert!(default_block_time_ms("transfer", None).is_err());
}

#[test]
fn block_time_ms_getter_when_configured() {
    let handle = start(&j(
        r#"{"protocol":"pow","listen":"127.0.0.1:0","peers":[],"udp":false,"block_time_ms":120}"#,
    ))
    .unwrap();
    assert_eq!(handle.block_time_ms(), Some(120));
    handle.set_block_time_ms(90).unwrap();
    assert_eq!(handle.block_time_ms(), Some(90));
    handle.close();
}

#[test]
fn block_time_ms_getter_none_without_config() {
    let handle = start(&j(
        r#"{"protocol":"pow","listen":"127.0.0.1:0","peers":[],"udp":false}"#,
    ))
    .unwrap();
    assert_eq!(handle.block_time_ms(), None);
    handle.close();
}
