//! chaincraft — Level 0 wire protocol and Level 1 object semantics.
//!
//! Implements SPEC/wire-v1.md and SPEC/semantics-v1.md.

pub mod adapters;
pub mod ban;
pub mod bittorrent;
pub mod browser;
pub mod canonical;
pub mod chain;
pub mod chain_driver;
pub mod channel;
pub mod chat;
pub mod cli;
pub mod consensus_avalanche;
pub mod consensus_beacon;
pub mod consensus_hotstuff;
pub mod consensus_ouroboros;
pub mod consensus_pbft;
pub mod consensus_poa;
pub mod consensus_poet;
pub mod consensus_pos;
pub mod consensus_pow;
pub mod consensus_pox;
pub mod consensus_tendermint;
pub mod control;
pub mod crdt;
pub mod crypto;
pub mod crypto_box;
pub mod dedup;
pub mod dht;
pub mod discovery;
pub mod ecdsa;
pub mod envelope;
pub mod error;
pub mod features;
pub mod fees;
pub mod framing;
pub mod hybrid;
pub mod ledger_balance;
pub mod ledger_utxo;
pub mod lxmf;
pub mod memento;
pub mod mempool;
pub mod mesh;
pub mod meshtastic;
pub mod nat;
pub mod object;
pub mod peer;
pub mod pipeline;
pub mod preset;
pub mod preset_auto;
pub mod pubsub;
pub mod reticulum;
pub mod reticulum_link;
pub mod reticulum_live;
pub mod reticulum_resource;
pub mod reticulum_transport;
pub mod rewards;
pub mod storage;
pub mod stream;
pub mod topic;
pub mod vdf;
pub mod vrf;

pub use ban::{classify_inbound, BanSet, DEFAULT_BAN_TTL_MS, DEFAULT_STRIKE_LIMIT, MAX_TRACKED};
pub use canonical::{
    bytes_to_hex, canonical_bytes, canonical_json, hex_to_bytes, parse_json, payload_digest,
    JsonValue, MAX_DEPTH, MAX_SAFE_INT, MIN_SAFE_INT,
};
pub use chat::{
    ChatGroup, MAX_GROUPS as CHAT_MAX_GROUPS, MAX_MEMBERS as CHAT_MAX_MEMBERS,
    MAX_POSTS as CHAT_MAX_POSTS, MAX_TEXT as CHAT_MAX_TEXT, WIRE_TYPE as CHAT_WIRE_TYPE,
};
pub use dedup::{Deduplicator, SeenDigests, DEFAULT_CAPACITY};
pub use envelope::{Envelope, MAX_FUTURE_SKEW_MS, PROTOCOL_VERSION};
pub use error::{Error, Result};
pub use framing::{
    decode_datagram, encode_datagram, encode_frame, FrameReader, MAX_FRAME_BYTES, MAX_UDP_BYTES,
};
pub use memento::StateMemento;
pub use object::{frontier_digest, merkle_digest, wins_replacement, ApplicationObject, Protocol};
pub use pipeline::{ApplyResult, ObjectRegistry};
pub use topic::{
    relay_targets, TopicGroup, MAX_POSTS as TOPIC_MAX_POSTS,
    MAX_SUBSCRIBERS as TOPIC_MAX_SUBSCRIBERS, MAX_TEXT as TOPIC_MAX_TEXT,
    MAX_TOPICS as TOPIC_MAX_TOPICS, WIRE_TYPE as TOPIC_WIRE_TYPE,
};
