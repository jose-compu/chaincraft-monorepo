//! Resumable, compressed, windowed resource transfers over channel.reticulum.link (SPEC/features/channel-reticulum-resource.md).

use std::collections::{BTreeMap, BTreeSet};
use std::io::{Read, Write};

use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::ChaCha20Poly1305;
use flate2::read::DeflateDecoder;
use flate2::write::DeflateEncoder;
use flate2::Compression;
use sha2::{Digest, Sha256};

use crate::canonical::{bytes_to_hex, hex_to_bytes};
use crate::error::{Error, Result};
use crate::reticulum_link::ENCRYPTED_OVERHEAD;

pub const RESOURCE_ID_DOMAIN: &[u8] = b"channel.reticulum.resource.id";
pub const RESOURCE_PROOF_DOMAIN: &[u8] = b"channel.reticulum.resource.proof";
pub const RESOURCE_CHECKPOINT_AAD: &[u8] = b"channel.reticulum.resource.checkpoint";

pub const DEFAULT_MAX_RESOURCE_BYTES: usize = 16 * 1024 * 1024;
pub const DEFAULT_SEGMENT_BYTES: usize = 1024 * 1024;
pub const DEFAULT_MAX_CONCURRENT_RESOURCES: usize = 4;

pub const COMP_NONE: u8 = 0x00;
pub const COMP_DEFLATE_RAW: u8 = 0x01;

pub const WINDOW_MIN: usize = 2;
pub const WINDOW_INIT: usize = 2;
pub const WINDOW_MAX_VERY_SLOW: usize = 4;
pub const WINDOW_MAX_SLOW: usize = 10;
pub const WINDOW_MAX_FAST: usize = 64;
pub const DEFAULT_RESOURCE_MAX_RETRIES: u32 = 5;

pub const RES_SUBTYPE_ADV: u8 = 0x20;
pub const RES_SUBTYPE_ACCEPT: u8 = 0x21;
pub const RES_SUBTYPE_REJECT: u8 = 0x22;
pub const RES_SUBTYPE_PART: u8 = 0x23;
pub const RES_SUBTYPE_SACK: u8 = 0x24;
pub const RES_SUBTYPE_PROOF: u8 = 0x25;
pub const RES_SUBTYPE_CANCEL: u8 = 0x26;

pub const PART_HEADER_LEN: usize = 21;

fn proto_err(msg: impl Into<String>) -> Error {
    Error::Protocol(msg.into())
}

pub fn compute_resource_id(orig_hash: &[u8], seg_index: u16, seg_count: u16) -> Result<[u8; 16]> {
    if orig_hash.len() != 32 {
        return Err(proto_err("orig_hash must be 32 bytes"));
    }
    let mut h = Sha256::new();
    h.update(RESOURCE_ID_DOMAIN);
    h.update(b":");
    h.update(orig_hash);
    h.update(seg_index.to_be_bytes());
    h.update(seg_count.to_be_bytes());
    let digest = h.finalize();
    let mut out = [0u8; 16];
    out.copy_from_slice(&digest[..16]);
    Ok(out)
}

pub fn compute_resource_proof(resource_id: &[u8], orig_hash: &[u8], xfer_hash: &[u8]) -> [u8; 32] {
    let mut h = Sha256::new();
    h.update(RESOURCE_PROOF_DOMAIN);
    h.update(b":");
    h.update(resource_id);
    h.update(orig_hash);
    h.update(xfer_hash);
    let digest = h.finalize();
    let mut out = [0u8; 32];
    out.copy_from_slice(&digest);
    out
}

pub fn compress_raw_deflate(data: &[u8]) -> Result<Vec<u8>> {
    let mut enc = DeflateEncoder::new(Vec::new(), Compression::default());
    enc.write_all(data).map_err(|e| proto_err(e.to_string()))?;
    enc.finish().map_err(|e| proto_err(e.to_string()))
}

pub fn decompress_raw_deflate(data: &[u8], expected_len: usize) -> Result<Vec<u8>> {
    let mut dec = DeflateDecoder::new(data);
    let mut out = Vec::with_capacity(expected_len.min(65536));
    let mut buf = [0u8; 4096];
    loop {
        let n = dec
            .read(&mut buf)
            .map_err(|_| proto_err("invalid raw DEFLATE stream"))?;
        if n == 0 {
            break;
        }
        if out.len() + n > expected_len {
            return Err(proto_err(
                "decompressed data exceeds advertised original length",
            ));
        }
        out.extend_from_slice(&buf[..n]);
    }
    if dec.total_in() as usize != data.len() {
        return Err(proto_err("trailing data after raw DEFLATE stream"));
    }
    if out.len() != expected_len {
        return Err(proto_err("decompressed length mismatch"));
    }
    Ok(out)
}

pub fn encode_sack_bitmap(received: &BTreeSet<u32>, base_index: u32, total_parts: u32) -> Vec<u8> {
    let remaining = total_parts.saturating_sub(base_index) as usize;
    if remaining == 0 {
        return Vec::new();
    }
    let mut buf = vec![0u8; remaining.div_ceil(8)];
    for &idx in received {
        if idx >= base_index && idx < total_parts {
            let offset = (idx - base_index) as usize;
            buf[offset >> 3] |= 1u8 << (offset & 7);
        }
    }
    buf
}

pub fn decode_sack_bitmap(
    bitmap: &[u8],
    base_index: u32,
    total_parts: u32,
) -> Result<BTreeSet<u32>> {
    let remaining = total_parts.saturating_sub(base_index) as usize;
    let expected_bytes = remaining.div_ceil(8);
    if bitmap.len() > expected_bytes {
        return Err(proto_err("SACK bitmap too long"));
    }
    let mut out = BTreeSet::new();
    for (byte_i, &byte_val) in bitmap.iter().enumerate() {
        for bit_i in 0..8 {
            let offset = byte_i * 8 + bit_i;
            let bit = (byte_val >> bit_i) & 1;
            if offset >= remaining {
                if bit != 0 {
                    return Err(proto_err("nonzero unused padding bits in SACK bitmap"));
                }
            } else if bit != 0 {
                out.insert(base_index + offset as u32);
            }
        }
    }
    Ok(out)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ResourceAdvertisement {
    pub resource_id: [u8; 16],
    pub kind: String,
    pub orig_len: u32,
    pub xfer_len: u32,
    pub part_size: u16,
    pub part_count: u32,
    pub comp: u8,
    pub seg_index: u16,
    pub seg_count: u16,
    pub orig_hash: [u8; 32],
    pub xfer_hash: [u8; 32],
    pub expires_at: u64,
}

impl ResourceAdvertisement {
    pub fn encode(&self) -> Result<Vec<u8>> {
        let kind_bytes = self.kind.as_bytes();
        if kind_bytes.len() > 255 {
            return Err(proto_err("resource kind too long"));
        }
        let mut out = Vec::with_capacity(18 + kind_bytes.len() + 19 + 64 + 8);
        out.push(RES_SUBTYPE_ADV);
        out.extend_from_slice(&self.resource_id);
        out.push(kind_bytes.len() as u8);
        out.extend_from_slice(kind_bytes);
        out.extend_from_slice(&self.orig_len.to_be_bytes());
        out.extend_from_slice(&self.xfer_len.to_be_bytes());
        out.extend_from_slice(&self.part_size.to_be_bytes());
        out.extend_from_slice(&self.part_count.to_be_bytes());
        out.push(self.comp);
        out.extend_from_slice(&self.seg_index.to_be_bytes());
        out.extend_from_slice(&self.seg_count.to_be_bytes());
        out.extend_from_slice(&self.orig_hash);
        out.extend_from_slice(&self.xfer_hash);
        out.extend_from_slice(&self.expires_at.to_be_bytes());
        Ok(out)
    }

    pub fn decode(frame: &[u8]) -> Result<Self> {
        if frame.len() < 18 || frame[0] != RES_SUBTYPE_ADV {
            return Err(proto_err("invalid RESOURCE_ADV frame"));
        }
        let mut resource_id = [0u8; 16];
        resource_id.copy_from_slice(&frame[1..17]);
        let kind_len = usize::from(frame[17]);
        let expected_len = 18 + kind_len + 19 + 64 + 8;
        if frame.len() != expected_len {
            return Err(proto_err("malformed RESOURCE_ADV length"));
        }
        let kind = std::str::from_utf8(&frame[18..18 + kind_len])
            .map_err(|_| proto_err("invalid UTF-8 kind"))?
            .to_string();
        let mut pos = 18 + kind_len;
        let orig_len = u32::from_be_bytes(frame[pos..pos + 4].try_into().unwrap());
        pos += 4;
        let xfer_len = u32::from_be_bytes(frame[pos..pos + 4].try_into().unwrap());
        pos += 4;
        let part_size = u16::from_be_bytes([frame[pos], frame[pos + 1]]);
        pos += 2;
        let part_count = u32::from_be_bytes(frame[pos..pos + 4].try_into().unwrap());
        pos += 4;
        let comp = frame[pos];
        pos += 1;
        let seg_index = u16::from_be_bytes([frame[pos], frame[pos + 1]]);
        pos += 2;
        let seg_count = u16::from_be_bytes([frame[pos], frame[pos + 1]]);
        pos += 2;
        let mut orig_hash = [0u8; 32];
        orig_hash.copy_from_slice(&frame[pos..pos + 32]);
        pos += 32;
        let mut xfer_hash = [0u8; 32];
        xfer_hash.copy_from_slice(&frame[pos..pos + 32]);
        pos += 32;
        let expires_at = u64::from_be_bytes(frame[pos..pos + 8].try_into().unwrap());
        Ok(Self {
            resource_id,
            kind,
            orig_len,
            xfer_len,
            part_size,
            part_count,
            comp,
            seg_index,
            seg_count,
            orig_hash,
            xfer_hash,
            expires_at,
        })
    }
}

fn encode_sack_like(
    subtype: u8,
    resource_id: &[u8; 16],
    base_index: u32,
    contiguous: u32,
    bitmap: &[u8],
) -> Vec<u8> {
    let mut out = Vec::with_capacity(27 + bitmap.len());
    out.push(subtype);
    out.extend_from_slice(resource_id);
    out.extend_from_slice(&base_index.to_be_bytes());
    out.extend_from_slice(&contiguous.to_be_bytes());
    out.extend_from_slice(&(bitmap.len() as u16).to_be_bytes());
    out.extend_from_slice(bitmap);
    out
}

fn decode_sack_like(frame: &[u8], expected_subtype: u8) -> Result<([u8; 16], u32, u32, Vec<u8>)> {
    if frame.len() < 27 || frame[0] != expected_subtype {
        return Err(proto_err("invalid SACK/ACCEPT frame"));
    }
    let mut rid = [0u8; 16];
    rid.copy_from_slice(&frame[1..17]);
    let base_index = u32::from_be_bytes(frame[17..21].try_into().unwrap());
    let contiguous = u32::from_be_bytes(frame[21..25].try_into().unwrap());
    let b_len = usize::from(u16::from_be_bytes([frame[25], frame[26]]));
    if frame.len() != 27 + b_len {
        return Err(proto_err("malformed SACK/ACCEPT bitmap length"));
    }
    Ok((rid, base_index, contiguous, frame[27..].to_vec()))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LinkSpeed {
    VerySlow,
    Slow,
    Fast,
}

impl LinkSpeed {
    pub fn window_cap(self) -> usize {
        match self {
            LinkSpeed::VerySlow => WINDOW_MAX_VERY_SLOW,
            LinkSpeed::Slow => WINDOW_MAX_SLOW,
            LinkSpeed::Fast => WINDOW_MAX_FAST,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SenderState {
    Advertised,
    Transferring,
    Complete,
    Failed,
    Cancelled,
}

pub struct ResourceSender {
    pub adv: ResourceAdvertisement,
    pub xfer_bytes: Vec<u8>,
    pub window: usize,
    pub window_max: usize,
    pub max_retries: u32,
    pub state: SenderState,
    pub acked: BTreeSet<u32>,
    pub in_flight: BTreeMap<u32, u64>,
    pub retries: u32,
    window_clean: bool,
}

impl ResourceSender {
    #[allow(clippy::too_many_arguments)]
    pub fn create(
        payload: &[u8],
        kind: &str,
        link_mtu: u16,
        expires_at: u64,
        seg_index: u16,
        seg_count: u16,
        link_speed: LinkSpeed,
        max_retries: u32,
        compress: bool,
    ) -> Result<Self> {
        let max_part = usize::from(link_mtu).saturating_sub(ENCRYPTED_OVERHEAD + PART_HEADER_LEN);
        if max_part == 0 {
            return Err(proto_err("link_mtu too small for resource parts"));
        }
        let orig_len = payload.len();
        let mut orig_hash = [0u8; 32];
        orig_hash.copy_from_slice(&Sha256::digest(payload));
        let mut comp = COMP_NONE;
        let mut xfer = payload.to_vec();
        if compress && orig_len > 0 {
            let compressed = compress_raw_deflate(payload)?;
            if compressed.len() < orig_len {
                comp = COMP_DEFLATE_RAW;
                xfer = compressed;
            }
        }
        let xfer_len = xfer.len();
        let mut xfer_hash = [0u8; 32];
        xfer_hash.copy_from_slice(&Sha256::digest(&xfer));
        let part_count = if xfer_len == 0 {
            0
        } else {
            xfer_len.div_ceil(max_part) as u32
        };
        let resource_id = compute_resource_id(&orig_hash, seg_index, seg_count)?;
        let adv = ResourceAdvertisement {
            resource_id,
            kind: kind.to_string(),
            orig_len: orig_len as u32,
            xfer_len: xfer_len as u32,
            part_size: max_part as u16,
            part_count,
            comp,
            seg_index,
            seg_count,
            orig_hash,
            xfer_hash,
            expires_at,
        };
        Ok(Self {
            adv,
            xfer_bytes: xfer,
            window: WINDOW_INIT,
            window_max: link_speed.window_cap(),
            max_retries,
            state: SenderState::Advertised,
            acked: BTreeSet::new(),
            in_flight: BTreeMap::new(),
            retries: 0,
            window_clean: true,
        })
    }

    pub fn advertisement_frame(&self) -> Result<Vec<u8>> {
        self.adv.encode()
    }

    fn part_frame(&self, idx: u32) -> Vec<u8> {
        let start = (idx as usize) * usize::from(self.adv.part_size);
        let end = (start + usize::from(self.adv.part_size)).min(self.xfer_bytes.len());
        let chunk = &self.xfer_bytes[start..end];
        let mut out = Vec::with_capacity(PART_HEADER_LEN + chunk.len());
        out.push(RES_SUBTYPE_PART);
        out.extend_from_slice(&self.adv.resource_id);
        out.extend_from_slice(&idx.to_be_bytes());
        out.extend_from_slice(chunk);
        out
    }

    fn send_next_window(&mut self, now_ms: u64) -> Vec<Vec<u8>> {
        let mut frames = Vec::new();
        for idx in 0..self.adv.part_count {
            if self.in_flight.len() >= self.window {
                break;
            }
            if !self.acked.contains(&idx) && !self.in_flight.contains_key(&idx) {
                frames.push(self.part_frame(idx));
                self.in_flight.insert(idx, now_ms);
            }
        }
        frames
    }

    pub fn handle_frame(&mut self, frame: &[u8], now_ms: u64) -> Result<Vec<Vec<u8>>> {
        if frame.is_empty() {
            return Err(proto_err("empty resource frame"));
        }
        match frame[0] {
            RES_SUBTYPE_REJECT => {
                if frame.len() != 18 || frame[1..17] != self.adv.resource_id {
                    return Err(proto_err("invalid RESOURCE_REJECT"));
                }
                self.state = SenderState::Failed;
                Ok(Vec::new())
            }
            RES_SUBTYPE_CANCEL => {
                if frame.len() != 18 || frame[1..17] != self.adv.resource_id {
                    return Err(proto_err("invalid RESOURCE_CANCEL"));
                }
                self.state = SenderState::Cancelled;
                self.in_flight.clear();
                Ok(Vec::new())
            }
            RES_SUBTYPE_PROOF => {
                if frame.len() != 49 || frame[1..17] != self.adv.resource_id {
                    return Err(proto_err("invalid RESOURCE_PROOF"));
                }
                let expected = compute_resource_proof(
                    &self.adv.resource_id,
                    &self.adv.orig_hash,
                    &self.adv.xfer_hash,
                );
                if frame[17..49] != expected {
                    return Err(proto_err("RESOURCE_PROOF digest mismatch"));
                }
                self.state = SenderState::Complete;
                self.in_flight.clear();
                Ok(Vec::new())
            }
            RES_SUBTYPE_ACCEPT | RES_SUBTYPE_SACK => {
                let subtype = frame[0];
                let (rid, base_index, contiguous, bitmap) = decode_sack_like(frame, subtype)?;
                if rid != self.adv.resource_id {
                    return Err(proto_err("resource_id mismatch"));
                }
                let mut newly_acked: BTreeSet<u32> =
                    (0..contiguous.min(self.adv.part_count)).collect();
                newly_acked.extend(decode_sack_bitmap(
                    &bitmap,
                    base_index,
                    self.adv.part_count,
                )?);
                for idx in newly_acked {
                    self.acked.insert(idx);
                    self.in_flight.remove(&idx);
                }
                if subtype == RES_SUBTYPE_ACCEPT {
                    self.state = SenderState::Transferring;
                } else if self.in_flight.is_empty() {
                    if self.window_clean && self.window < self.window_max {
                        self.window += 1;
                    }
                    self.window_clean = true;
                }
                Ok(self.send_next_window(now_ms))
            }
            other => Err(proto_err(format!(
                "unexpected sender resource subtype: {other}"
            ))),
        }
    }

    pub fn tick(&mut self, now_ms: u64, rto_ms: u64) -> Vec<Vec<u8>> {
        if self.state != SenderState::Transferring || self.in_flight.is_empty() {
            return Vec::new();
        }
        let timed_out: Vec<u32> = self
            .in_flight
            .iter()
            .filter_map(|(&idx, &sent_at)| {
                if now_ms.saturating_sub(sent_at) >= rto_ms {
                    Some(idx)
                } else {
                    None
                }
            })
            .collect();
        if timed_out.is_empty() {
            return Vec::new();
        }
        self.retries += 1;
        if self.retries > self.max_retries {
            self.state = SenderState::Failed;
            self.in_flight.clear();
            return Vec::new();
        }
        self.window = (self.window / 2).max(WINDOW_MIN);
        self.window_clean = false;
        let mut frames = Vec::new();
        for idx in timed_out {
            if !self.acked.contains(&idx) {
                frames.push(self.part_frame(idx));
                self.in_flight.insert(idx, now_ms);
            }
        }
        frames
    }

    pub fn cancel(&mut self, reason: u8) -> Vec<u8> {
        self.state = SenderState::Cancelled;
        self.in_flight.clear();
        let mut out = Vec::with_capacity(18);
        out.push(RES_SUBTYPE_CANCEL);
        out.extend_from_slice(&self.adv.resource_id);
        out.push(reason);
        out
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ResourceEvent {
    Complete {
        resource_id: [u8; 16],
        kind: String,
        seg_index: u16,
        seg_count: u16,
        data: Vec<u8>,
    },
    Error {
        reason: String,
    },
    Cancelled {
        resource_id: [u8; 16],
    },
}

struct IncomingTransfer {
    adv: ResourceAdvertisement,
    peer_sign_pub: Vec<u8>,
    parts: BTreeMap<u32, Vec<u8>>,
}

impl IncomingTransfer {
    fn contiguous_count(&self) -> u32 {
        let mut c = 0u32;
        while self.parts.contains_key(&c) {
            c += 1;
        }
        c
    }
}

pub struct ResourceReceiver {
    pub max_resource_bytes: usize,
    pub max_concurrent: usize,
    transfers: BTreeMap<[u8; 16], IncomingTransfer>,
}

impl ResourceReceiver {
    pub fn new(max_resource_bytes: usize, max_concurrent: usize) -> Self {
        Self {
            max_resource_bytes,
            max_concurrent,
            transfers: BTreeMap::new(),
        }
    }

    pub fn active_count(&self) -> usize {
        self.transfers.len()
    }

    fn reject(resource_id: &[u8; 16], reason: u8) -> Vec<u8> {
        let mut out = Vec::with_capacity(18);
        out.push(RES_SUBTYPE_REJECT);
        out.extend_from_slice(resource_id);
        out.push(reason);
        out
    }

    fn make_sack(subtype: u8, transfer: &IncomingTransfer) -> Vec<u8> {
        let contig = transfer.contiguous_count();
        let keys: BTreeSet<u32> = transfer.parts.keys().copied().collect();
        let bitmap = encode_sack_bitmap(&keys, contig, transfer.adv.part_count);
        encode_sack_like(subtype, &transfer.adv.resource_id, contig, contig, &bitmap)
    }

    pub fn handle_frame(
        &mut self,
        frame: &[u8],
        now_ms: u64,
        peer_sign_pub: &[u8],
    ) -> Result<(Vec<Vec<u8>>, Option<ResourceEvent>)> {
        if frame.is_empty() {
            return Err(proto_err("empty resource frame"));
        }
        match frame[0] {
            RES_SUBTYPE_ADV => {
                let adv = ResourceAdvertisement::decode(frame)?;
                let expected_id =
                    compute_resource_id(&adv.orig_hash, adv.seg_index, adv.seg_count)?;
                if adv.resource_id != expected_id {
                    return Ok((vec![Self::reject(&adv.resource_id, 1)], None));
                }
                if (adv.orig_len as usize) > self.max_resource_bytes {
                    return Ok((vec![Self::reject(&adv.resource_id, 2)], None));
                }
                if adv.comp != COMP_NONE && adv.comp != COMP_DEFLATE_RAW {
                    return Ok((vec![Self::reject(&adv.resource_id, 3)], None));
                }
                if adv.part_size == 0 || adv.seg_count == 0 || adv.seg_index >= adv.seg_count {
                    return Ok((vec![Self::reject(&adv.resource_id, 4)], None));
                }
                let expected_parts = if adv.xfer_len == 0 {
                    0
                } else {
                    (adv.xfer_len as usize).div_ceil(usize::from(adv.part_size)) as u32
                };
                if adv.part_count != expected_parts {
                    return Ok((vec![Self::reject(&adv.resource_id, 5)], None));
                }
                if now_ms > adv.expires_at {
                    return Ok((vec![Self::reject(&adv.resource_id, 6)], None));
                }

                if let Some(existing) = self.transfers.get(&adv.resource_id) {
                    let same_peer = existing.peer_sign_pub == peer_sign_pub;
                    let same_hashes = existing.adv.orig_hash == adv.orig_hash
                        && existing.adv.xfer_hash == adv.xfer_hash
                        && existing.adv.part_size == adv.part_size
                        && existing.adv.part_count == adv.part_count
                        && now_ms <= existing.adv.expires_at;
                    if same_peer && same_hashes {
                        return Ok((vec![Self::make_sack(RES_SUBTYPE_ACCEPT, existing)], None));
                    }
                    self.transfers.remove(&adv.resource_id);
                }

                if self.transfers.len() >= self.max_concurrent {
                    return Ok((vec![Self::reject(&adv.resource_id, 7)], None));
                }

                let rid = adv.resource_id;
                let zero_parts = adv.part_count == 0;
                self.transfers.insert(
                    rid,
                    IncomingTransfer {
                        adv,
                        peer_sign_pub: peer_sign_pub.to_vec(),
                        parts: BTreeMap::new(),
                    },
                );
                if zero_parts {
                    return Ok(self.complete(&rid));
                }
                let sack = Self::make_sack(RES_SUBTYPE_ACCEPT, self.transfers.get(&rid).unwrap());
                Ok((vec![sack], None))
            }
            RES_SUBTYPE_PART => {
                if frame.len() < PART_HEADER_LEN {
                    return Err(proto_err("invalid RESOURCE_PART"));
                }
                let mut rid = [0u8; 16];
                rid.copy_from_slice(&frame[1..17]);
                let part_index = u32::from_be_bytes(frame[17..21].try_into().unwrap());
                let data = &frame[21..];
                let Some(transfer) = self.transfers.get_mut(&rid) else {
                    return Ok((vec![Self::reject(&rid, 8)], None));
                };
                if part_index >= transfer.adv.part_count {
                    self.transfers.remove(&rid);
                    return Ok((
                        vec![Self::reject(&rid, 9)],
                        Some(ResourceEvent::Error {
                            reason: "part_index out of range".into(),
                        }),
                    ));
                }
                if let Some(prev) = transfer.parts.get(&part_index) {
                    if prev == data {
                        let sack = Self::make_sack(RES_SUBTYPE_SACK, transfer);
                        return Ok((vec![sack], None));
                    }
                    self.transfers.remove(&rid);
                    return Ok((
                        vec![Self::reject(&rid, 10)],
                        Some(ResourceEvent::Error {
                            reason: "conflicting duplicate part".into(),
                        }),
                    ));
                }
                transfer.parts.insert(part_index, data.to_vec());
                let done = transfer.parts.len() == transfer.adv.part_count as usize;
                if done {
                    return Ok(self.complete(&rid));
                }
                let sack = Self::make_sack(RES_SUBTYPE_SACK, transfer);
                Ok((vec![sack], None))
            }
            RES_SUBTYPE_CANCEL => {
                if frame.len() != 18 {
                    return Err(proto_err("invalid RESOURCE_CANCEL"));
                }
                let mut rid = [0u8; 16];
                rid.copy_from_slice(&frame[1..17]);
                self.transfers.remove(&rid);
                Ok((
                    Vec::new(),
                    Some(ResourceEvent::Cancelled { resource_id: rid }),
                ))
            }
            other => Err(proto_err(format!(
                "unexpected receiver resource subtype: {other}"
            ))),
        }
    }

    fn complete(&mut self, rid: &[u8; 16]) -> (Vec<Vec<u8>>, Option<ResourceEvent>) {
        let transfer = self.transfers.remove(rid).unwrap();
        let adv = transfer.adv;
        let mut reassembled = Vec::with_capacity(adv.xfer_len as usize);
        for i in 0..adv.part_count {
            if let Some(chunk) = transfer.parts.get(&i) {
                reassembled.extend_from_slice(chunk);
            }
        }
        if reassembled.len() != adv.xfer_len as usize {
            return (
                vec![Self::reject(&adv.resource_id, 11)],
                Some(ResourceEvent::Error {
                    reason: "transferred length mismatch".into(),
                }),
            );
        }
        if Sha256::digest(&reassembled).as_slice() != adv.xfer_hash {
            return (
                vec![Self::reject(&adv.resource_id, 12)],
                Some(ResourceEvent::Error {
                    reason: "transferred digest mismatch".into(),
                }),
            );
        }
        let orig = if adv.comp == COMP_DEFLATE_RAW {
            match decompress_raw_deflate(&reassembled, adv.orig_len as usize) {
                Ok(v) => v,
                Err(e) => {
                    return (
                        vec![Self::reject(&adv.resource_id, 13)],
                        Some(ResourceEvent::Error {
                            reason: e.to_string(),
                        }),
                    );
                }
            }
        } else {
            reassembled
        };
        if orig.len() != adv.orig_len as usize || Sha256::digest(&orig).as_slice() != adv.orig_hash
        {
            return (
                vec![Self::reject(&adv.resource_id, 14)],
                Some(ResourceEvent::Error {
                    reason: "original digest mismatch".into(),
                }),
            );
        }
        let proof = compute_resource_proof(&adv.resource_id, &adv.orig_hash, &adv.xfer_hash);
        let mut proof_frame = Vec::with_capacity(49);
        proof_frame.push(RES_SUBTYPE_PROOF);
        proof_frame.extend_from_slice(&adv.resource_id);
        proof_frame.extend_from_slice(&proof);
        (
            vec![proof_frame],
            Some(ResourceEvent::Complete {
                resource_id: adv.resource_id,
                kind: adv.kind,
                seg_index: adv.seg_index,
                seg_count: adv.seg_count,
                data: orig,
            }),
        )
    }

    pub fn export_checkpoint(
        &self,
        resource_id: &[u8; 16],
        storage_key: &[u8; 32],
        nonce: &[u8; 12],
    ) -> Result<Vec<u8>> {
        let Some(transfer) = self.transfers.get(resource_id) else {
            return Err(proto_err("unknown transfer for checkpoint"));
        };
        let mut parts_map = serde_json::Map::new();
        for (k, v) in &transfer.parts {
            parts_map.insert(k.to_string(), serde_json::Value::String(bytes_to_hex(v)));
        }
        let obj = serde_json::json!({
            "adv": bytes_to_hex(&transfer.adv.encode()?),
            "peer_sign_pub": bytes_to_hex(&transfer.peer_sign_pub),
            "parts": parts_map,
        });
        let raw = serde_json::to_vec(&obj).map_err(|e| proto_err(e.to_string()))?;
        let cipher =
            ChaCha20Poly1305::new_from_slice(storage_key).map_err(|e| proto_err(e.to_string()))?;
        let ct = cipher
            .encrypt(
                nonce.into(),
                Payload {
                    msg: &raw,
                    aad: RESOURCE_CHECKPOINT_AAD,
                },
            )
            .map_err(|e| proto_err(e.to_string()))?;
        let mut out = Vec::with_capacity(12 + ct.len());
        out.extend_from_slice(nonce);
        out.extend_from_slice(&ct);
        Ok(out)
    }

    pub fn import_checkpoint(
        &mut self,
        ciphertext: &[u8],
        storage_key: &[u8; 32],
    ) -> Result<[u8; 16]> {
        if ciphertext.len() < 28 {
            return Err(proto_err("invalid checkpoint ciphertext"));
        }
        let mut nonce = [0u8; 12];
        nonce.copy_from_slice(&ciphertext[..12]);
        let cipher =
            ChaCha20Poly1305::new_from_slice(storage_key).map_err(|e| proto_err(e.to_string()))?;
        let raw = cipher
            .decrypt(
                (&nonce).into(),
                Payload {
                    msg: &ciphertext[12..],
                    aad: RESOURCE_CHECKPOINT_AAD,
                },
            )
            .map_err(|_| proto_err("checkpoint authentication failed"))?;
        let obj: serde_json::Value =
            serde_json::from_slice(&raw).map_err(|e| proto_err(e.to_string()))?;
        let adv_hex = obj["adv"]
            .as_str()
            .ok_or_else(|| proto_err("missing adv in checkpoint"))?;
        let peer_hex = obj["peer_sign_pub"]
            .as_str()
            .ok_or_else(|| proto_err("missing peer_sign_pub in checkpoint"))?;
        let adv = ResourceAdvertisement::decode(&hex_to_bytes(adv_hex)?)?;
        let peer_sign_pub = hex_to_bytes(peer_hex)?;
        let mut parts = BTreeMap::new();
        if let Some(map) = obj["parts"].as_object() {
            for (k, v) in map {
                let idx: u32 = k
                    .parse()
                    .map_err(|_| proto_err("invalid part index in checkpoint"))?;
                let bytes = hex_to_bytes(
                    v.as_str()
                        .ok_or_else(|| proto_err("invalid part hex in checkpoint"))?,
                )?;
                parts.insert(idx, bytes);
            }
        }
        let rid = adv.resource_id;
        self.transfers.insert(
            rid,
            IncomingTransfer {
                adv,
                peer_sign_pub,
                parts,
            },
        );
        Ok(rid)
    }
}
