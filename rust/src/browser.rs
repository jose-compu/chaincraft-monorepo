//! Browser mesh over a string link — SPEC/features/channel-browser.md.

use std::collections::{BTreeMap, BTreeSet};

use crate::canonical::JsonValue;
use crate::channel;
use crate::envelope::Envelope;
use crate::error::Error;

pub const MAX_LINK_BYTES: usize = 65507;

#[derive(Default)]
pub struct MemoryLink {
    peer: Option<*mut Vec<String>>,
    pub pending: Vec<String>,
}

impl MemoryLink {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn pair(a: &mut MemoryLink, b: &mut MemoryLink) {
        let a_pending = &mut a.pending as *mut Vec<String>;
        let b_pending = &mut b.pending as *mut Vec<String>;
        a.peer = Some(b_pending);
        b.peer = Some(a_pending);
    }

    pub fn send(&mut self, text: String) {
        if let Some(peer) = self.peer {
            unsafe {
                (*peer).push(text);
            }
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RelayItem {
    pub id: String,
    pub type_name: String,
    pub from: String,
}

#[derive(Default)]
pub struct BrowserMesh {
    order: Vec<String>,
    links: BTreeMap<String, MemoryLink>,
    inbox: BTreeMap<String, Vec<RelayItem>>,
    seen: BTreeSet<String>,
}

impl BrowserMesh {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn join(&mut self, addr: &str) -> bool {
        let parsed = channel::parse_address(addr);
        if !parsed.ok || parsed.scheme != "webrtc" {
            return false;
        }
        if self.inbox.contains_key(&parsed.canonical) {
            return false;
        }
        self.order.push(parsed.canonical.clone());
        self.inbox.insert(parsed.canonical, Vec::new());
        true
    }

    pub fn attach(&mut self, addr: &str, link: MemoryLink) -> bool {
        let parsed = channel::parse_address(addr);
        if !parsed.ok || !self.inbox.contains_key(&parsed.canonical) {
            return false;
        }
        if self.links.contains_key(&parsed.canonical) {
            return false;
        }
        self.links.insert(parsed.canonical, link);
        true
    }

    pub fn broadcast_text(&mut self, text: String) {
        for link in self.links.values_mut() {
            link.send(text.clone());
        }
    }

    pub fn send(&mut self, local: &str, type_name: &str, data: JsonValue) -> Option<String> {
        let parsed = channel::parse_address(local);
        if !parsed.ok || !self.inbox.contains_key(&parsed.canonical) {
            return None;
        }
        let link = self.links.get_mut(&parsed.canonical)?;
        let env = Envelope::build(type_name, data, Some(0)).ok()?;
        let text = env.to_json().ok()?;
        link.send(text);
        Some(env.id)
    }

    pub fn deliver(&mut self, from_addr: &str, text: &str) -> bool {
        let parsed = channel::parse_address(from_addr);
        if !parsed.ok {
            return false;
        }
        let size = text.len();
        if !(1..=MAX_LINK_BYTES).contains(&size) {
            return false;
        }
        let env = match Envelope::parse_text(text, Some(0)) {
            Ok(env) => env,
            Err(Error::Protocol(_) | Error::Canonical(_)) => return false,
            Err(_) => return false,
        };
        if !self.seen.insert(env.id.clone()) {
            return true;
        }
        let item = RelayItem {
            id: env.id,
            type_name: env.type_name,
            from: parsed.canonical.clone(),
        };
        for member in &self.order {
            if member == &parsed.canonical {
                continue;
            }
            if let Some(boxes) = self.inbox.get_mut(member) {
                boxes.push(item.clone());
            }
        }
        true
    }

    pub fn drain_link(&mut self, addr: &str) -> Vec<String> {
        let parsed = channel::parse_address(addr);
        if !parsed.ok {
            return Vec::new();
        }
        let Some(link) = self.links.get_mut(&parsed.canonical) else {
            return Vec::new();
        };
        let out = link.pending.clone();
        link.pending.clear();
        out
    }

    pub fn take(&mut self, addr: &str) -> Vec<RelayItem> {
        let parsed = channel::parse_address(addr);
        if !parsed.ok {
            return Vec::new();
        }
        let Some(boxes) = self.inbox.get_mut(&parsed.canonical) else {
            return Vec::new();
        };
        let out = boxes.clone();
        boxes.clear();
        out
    }
}
