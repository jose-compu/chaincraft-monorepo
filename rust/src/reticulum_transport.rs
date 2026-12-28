//! Reticulum signed announces, multi-hop path table, and transport relays (SPEC/features/channel-reticulum-transport.md).

use std::collections::{BTreeMap, BTreeSet};

use sha2::{Digest, Sha256};

use crate::canonical::{bytes_to_hex, canonical_bytes, hex_to_bytes, JsonValue};
use crate::crypto::{self, Algorithm, ED25519};
use crate::error::{Error, Result};
use crate::hybrid::LinkMesh;

pub const ANNOUNCE_DOMAIN: &[u8] = b"channel.reticulum.announce";
pub const MAX_HOPS: u32 = 16;
pub const DEFAULT_ANNOUNCE_TTL: i64 = 3600;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SignedAnnounce {
    pub box_pub: String,
    pub destination: String,
    pub expires_at: i64,
    pub hops: u32,
    pub segment: String,
    pub sign_pub: String,
    pub signature: String,
    pub timestamp: i64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PathEntry {
    pub box_pub: String,
    pub destination: String,
    pub expires_at: i64,
    pub hops: u32,
    pub next_hop: String,
    pub segment: String,
    pub sign_pub: String,
    pub timestamp: i64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PathRequest {
    pub destination: String,
    pub kind: String,
    pub request_id: String,
    pub requester: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PathResponse {
    pub box_pub: String,
    pub destination: String,
    pub expires_at: i64,
    pub hops: u32,
    pub kind: String,
    pub relay: String,
    pub request_id: String,
    pub segment: String,
    pub sign_pub: String,
    pub timestamp: i64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ForwardDecision {
    pub action: String,
    pub next_hop: String,
    pub reason: String,
    pub segment: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BridgeRouteResult {
    pub action: String,
    pub envelope_id: String,
    pub gateway: String,
    pub next_hop: String,
    pub routed: bool,
}

fn is_lower_hex(s: &str, expected_len: usize) -> bool {
    s.len() == expected_len && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

fn is_segment(s: &str) -> bool {
    s == "auto" || s == "rnode"
}

pub fn announce_digest(
    destination: &str,
    sign_pub: &str,
    box_pub: &str,
    timestamp: i64,
    expires_at: i64,
) -> Result<[u8; 32]> {
    let mut map = BTreeMap::new();
    map.insert("box_pub".into(), JsonValue::String(box_pub.into()));
    map.insert("destination".into(), JsonValue::String(destination.into()));
    map.insert("expires_at".into(), JsonValue::Number(expires_at));
    map.insert("sign_pub".into(), JsonValue::String(sign_pub.into()));
    map.insert("timestamp".into(), JsonValue::Number(timestamp));
    let body = canonical_bytes(&JsonValue::Object(map))?;
    let mut hasher = Sha256::new();
    hasher.update(ANNOUNCE_DOMAIN);
    hasher.update(b":");
    hasher.update(&body);
    Ok(hasher.finalize().into())
}

pub fn create_announce(
    destination: &str,
    sign_sec: &[u8],
    box_pub: &str,
    segment: &str,
    timestamp: i64,
    ttl: i64,
) -> Result<SignedAnnounce> {
    if !is_lower_hex(destination, 32) {
        return Err(Error::protocol("destination must be 32 lowercase hex"));
    }
    if !is_lower_hex(box_pub, 64) {
        return Err(Error::protocol("box_pub must be 64 lowercase hex"));
    }
    if !is_segment(segment) {
        return Err(Error::protocol("segment must be auto or rnode"));
    }
    if timestamp < 0 || ttl < 1 {
        return Err(Error::protocol("invalid timestamp or ttl"));
    }
    let expires_at = timestamp + ttl;
    let sign_pub = crypto::public_key_hex(Algorithm::Ed25519, sign_sec).map_err(Error::protocol)?;
    let msg32 = announce_digest(destination, &sign_pub, box_pub, timestamp, expires_at)?;
    let sig = crypto::sign(Algorithm::Ed25519, &msg32, sign_sec, None).map_err(Error::protocol)?;
    Ok(SignedAnnounce {
        box_pub: box_pub.into(),
        destination: destination.into(),
        expires_at,
        hops: 0,
        segment: segment.into(),
        sign_pub,
        signature: bytes_to_hex(&sig.signature),
        timestamp,
    })
}

pub fn verify_announce(announce: &SignedAnnounce, now: i64) -> bool {
    if now < 0
        || !is_lower_hex(&announce.destination, 32)
        || !is_lower_hex(&announce.sign_pub, 64)
        || !is_lower_hex(&announce.box_pub, 64)
        || !is_lower_hex(&announce.signature, 128)
        || !is_segment(&announce.segment)
        || announce.hops > MAX_HOPS
        || announce.timestamp < 0
        || announce.expires_at <= announce.timestamp
        || now > announce.expires_at
    {
        return false;
    }
    let msg32 = match announce_digest(
        &announce.destination,
        &announce.sign_pub,
        &announce.box_pub,
        announce.timestamp,
        announce.expires_at,
    ) {
        Ok(m) => m,
        Err(_) => return false,
    };
    let (sig_bytes, pub_bytes) = match (
        hex_to_bytes(&announce.signature),
        hex_to_bytes(&announce.sign_pub),
    ) {
        (Ok(s), Ok(p)) => (s, p),
        _ => return false,
    };
    crypto::verify(ED25519, &msg32, &sig_bytes, &pub_bytes)
}

pub fn forward_announce(
    announce: &SignedAnnounce,
    next_segment: &str,
    now: i64,
) -> Option<SignedAnnounce> {
    if !is_segment(next_segment) || !verify_announce(announce, now) {
        return None;
    }
    let next_hops = announce.hops.checked_add(1)?;
    if next_hops > MAX_HOPS {
        return None;
    }
    let mut out = announce.clone();
    out.hops = next_hops;
    out.segment = next_segment.into();
    Some(out)
}

pub fn path_request(destination: &str, requester: &str, request_id: &str) -> Result<PathRequest> {
    if !is_lower_hex(destination, 32) {
        return Err(Error::protocol("destination must be 32 lowercase hex"));
    }
    if !is_lower_hex(requester, 32) {
        return Err(Error::protocol("requester must be 32 lowercase hex"));
    }
    if request_id.is_empty() {
        return Err(Error::protocol("request_id must be non-empty"));
    }
    Ok(PathRequest {
        destination: destination.into(),
        kind: "path_request".into(),
        request_id: request_id.into(),
        requester: requester.into(),
    })
}

#[derive(Default)]
pub struct PathTable {
    entries: BTreeMap<String, PathEntry>,
}

impl PathTable {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn ingest(&mut self, announce: &SignedAnnounce, via_hop: &str, now: i64) -> bool {
        if !verify_announce(announce, now) || !is_lower_hex(via_hop, 32) {
            return false;
        }
        if announce.hops == 0 && via_hop != announce.destination {
            return false;
        }
        let replace = match self.entries.get(&announce.destination) {
            None => true,
            Some(existing) if now > existing.expires_at => true,
            Some(existing) if announce.hops < existing.hops => true,
            Some(existing) if announce.hops == existing.hops => {
                announce.timestamp > existing.timestamp
                    || (announce.timestamp == existing.timestamp
                        && via_hop < existing.next_hop.as_str())
            }
            Some(_) => false,
        };
        if !replace {
            return false;
        }
        self.entries.insert(
            announce.destination.clone(),
            PathEntry {
                box_pub: announce.box_pub.clone(),
                destination: announce.destination.clone(),
                expires_at: announce.expires_at,
                hops: announce.hops,
                next_hop: via_hop.into(),
                segment: announce.segment.clone(),
                sign_pub: announce.sign_pub.clone(),
                timestamp: announce.timestamp,
            },
        );
        true
    }

    pub fn lookup(&self, destination: &str, now: i64) -> Option<PathEntry> {
        if !is_lower_hex(destination, 32) {
            return None;
        }
        let entry = self.entries.get(destination)?;
        if now > entry.expires_at {
            return None;
        }
        Some(entry.clone())
    }

    pub fn prune(&mut self, now: i64) -> usize {
        let before = self.entries.len();
        self.entries.retain(|_, v| now <= v.expires_at);
        before - self.entries.len()
    }

    pub fn entries(&self, now: i64) -> Vec<PathEntry> {
        self.entries
            .values()
            .filter(|e| now <= e.expires_at)
            .cloned()
            .collect()
    }

    pub fn path_response(
        &self,
        request: &PathRequest,
        now: i64,
        relay_id: &str,
        out_segment: &str,
    ) -> Option<PathResponse> {
        if request.kind != "path_request"
            || !is_lower_hex(relay_id, 32)
            || !is_segment(out_segment)
            || request.request_id.is_empty()
        {
            return None;
        }
        let entry = self.lookup(&request.destination, now)?;
        let next_hops = entry.hops.checked_add(1)?;
        if next_hops > MAX_HOPS {
            return None;
        }
        Some(PathResponse {
            box_pub: entry.box_pub,
            destination: entry.destination,
            expires_at: entry.expires_at,
            hops: next_hops,
            kind: "path_response".into(),
            relay: relay_id.into(),
            request_id: request.request_id.clone(),
            segment: out_segment.into(),
            sign_pub: entry.sign_pub,
            timestamp: entry.timestamp,
        })
    }
}

pub struct TransportRelay {
    pub relay_id: String,
    pub table: PathTable,
    seen: BTreeSet<String>,
}

impl TransportRelay {
    pub fn new(relay_id: &str, table: PathTable) -> Result<Self> {
        if !is_lower_hex(relay_id, 32) {
            return Err(Error::protocol("relay_id must be 32 lowercase hex"));
        }
        Ok(Self {
            relay_id: relay_id.into(),
            table,
            seen: BTreeSet::new(),
        })
    }

    pub fn forward(
        &mut self,
        packet_id: &str,
        destination: &str,
        now: i64,
    ) -> Result<ForwardDecision> {
        if packet_id.is_empty() {
            return Err(Error::protocol("packet_id must be non-empty"));
        }
        if self.seen.contains(packet_id) {
            return Ok(ForwardDecision {
                action: "drop".into(),
                next_hop: String::new(),
                reason: "duplicate".into(),
                segment: String::new(),
            });
        }
        let entry = match self.table.lookup(destination, now) {
            Some(e) => e,
            None => {
                return Ok(ForwardDecision {
                    action: "drop".into(),
                    next_hop: String::new(),
                    reason: "no_path".into(),
                    segment: String::new(),
                });
            }
        };
        self.seen.insert(packet_id.into());
        if entry.hops == 0 {
            Ok(ForwardDecision {
                action: "deliver".into(),
                next_hop: destination.into(),
                reason: String::new(),
                segment: entry.segment,
            })
        } else {
            Ok(ForwardDecision {
                action: "forward".into(),
                next_hop: entry.next_hop,
                reason: String::new(),
                segment: entry.segment,
            })
        }
    }
}

pub struct ReticulumMeshBridge {
    pub relay: TransportRelay,
    gateways: BTreeMap<String, String>,
}

impl ReticulumMeshBridge {
    pub fn new(relay: TransportRelay) -> Self {
        Self {
            relay,
            gateways: BTreeMap::new(),
        }
    }

    pub fn register_gateway(&mut self, destination: &str, mesh_addr: &str) -> Result<()> {
        if !is_lower_hex(destination, 32) {
            return Err(Error::protocol("destination must be 32 lowercase hex"));
        }
        if mesh_addr.is_empty() {
            return Err(Error::protocol("mesh_addr must be non-empty"));
        }
        self.gateways.insert(destination.into(), mesh_addr.into());
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    pub fn route_gossip(
        &mut self,
        mesh: &mut LinkMesh,
        src_mesh_addr: &str,
        destination: &str,
        packet_id: &str,
        type_name: &str,
        data: JsonValue,
        now: i64,
    ) -> Result<BridgeRouteResult> {
        let decision = self.relay.forward(packet_id, destination, now)?;
        if decision.action == "drop" {
            return Ok(BridgeRouteResult {
                action: "drop".into(),
                envelope_id: String::new(),
                gateway: String::new(),
                next_hop: String::new(),
                routed: false,
            });
        }
        let gateway = self
            .gateways
            .get(&decision.next_hop)
            .cloned()
            .unwrap_or_default();
        match mesh.gossip(src_mesh_addr, type_name, data) {
            Some(env_id) => Ok(BridgeRouteResult {
                action: decision.action,
                envelope_id: env_id,
                gateway,
                next_hop: decision.next_hop,
                routed: true,
            }),
            None => Ok(BridgeRouteResult {
                action: "drop".into(),
                envelope_id: String::new(),
                gateway,
                next_hop: decision.next_hop,
                routed: false,
            }),
        }
    }
}
