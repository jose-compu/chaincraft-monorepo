//! Forward-secret Reticulum links, reliable ordered Channel, and Buffer streams (SPEC/features/channel-reticulum-link.md).

use std::collections::{BTreeMap, BTreeSet};

use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::ChaCha20Poly1305;
use sha2::{Digest, Sha256};
use x25519_dalek::{PublicKey, StaticSecret};

use crate::crypto::{self, Algorithm, ED25519};
use crate::crypto_box;
use crate::error::{Error, Result};

pub const LINK_ID_DOMAIN: &[u8] = b"channel.reticulum.link.id";
pub const LINK_PROOF_DOMAIN: &[u8] = b"channel.reticulum.link.proof";
pub const LINK_IDENTIFY_DOMAIN: &[u8] = b"channel.reticulum.link.identify";
pub const LINK_KEY_INFO_I2R: &[u8] = b"channel.reticulum.link.key.i2r";
pub const LINK_KEY_INFO_R2I: &[u8] = b"channel.reticulum.link.key.r2i";

pub const CIPHER_SUITE_X25519_CHACHA20_POLY1305: u8 = 0x01;
pub const DEFAULT_LINK_MTU: u16 = 500;
pub const MIN_LINK_MTU: u16 = 128;
pub const MAX_LINK_MTU: u16 = 512;

pub const NONCE_PREFIX_I2R: [u8; 4] = *b"I2R\0";
pub const NONCE_PREFIX_R2I: [u8; 4] = *b"R2I\0";
pub const REPLAY_WINDOW_SIZE: usize = 64;

pub const MIN_KEEPALIVE_MS: u64 = 5_000;
pub const MAX_KEEPALIVE_MS: u64 = 360_000;

pub const DEFAULT_CHANNEL_WINDOW: usize = 16;
pub const DEFAULT_CHANNEL_MAX_RETRIES: u32 = 5;

pub const MAX_BUFFER_STREAMS: usize = 16;
pub const MAX_STREAM_ID: u16 = 16383;
pub const DEFAULT_STREAM_CREDIT: usize = 4096;
pub const DEFAULT_LINK_CREDIT: usize = 16384;

pub const MAX_PENDING_HANDSHAKES: usize = 32;
pub const HANDSHAKE_TIMEOUT_PER_HOP_MS: u64 = 6_000;

pub const FRAME_LINK_REQUEST: u8 = 0x01;
pub const FRAME_LINK_PROOF: u8 = 0x02;
pub const FRAME_LINK_RTT: u8 = 0x03;
pub const FRAME_LINK_IDENTIFY: u8 = 0x04;
pub const FRAME_LINK_KEEPALIVE: u8 = 0x05;
pub const FRAME_LINK_TEARDOWN: u8 = 0x06;
pub const FRAME_LINK_DATA: u8 = 0x07;

pub const CHANNEL_SUBTYPE_MSG: u8 = 0x10;
pub const CHANNEL_SUBTYPE_ACK: u8 = 0x11;

pub const STREAM_MSG_DATA: u16 = 0xFF00;
pub const STREAM_MSG_CREDIT: u16 = 0xFF01;
pub const STREAM_FLAG_EOF: u8 = 0x01;

pub const ENCRYPTED_HEADER_LEN: usize = 25;
pub const AEAD_TAG_LEN: usize = 16;
pub const ENCRYPTED_OVERHEAD: usize = ENCRYPTED_HEADER_LEN + AEAD_TAG_LEN;

fn proto_err(msg: impl Into<String>) -> Error {
    Error::Protocol(msg.into())
}

fn hmac_sha256(key: &[u8], data: &[u8]) -> [u8; 32] {
    let mut block_key = [0u8; 64];
    if key.len() > 64 {
        let digest = Sha256::digest(key);
        block_key[..32].copy_from_slice(&digest);
    } else {
        block_key[..key.len()].copy_from_slice(key);
    }
    let mut ipad = [0x36u8; 64];
    let mut opad = [0x5cu8; 64];
    for i in 0..64 {
        ipad[i] ^= block_key[i];
        opad[i] ^= block_key[i];
    }
    let mut inner = Sha256::new();
    inner.update(ipad);
    inner.update(data);
    let inner_hash = inner.finalize();

    let mut outer = Sha256::new();
    outer.update(opad);
    outer.update(inner_hash);
    let out = outer.finalize();
    let mut res = [0u8; 32];
    res.copy_from_slice(&out);
    res
}

pub fn hkdf_sha256(salt: &[u8], ikm: &[u8], info: &[u8], length: usize) -> Result<Vec<u8>> {
    if length == 0 || length > 255 * 32 {
        return Err(proto_err("invalid HKDF output length"));
    }
    let zero_salt = [0u8; 32];
    let actual_salt = if salt.is_empty() {
        &zero_salt[..]
    } else {
        salt
    };
    let prk = hmac_sha256(actual_salt, ikm);
    let mut okm = Vec::with_capacity(length);
    let mut t: Vec<u8> = Vec::new();
    let mut counter: u8 = 1;
    while okm.len() < length {
        let mut msg = Vec::with_capacity(t.len() + info.len() + 1);
        msg.extend_from_slice(&t);
        msg.extend_from_slice(info);
        msg.push(counter);
        let block = hmac_sha256(&prk, &msg);
        okm.extend_from_slice(&block);
        t = block.to_vec();
        counter = counter.wrapping_add(1);
    }
    okm.truncate(length);
    Ok(okm)
}

pub fn compute_link_id(destination: &[u8], request_frame: &[u8]) -> Result<[u8; 16]> {
    if destination.len() != 16 {
        return Err(proto_err("destination must be 16 bytes"));
    }
    let mut h = Sha256::new();
    h.update(LINK_ID_DOMAIN);
    h.update(b":");
    h.update(destination);
    h.update(request_frame);
    let digest = h.finalize();
    let mut out = [0u8; 16];
    out.copy_from_slice(&digest[..16]);
    Ok(out)
}

pub fn compute_transcript_hash(request_frame: &[u8], proof_body: &[u8]) -> [u8; 32] {
    let mut h = Sha256::new();
    h.update(request_frame);
    h.update(proof_body);
    let digest = h.finalize();
    let mut out = [0u8; 32];
    out.copy_from_slice(&digest);
    out
}

pub fn compute_proof_digest(
    destination: &[u8],
    link_id: &[u8],
    transcript_hash: &[u8],
) -> [u8; 32] {
    let mut h = Sha256::new();
    h.update(LINK_PROOF_DOMAIN);
    h.update(b":");
    h.update(destination);
    h.update(link_id);
    h.update(transcript_hash);
    let digest = h.finalize();
    let mut out = [0u8; 32];
    out.copy_from_slice(&digest);
    out
}

pub fn compute_identify_digest(link_id: &[u8], transcript_hash: &[u8]) -> [u8; 32] {
    let mut h = Sha256::new();
    h.update(LINK_IDENTIFY_DOMAIN);
    h.update(b":");
    h.update(link_id);
    h.update(transcript_hash);
    let digest = h.finalize();
    let mut out = [0u8; 32];
    out.copy_from_slice(&digest);
    out
}

pub fn derive_session_keys(
    local_ephem_sec: &[u8],
    remote_ephem_pub: &[u8],
    transcript_hash: &[u8],
) -> Result<([u8; 32], [u8; 32])> {
    if local_ephem_sec.len() != 32 || remote_ephem_pub.len() != 32 {
        return Err(proto_err("X25519 keys must be 32 bytes"));
    }
    let mut sk = [0u8; 32];
    sk.copy_from_slice(local_ephem_sec);
    let mut pk = [0u8; 32];
    pk.copy_from_slice(remote_ephem_pub);
    let secret = StaticSecret::from(sk);
    let public = PublicKey::from(pk);
    let shared = secret.diffie_hellman(&public).to_bytes();
    sk.fill(0);
    if shared == [0u8; 32] {
        return Err(proto_err("zero X25519 shared secret"));
    }
    let k1 = hkdf_sha256(transcript_hash, &shared, LINK_KEY_INFO_I2R, 32)?;
    let k2 = hkdf_sha256(transcript_hash, &shared, LINK_KEY_INFO_R2I, 32)?;
    let mut key_i2r = [0u8; 32];
    let mut key_r2i = [0u8; 32];
    key_i2r.copy_from_slice(&k1);
    key_r2i.copy_from_slice(&k2);
    Ok((key_i2r, key_r2i))
}

pub fn keepalive_interval_ms(rtt_ms: u64) -> u64 {
    let val = rtt_ms.max(1).saturating_mul(10);
    val.clamp(MIN_KEEPALIVE_MS, MAX_KEEPALIVE_MS)
}

#[derive(Clone, Debug)]
pub struct ReplayWindow {
    size: usize,
    highest: Option<u64>,
    mask: u64,
}

impl ReplayWindow {
    pub fn new(size: usize) -> Result<Self> {
        if size == 0 || size > 64 {
            return Err(proto_err("replay window size must be 1..=64"));
        }
        Ok(Self {
            size,
            highest: None,
            mask: 0,
        })
    }

    pub fn check(&self, counter: u64) -> bool {
        let Some(high) = self.highest else {
            return true;
        };
        if counter > high {
            return true;
        }
        let diff = (high - counter) as usize;
        if diff >= self.size {
            return false;
        }
        (self.mask & (1u64 << diff)) == 0
    }

    pub fn accept(&mut self, counter: u64) -> Result<()> {
        if !self.check(counter) {
            return Err(proto_err("replayed or stale packet counter"));
        }
        let Some(high) = self.highest else {
            self.highest = Some(counter);
            self.mask = 1;
            return Ok(());
        };
        if counter > high {
            let shift = (counter - high) as usize;
            if shift >= self.size {
                self.mask = 1;
            } else {
                let width_mask = if self.size == 64 {
                    u64::MAX
                } else {
                    (1u64 << self.size) - 1
                };
                self.mask = ((self.mask << shift) | 1) & width_mask;
            }
            self.highest = Some(counter);
        } else {
            let diff = (high - counter) as usize;
            self.mask |= 1u64 << diff;
        }
        Ok(())
    }
}

#[derive(Clone, Debug)]
pub struct LinkRelayTable {
    max_pending: usize,
    timeout_per_hop_ms: u64,
    entries: BTreeMap<[u8; 16], (String, u64)>,
}

impl LinkRelayTable {
    pub fn new(max_pending: usize, timeout_per_hop_ms: u64) -> Self {
        Self {
            max_pending,
            timeout_per_hop_ms,
            entries: BTreeMap::new(),
        }
    }

    pub fn prune(&mut self, now_ms: u64) -> usize {
        let before = self.entries.len();
        self.entries.retain(|_, (_, exp)| now_ms <= *exp);
        before - self.entries.len()
    }

    pub fn record(&mut self, link_id: [u8; 16], prev_hop: &str, hops: u32, now_ms: u64) -> bool {
        self.prune(now_ms);
        if !self.entries.contains_key(&link_id) && self.entries.len() >= self.max_pending {
            return false;
        }
        let exp = now_ms.saturating_add(u64::from(hops.max(1)) * self.timeout_per_hop_ms);
        self.entries.insert(link_id, (prev_hop.to_string(), exp));
        true
    }

    pub fn lookup(&mut self, link_id: &[u8; 16], now_ms: u64) -> Option<String> {
        self.prune(now_ms);
        self.entries.get(link_id).map(|(hop, _)| hop.clone())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LinkRole {
    Initiator,
    Responder,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LinkState {
    Pending,
    Handshake,
    Active,
    Stale,
    Closed,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LinkEvent {
    Rtt {
        counter: u64,
        rtt_ms: u64,
    },
    Identify {
        counter: u64,
        sign_pub: [u8; 32],
    },
    Keepalive {
        counter: u64,
        is_response: bool,
        reply: Option<Vec<u8>>,
    },
    Teardown {
        counter: u64,
        reason: u8,
    },
    Data {
        counter: u64,
        payload: Vec<u8>,
    },
}

pub struct ReticulumLink {
    pub role: LinkRole,
    pub destination: [u8; 16],
    pub link_id: [u8; 16],
    pub mtu: u16,
    pub state: LinkState,
    pub created_at_ms: u64,
    pub last_inbound_ms: u64,
    pub stale_since_ms: Option<u64>,
    pub rtt_ms: u64,
    pub transcript_hash: Option<[u8; 32]>,
    pub peer_sign_pub: Option<[u8; 32]>,
    pub initiator_sign_pub: Option<[u8; 32]>,

    request_frame: Option<Vec<u8>>,
    ephem_sec: Option<[u8; 32]>,
    send_key: Option<[u8; 32]>,
    recv_key: Option<[u8; 32]>,
    send_counter: u64,
    replay: ReplayWindow,
    proof_sent_at_ms: Option<u64>,
}

impl ReticulumLink {
    pub fn max_plaintext_len(&self) -> usize {
        usize::from(self.mtu).saturating_sub(ENCRYPTED_OVERHEAD)
    }

    pub fn keepalive_ms(&self) -> u64 {
        keepalive_interval_ms(self.rtt_ms)
    }

    fn erase_keys(&mut self) {
        if let Some(ref mut k) = self.ephem_sec {
            k.fill(0);
        }
        if let Some(ref mut k) = self.send_key {
            k.fill(0);
        }
        if let Some(ref mut k) = self.recv_key {
            k.fill(0);
        }
        self.ephem_sec = None;
        self.send_key = None;
        self.recv_key = None;
    }

    pub fn initiate(
        destination: [u8; 16],
        responder_sign_pub: [u8; 32],
        ephem_sec: [u8; 32],
        nonce: [u8; 16],
        now_ms: u64,
        mtu: u16,
        suites: &[u8],
    ) -> Result<(Self, Vec<u8>)> {
        if !(MIN_LINK_MTU..=MAX_LINK_MTU).contains(&mtu) {
            return Err(proto_err("mtu out of range"));
        }
        if suites.is_empty() || !suites.contains(&CIPHER_SUITE_X25519_CHACHA20_POLY1305) {
            return Err(proto_err("unsupported cipher suite list"));
        }
        let ephem_pub = crypto_box::public_key(&ephem_sec).map_err(proto_err)?;
        let mut req = Vec::with_capacity(68 + suites.len());
        req.push(FRAME_LINK_REQUEST);
        req.extend_from_slice(&destination);
        req.extend_from_slice(&ephem_pub);
        req.extend_from_slice(&nonce);
        req.extend_from_slice(&mtu.to_be_bytes());
        req.push(suites.len() as u8);
        req.extend_from_slice(suites);

        let link_id = compute_link_id(&destination, &req)?;
        let link = Self {
            role: LinkRole::Initiator,
            destination,
            link_id,
            mtu,
            state: LinkState::Handshake,
            created_at_ms: now_ms,
            last_inbound_ms: now_ms,
            stale_since_ms: None,
            rtt_ms: 0,
            transcript_hash: None,
            peer_sign_pub: Some(responder_sign_pub),
            initiator_sign_pub: None,
            request_frame: Some(req.clone()),
            ephem_sec: Some(ephem_sec),
            send_key: None,
            recv_key: None,
            send_counter: 0,
            replay: ReplayWindow::new(REPLAY_WINDOW_SIZE)?,
            proof_sent_at_ms: None,
        };
        Ok((link, req))
    }

    pub fn respond(
        destination: [u8; 16],
        responder_sign_sec: &[u8],
        mut ephem_sec: [u8; 32],
        request_frame: &[u8],
        now_ms: u64,
    ) -> Result<(Self, Vec<u8>)> {
        if request_frame.len() < 68 || request_frame[0] != FRAME_LINK_REQUEST {
            return Err(proto_err("invalid LINK_REQUEST frame"));
        }
        if request_frame[1..17] != destination {
            return Err(proto_err("LINK_REQUEST destination mismatch"));
        }
        let init_ephem_pub = &request_frame[17..49];
        let mtu = u16::from_be_bytes([request_frame[65], request_frame[66]]);
        let suite_count = usize::from(request_frame[67]);
        if request_frame.len() != 68 + suite_count || suite_count == 0 {
            return Err(proto_err("malformed LINK_REQUEST suites"));
        }
        if !(MIN_LINK_MTU..=MAX_LINK_MTU).contains(&mtu) {
            return Err(proto_err("LINK_REQUEST mtu out of range"));
        }
        let suites = &request_frame[68..];
        if !suites.contains(&CIPHER_SUITE_X25519_CHACHA20_POLY1305) {
            return Err(proto_err("no supported cipher suite offered"));
        }

        let link_id = compute_link_id(&destination, request_frame)?;
        let resp_ephem_pub = crypto_box::public_key(&ephem_sec).map_err(proto_err)?;
        let mut proof_body = Vec::with_capacity(50);
        proof_body.push(FRAME_LINK_PROOF);
        proof_body.extend_from_slice(&link_id);
        proof_body.extend_from_slice(&resp_ephem_pub);
        proof_body.push(CIPHER_SUITE_X25519_CHACHA20_POLY1305);

        let transcript_hash = compute_transcript_hash(request_frame, &proof_body);
        let digest = compute_proof_digest(&destination, &link_id, &transcript_hash);
        let sig = crypto::sign(Algorithm::Ed25519, &digest, responder_sign_sec, None)
            .map_err(proto_err)?
            .signature;
        let mut proof_frame = Vec::with_capacity(114);
        proof_frame.extend_from_slice(&proof_body);
        proof_frame.extend_from_slice(&sig);

        let keys_res = derive_session_keys(&ephem_sec, init_ephem_pub, &transcript_hash);
        ephem_sec.fill(0);
        let (key_i2r, key_r2i) = keys_res?;

        let link = Self {
            role: LinkRole::Responder,
            destination,
            link_id,
            mtu,
            state: LinkState::Handshake,
            created_at_ms: now_ms,
            last_inbound_ms: now_ms,
            stale_since_ms: None,
            rtt_ms: 0,
            transcript_hash: Some(transcript_hash),
            peer_sign_pub: None,
            initiator_sign_pub: None,
            request_frame: None,
            ephem_sec: None,
            send_key: Some(key_r2i),
            recv_key: Some(key_i2r),
            send_counter: 0,
            replay: ReplayWindow::new(REPLAY_WINDOW_SIZE)?,
            proof_sent_at_ms: Some(now_ms),
        };
        Ok((link, proof_frame))
    }

    pub fn handle_proof(&mut self, proof_frame: &[u8], now_ms: u64) -> Result<Vec<u8>> {
        if self.role != LinkRole::Initiator || self.state != LinkState::Handshake {
            return Err(proto_err("unexpected LINK_PROOF"));
        }
        if proof_frame.len() != 114 || proof_frame[0] != FRAME_LINK_PROOF {
            return Err(proto_err("invalid LINK_PROOF frame"));
        }
        if proof_frame[1..17] != self.link_id {
            return Err(proto_err("LINK_PROOF link_id mismatch"));
        }
        let resp_ephem_pub = &proof_frame[17..49];
        if proof_frame[49] != CIPHER_SUITE_X25519_CHACHA20_POLY1305 {
            return Err(proto_err("unsupported cipher suite in LINK_PROOF"));
        }
        let sig = &proof_frame[50..114];
        let proof_body = &proof_frame[..50];
        let req = self
            .request_frame
            .as_ref()
            .ok_or_else(|| proto_err("missing request frame"))?;
        let peer_pub = self
            .peer_sign_pub
            .as_ref()
            .ok_or_else(|| proto_err("missing responder sign pub"))?;
        let transcript_hash = compute_transcript_hash(req, proof_body);
        let digest = compute_proof_digest(&self.destination, &self.link_id, &transcript_hash);
        if !crypto::verify(ED25519, &digest, sig, peer_pub) {
            return Err(proto_err("invalid LINK_PROOF signature"));
        }

        let mut ephem = self
            .ephem_sec
            .take()
            .ok_or_else(|| proto_err("missing ephemeral secret"))?;
        let keys_res = derive_session_keys(&ephem, resp_ephem_pub, &transcript_hash);
        ephem.fill(0);
        let (key_i2r, key_r2i) = keys_res?;

        self.transcript_hash = Some(transcript_hash);
        self.send_key = Some(key_i2r);
        self.recv_key = Some(key_r2i);
        self.rtt_ms = now_ms.saturating_sub(self.created_at_ms);
        self.last_inbound_ms = now_ms;
        self.state = LinkState::Active;
        let rtt_u32 = u32::try_from(self.rtt_ms).unwrap_or(u32::MAX);
        self.encrypt_frame(FRAME_LINK_RTT, &rtt_u32.to_be_bytes())
    }

    fn encrypt_frame(&mut self, kind: u8, plaintext: &[u8]) -> Result<Vec<u8>> {
        let Some(key) = self.send_key else {
            return Err(proto_err("link has no active session key"));
        };
        if self.state == LinkState::Closed {
            return Err(proto_err("link is closed"));
        }
        if plaintext.len() > self.max_plaintext_len() {
            return Err(proto_err("payload exceeds link MTU"));
        }
        let counter = self.send_counter;
        self.send_counter = self
            .send_counter
            .checked_add(1)
            .ok_or_else(|| proto_err("send counter exhausted; open a new link"))?;

        let prefix = match self.role {
            LinkRole::Initiator => NONCE_PREFIX_I2R,
            LinkRole::Responder => NONCE_PREFIX_R2I,
        };
        let mut nonce = [0u8; 12];
        nonce[..4].copy_from_slice(&prefix);
        nonce[4..].copy_from_slice(&counter.to_be_bytes());

        let mut aad = [0u8; ENCRYPTED_HEADER_LEN];
        aad[0] = kind;
        aad[1..17].copy_from_slice(&self.link_id);
        aad[17..25].copy_from_slice(&counter.to_be_bytes());

        let cipher =
            ChaCha20Poly1305::new_from_slice(&key).map_err(|e| proto_err(e.to_string()))?;
        let ct = cipher
            .encrypt(
                (&nonce).into(),
                Payload {
                    msg: plaintext,
                    aad: &aad,
                },
            )
            .map_err(|e| proto_err(e.to_string()))?;
        let mut out = Vec::with_capacity(ENCRYPTED_HEADER_LEN + ct.len());
        out.extend_from_slice(&aad);
        out.extend_from_slice(&ct);
        Ok(out)
    }

    fn decrypt_frame(&mut self, frame: &[u8]) -> Result<(u8, u64, Vec<u8>)> {
        let Some(key) = self.recv_key else {
            return Err(proto_err("link is closed"));
        };
        if self.state == LinkState::Closed {
            return Err(proto_err("link is closed"));
        }
        if frame.len() < ENCRYPTED_OVERHEAD {
            return Err(proto_err("encrypted frame too short"));
        }
        let kind = frame[0];
        if frame[1..17] != self.link_id {
            return Err(proto_err("frame link_id mismatch"));
        }
        let counter = u64::from_be_bytes(frame[17..25].try_into().unwrap());
        if !self.replay.check(counter) {
            return Err(proto_err("replayed or stale frame counter"));
        }
        let prefix = match self.role {
            LinkRole::Initiator => NONCE_PREFIX_R2I,
            LinkRole::Responder => NONCE_PREFIX_I2R,
        };
        let mut nonce = [0u8; 12];
        nonce[..4].copy_from_slice(&prefix);
        nonce[4..].copy_from_slice(&counter.to_be_bytes());
        let aad = &frame[..25];
        let cipher =
            ChaCha20Poly1305::new_from_slice(&key).map_err(|e| proto_err(e.to_string()))?;
        let pt = cipher
            .decrypt(
                (&nonce).into(),
                Payload {
                    msg: &frame[25..],
                    aad,
                },
            )
            .map_err(|_| proto_err("frame authentication failed"))?;
        self.replay.accept(counter)?;
        Ok((kind, counter, pt))
    }

    pub fn send_identify(&mut self, sign_sec: &[u8]) -> Result<Vec<u8>> {
        if self.role != LinkRole::Initiator || self.state != LinkState::Active {
            return Err(proto_err("LINK_IDENTIFY requires active initiator link"));
        }
        let th = self
            .transcript_hash
            .ok_or_else(|| proto_err("missing transcript hash"))?;
        let pub_key = crypto::public_key(Algorithm::Ed25519, sign_sec).map_err(proto_err)?;
        let digest = compute_identify_digest(&self.link_id, &th);
        let sig = crypto::sign(Algorithm::Ed25519, &digest, sign_sec, None)
            .map_err(proto_err)?
            .signature;
        let mut pt = Vec::with_capacity(96);
        pt.extend_from_slice(&pub_key);
        pt.extend_from_slice(&sig);
        self.encrypt_frame(FRAME_LINK_IDENTIFY, &pt)
    }

    pub fn send_data(&mut self, payload: &[u8]) -> Result<Vec<u8>> {
        if self.state != LinkState::Active {
            return Err(proto_err("cannot send LINK_DATA before link is ACTIVE"));
        }
        self.encrypt_frame(FRAME_LINK_DATA, payload)
    }

    pub fn send_keepalive(&mut self, is_response: bool) -> Result<Vec<u8>> {
        if self.state != LinkState::Active && self.state != LinkState::Stale {
            return Err(proto_err("cannot send keepalive on non-active link"));
        }
        self.encrypt_frame(FRAME_LINK_KEEPALIVE, &[u8::from(is_response)])
    }

    pub fn close(&mut self, reason: u8) -> Result<Vec<u8>> {
        if self.state == LinkState::Closed {
            return Err(proto_err("link already closed"));
        }
        let frame = if self.send_key.is_some() {
            self.encrypt_frame(FRAME_LINK_TEARDOWN, &[reason])?
        } else {
            Vec::new()
        };
        self.erase_keys();
        self.state = LinkState::Closed;
        Ok(frame)
    }

    pub fn force_close(&mut self) {
        self.erase_keys();
        self.state = LinkState::Closed;
    }

    pub fn handle_frame(&mut self, frame: &[u8], now_ms: u64) -> Result<LinkEvent> {
        if self.state == LinkState::Closed {
            return Err(proto_err("link is closed"));
        }
        let (kind, counter, pt) = self.decrypt_frame(frame)?;
        self.last_inbound_ms = now_ms;
        if self.state == LinkState::Stale {
            self.state = LinkState::Active;
            self.stale_since_ms = None;
        }

        if kind == FRAME_LINK_RTT {
            if self.role != LinkRole::Responder || self.state != LinkState::Handshake {
                return Err(proto_err("unexpected LINK_RTT"));
            }
            if pt.len() != 4 {
                return Err(proto_err("invalid LINK_RTT payload"));
            }
            let reported = u64::from(u32::from_be_bytes(pt[..4].try_into().unwrap()));
            let local = now_ms.saturating_sub(self.proof_sent_at_ms.unwrap_or(now_ms));
            self.rtt_ms = local.max(reported);
            self.state = LinkState::Active;
            return Ok(LinkEvent::Rtt {
                counter,
                rtt_ms: self.rtt_ms,
            });
        }

        if self.state != LinkState::Active {
            return Err(proto_err(
                "application frame received before link activation",
            ));
        }

        match kind {
            FRAME_LINK_IDENTIFY => {
                if self.role != LinkRole::Responder || pt.len() != 96 {
                    return Err(proto_err("invalid LINK_IDENTIFY frame"));
                }
                let th = self
                    .transcript_hash
                    .ok_or_else(|| proto_err("missing transcript hash"))?;
                let mut pub_key = [0u8; 32];
                pub_key.copy_from_slice(&pt[..32]);
                let sig = &pt[32..96];
                let digest = compute_identify_digest(&self.link_id, &th);
                if !crypto::verify(ED25519, &digest, sig, &pub_key) {
                    return Err(proto_err("invalid LINK_IDENTIFY signature"));
                }
                self.initiator_sign_pub = Some(pub_key);
                Ok(LinkEvent::Identify {
                    counter,
                    sign_pub: pub_key,
                })
            }
            FRAME_LINK_KEEPALIVE => {
                if pt.len() != 1 || pt[0] > 1 {
                    return Err(proto_err("invalid LINK_KEEPALIVE payload"));
                }
                let is_response = pt[0] == 1;
                let reply = if !is_response {
                    Some(self.send_keepalive(true)?)
                } else {
                    None
                };
                Ok(LinkEvent::Keepalive {
                    counter,
                    is_response,
                    reply,
                })
            }
            FRAME_LINK_TEARDOWN => {
                if pt.len() != 1 {
                    return Err(proto_err("invalid LINK_TEARDOWN payload"));
                }
                self.erase_keys();
                self.state = LinkState::Closed;
                Ok(LinkEvent::Teardown {
                    counter,
                    reason: pt[0],
                })
            }
            FRAME_LINK_DATA => Ok(LinkEvent::Data {
                counter,
                payload: pt,
            }),
            _ => Err(proto_err(format!("unknown encrypted frame kind: {kind}"))),
        }
    }

    pub fn tick(&mut self, now_ms: u64) -> Result<Vec<Vec<u8>>> {
        let interval = self.keepalive_ms();
        match self.state {
            LinkState::Active => {
                if now_ms.saturating_sub(self.last_inbound_ms) >= interval.saturating_mul(2) {
                    self.state = LinkState::Stale;
                    self.stale_since_ms = Some(now_ms);
                    return Ok(vec![self.send_keepalive(false)?]);
                }
                Ok(Vec::new())
            }
            LinkState::Stale => {
                if let Some(since) = self.stale_since_ms {
                    if now_ms.saturating_sub(since) >= interval {
                        self.erase_keys();
                        self.state = LinkState::Closed;
                    }
                }
                Ok(Vec::new())
            }
            _ => Ok(Vec::new()),
        }
    }
}

pub struct LinkChannel {
    pub link: ReticulumLink,
    pub window: usize,
    pub max_retries: u32,
    next_send_seq: u32,
    next_recv_seq: u32,
    unacked: BTreeMap<u32, (u16, Vec<u8>, u64, u32)>,
    received: BTreeMap<u32, (u16, Vec<u8>)>,
    reorder: BTreeMap<u32, (u16, Vec<u8>)>,
}

impl LinkChannel {
    pub fn new(link: ReticulumLink, window: usize, max_retries: u32) -> Result<Self> {
        if window == 0 {
            return Err(proto_err("channel window must be >= 1"));
        }
        Ok(Self {
            link,
            window,
            max_retries,
            next_send_seq: 0,
            next_recv_seq: 0,
            unacked: BTreeMap::new(),
            received: BTreeMap::new(),
            reorder: BTreeMap::new(),
        })
    }

    fn base_rto_ms(&self) -> u64 {
        self.link.rtt_ms.saturating_mul(2).max(100)
    }

    pub fn send(&mut self, msg_type: u16, payload: &[u8], now_ms: u64) -> Result<(u32, Vec<u8>)> {
        if self.unacked.len() >= self.window {
            return Err(proto_err("channel send window full"));
        }
        let seq = self.next_send_seq;
        self.next_send_seq = self.next_send_seq.wrapping_add(1);
        let mut wire = Vec::with_capacity(7 + payload.len());
        wire.push(CHANNEL_SUBTYPE_MSG);
        wire.extend_from_slice(&msg_type.to_be_bytes());
        wire.extend_from_slice(&seq.to_be_bytes());
        wire.extend_from_slice(payload);
        let frame = self.link.send_data(&wire)?;
        self.unacked
            .insert(seq, (msg_type, payload.to_vec(), now_ms, 0));
        Ok((seq, frame))
    }

    #[allow(clippy::type_complexity)]
    pub fn receive_payload(
        &mut self,
        data: &[u8],
    ) -> Result<(Vec<(u32, u16, Vec<u8>)>, Vec<Vec<u8>>)> {
        if data.is_empty() {
            return Err(proto_err("empty channel payload"));
        }
        if data[0] == CHANNEL_SUBTYPE_ACK {
            if data.len() != 5 {
                return Err(proto_err("invalid CHANNEL_ACK"));
            }
            let seq = u32::from_be_bytes(data[1..5].try_into().unwrap());
            self.unacked.remove(&seq);
            return Ok((Vec::new(), Vec::new()));
        }
        if data[0] != CHANNEL_SUBTYPE_MSG || data.len() < 7 {
            return Err(proto_err("invalid CHANNEL_MSG"));
        }
        let msg_type = u16::from_be_bytes([data[1], data[2]]);
        let seq = u32::from_be_bytes(data[3..7].try_into().unwrap());
        let payload = data[7..].to_vec();

        if let Some((prev_mt, prev_pl)) = self.received.get(&seq) {
            if *prev_mt == msg_type && *prev_pl == payload {
                let mut ack_wire = [0u8; 5];
                ack_wire[0] = CHANNEL_SUBTYPE_ACK;
                ack_wire[1..5].copy_from_slice(&seq.to_be_bytes());
                let ack = self.link.send_data(&ack_wire)?;
                return Ok((Vec::new(), vec![ack]));
            }
            self.link.force_close();
            return Err(proto_err("conflicting duplicate channel sequence"));
        }

        if seq < self.next_recv_seq {
            self.link.force_close();
            return Err(proto_err("stale unknown sequence"));
        }
        if seq >= self.next_recv_seq.saturating_add(self.window as u32) {
            return Err(proto_err("channel sequence outside receive window"));
        }

        self.received.insert(seq, (msg_type, payload.clone()));
        self.reorder.insert(seq, (msg_type, payload));

        let mut ack_wire = [0u8; 5];
        ack_wire[0] = CHANNEL_SUBTYPE_ACK;
        ack_wire[1..5].copy_from_slice(&seq.to_be_bytes());
        let ack = self.link.send_data(&ack_wire)?;

        let mut delivered = Vec::new();
        while let Some((mt, pl)) = self.reorder.remove(&self.next_recv_seq) {
            delivered.push((self.next_recv_seq, mt, pl));
            self.next_recv_seq = self.next_recv_seq.wrapping_add(1);
        }
        Ok((delivered, vec![ack]))
    }

    pub fn tick(&mut self, now_ms: u64) -> Result<Vec<Vec<u8>>> {
        if self.link.state == LinkState::Closed {
            return Ok(Vec::new());
        }
        let base_rto = self.base_rto_ms();
        let seqs: Vec<u32> = self.unacked.keys().copied().collect();
        let mut outbound = Vec::new();
        for seq in seqs {
            let (msg_type, payload, sent_at, retries) = self.unacked.get(&seq).cloned().unwrap();
            let rto = base_rto.saturating_mul(1u64 << retries.min(30));
            if now_ms.saturating_sub(sent_at) >= rto {
                if retries >= self.max_retries {
                    self.link.force_close();
                    return Ok(Vec::new());
                }
                let mut wire = Vec::with_capacity(7 + payload.len());
                wire.push(CHANNEL_SUBTYPE_MSG);
                wire.extend_from_slice(&msg_type.to_be_bytes());
                wire.extend_from_slice(&seq.to_be_bytes());
                wire.extend_from_slice(&payload);
                outbound.push(self.link.send_data(&wire)?);
                self.unacked
                    .insert(seq, (msg_type, payload, now_ms, retries + 1));
            }
        }
        Ok(outbound)
    }
}

pub struct BufferMux {
    pub channel: LinkChannel,
    pub stream_credit: usize,
    pub link_credit: usize,
    pub max_streams: usize,
    send_credit: BTreeMap<u16, usize>,
    recv_buf: BTreeMap<u16, Vec<u8>>,
    recv_eof: BTreeMap<u16, bool>,
    send_eof: BTreeMap<u16, bool>,
    link_send_credit: usize,
    link_recv_used: usize,
}

impl BufferMux {
    pub fn new(
        channel: LinkChannel,
        stream_credit: usize,
        link_credit: usize,
        max_streams: usize,
    ) -> Self {
        Self {
            channel,
            stream_credit,
            link_credit,
            max_streams,
            send_credit: BTreeMap::new(),
            recv_buf: BTreeMap::new(),
            recv_eof: BTreeMap::new(),
            send_eof: BTreeMap::new(),
            link_send_credit: link_credit,
            link_recv_used: 0,
        }
    }

    fn active_stream_count(&self) -> usize {
        let mut ids: BTreeSet<u16> = self.send_credit.keys().copied().collect();
        ids.extend(self.recv_buf.keys().copied());
        ids.len()
    }

    pub fn open_stream(&mut self, stream_id: u16) -> Result<()> {
        if stream_id > MAX_STREAM_ID {
            return Err(proto_err("stream_id out of range 0..=16383"));
        }
        let exists =
            self.send_credit.contains_key(&stream_id) || self.recv_buf.contains_key(&stream_id);
        if !exists && self.active_stream_count() >= self.max_streams {
            return Err(proto_err("max active buffer streams reached"));
        }
        self.send_credit
            .entry(stream_id)
            .or_insert(self.stream_credit);
        self.recv_buf.entry(stream_id).or_default();
        self.recv_eof.entry(stream_id).or_insert(false);
        self.send_eof.entry(stream_id).or_insert(false);
        Ok(())
    }

    pub fn write(
        &mut self,
        stream_id: u16,
        data: &[u8],
        now_ms: u64,
        eof: bool,
    ) -> Result<Vec<Vec<u8>>> {
        if stream_id > MAX_STREAM_ID {
            return Err(proto_err("stream_id out of range"));
        }
        if !self.send_credit.contains_key(&stream_id) {
            self.open_stream(stream_id)?;
        }
        if *self.send_eof.get(&stream_id).unwrap_or(&false) {
            return Err(proto_err("cannot write after EOF"));
        }
        let sc = *self.send_credit.get(&stream_id).unwrap();
        if data.len() > sc || data.len() > self.link_send_credit {
            return Err(proto_err("stream or link credit exceeded"));
        }
        let max_chunk = self.channel.link.max_plaintext_len().saturating_sub(10);
        if max_chunk == 0 {
            return Err(proto_err("MTU too small for BufferMux"));
        }
        let chunks: Vec<&[u8]> = if data.is_empty() {
            vec![&[]]
        } else {
            data.chunks(max_chunk).collect()
        };
        if self.channel.unacked.len() + chunks.len() > self.channel.window {
            return Err(proto_err("channel window insufficient for stream write"));
        }
        let mut frames = Vec::with_capacity(chunks.len());
        let last = chunks.len() - 1;
        for (i, chunk) in chunks.into_iter().enumerate() {
            let flags = if eof && i == last { STREAM_FLAG_EOF } else { 0 };
            let mut wire = Vec::with_capacity(3 + chunk.len());
            wire.extend_from_slice(&stream_id.to_be_bytes());
            wire.push(flags);
            wire.extend_from_slice(chunk);
            let (_, frame) = self.channel.send(STREAM_MSG_DATA, &wire, now_ms)?;
            frames.push(frame);
        }
        *self.send_credit.get_mut(&stream_id).unwrap() -= data.len();
        self.link_send_credit -= data.len();
        if eof {
            self.send_eof.insert(stream_id, true);
        }
        Ok(frames)
    }

    pub fn on_channel_message(&mut self, msg_type: u16, payload: &[u8]) -> Result<()> {
        if msg_type == STREAM_MSG_DATA {
            if payload.len() < 3 {
                return Err(proto_err("invalid STREAM_DATA"));
            }
            let stream_id = u16::from_be_bytes([payload[0], payload[1]]);
            let flags = payload[2];
            let chunk = &payload[3..];
            if stream_id > MAX_STREAM_ID {
                return Err(proto_err("stream_id out of range"));
            }
            if !self.recv_buf.contains_key(&stream_id)
                && self.active_stream_count() >= self.max_streams
            {
                return Err(proto_err("max active buffer streams reached"));
            }
            if *self.recv_eof.get(&stream_id).unwrap_or(&false) {
                return Err(proto_err("data received after stream EOF"));
            }
            let cur_len = self.recv_buf.get(&stream_id).map_or(0, Vec::len);
            if cur_len + chunk.len() > self.stream_credit {
                return Err(proto_err("inbound stream credit exceeded"));
            }
            if self.link_recv_used + chunk.len() > self.link_credit {
                return Err(proto_err("inbound link credit exceeded"));
            }
            self.send_credit
                .entry(stream_id)
                .or_insert(self.stream_credit);
            self.send_eof.entry(stream_id).or_insert(false);
            let buf = self.recv_buf.entry(stream_id).or_default();
            buf.extend_from_slice(chunk);
            self.link_recv_used += chunk.len();
            if (flags & STREAM_FLAG_EOF) != 0 {
                self.recv_eof.insert(stream_id, true);
            } else {
                self.recv_eof.entry(stream_id).or_insert(false);
            }
            return Ok(());
        }
        if msg_type == STREAM_MSG_CREDIT {
            if payload.len() != 6 {
                return Err(proto_err("invalid STREAM_CREDIT"));
            }
            let stream_id = u16::from_be_bytes([payload[0], payload[1]]);
            let delta = u32::from_be_bytes(payload[2..6].try_into().unwrap()) as usize;
            let Some(sc) = self.send_credit.get_mut(&stream_id) else {
                return Err(proto_err("credit for unknown stream"));
            };
            *sc = (*sc + delta).min(self.stream_credit);
            self.link_send_credit = (self.link_send_credit + delta).min(self.link_credit);
            return Ok(());
        }
        Err(proto_err(format!(
            "unexpected BufferMux msg_type: {msg_type}"
        )))
    }

    pub fn read(
        &mut self,
        stream_id: u16,
        max_bytes: usize,
        now_ms: u64,
    ) -> Result<(Vec<u8>, bool, Vec<Vec<u8>>)> {
        let Some(buf) = self.recv_buf.get_mut(&stream_id) else {
            return Err(proto_err("unknown stream_id"));
        };
        let n = buf.len().min(max_bytes);
        let out: Vec<u8> = buf.drain(..n).collect();
        let remaining = buf.len();
        self.link_recv_used = self.link_recv_used.saturating_sub(n);
        let eof = *self.recv_eof.get(&stream_id).unwrap_or(&false) && remaining == 0;
        let mut frames = Vec::new();
        if n > 0 {
            let mut wire = [0u8; 6];
            wire[0..2].copy_from_slice(&stream_id.to_be_bytes());
            wire[2..6].copy_from_slice(&(n as u32).to_be_bytes());
            let (_, frame) = self.channel.send(STREAM_MSG_CREDIT, &wire, now_ms)?;
            frames.push(frame);
        }
        Ok((out, eof, frames))
    }
}
