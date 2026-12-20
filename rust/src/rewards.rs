//! Block reward schedules — SPEC/features/chain-rewards.md.

use std::collections::BTreeMap;

use crate::canonical::{JsonValue, MAX_SAFE_INT};

pub const BPS: i64 = 10_000;

pub fn legacy_schedule_report(reward: i64) -> BTreeMap<String, JsonValue> {
    let mut out = BTreeMap::new();
    out.insert("kind".into(), JsonValue::String("legacy".into()));
    out.insert("reward".into(), JsonValue::Number(reward));
    out
}

pub fn checked_mul(a: i64, b: i64) -> Option<i64> {
    if a == 0 || b == 0 {
        return Some(0);
    }
    if a > MAX_SAFE_INT / b {
        return None;
    }
    Some(a * b)
}

pub fn era(h: i64, interval: i64) -> i64 {
    (h - 1) / interval
}

fn is_int(value: &JsonValue) -> Option<i64> {
    value.as_i64()
}

fn kind_keys(kind: &str) -> Option<&'static [&'static str]> {
    match kind {
        "fixed" => Some(&["kind", "initial", "cap"]),
        "halving" => Some(&["kind", "initial", "interval", "cap"]),
        "tail" => Some(&["kind", "initial", "interval", "tail", "cap"]),
        "linear" => Some(&["kind", "initial", "decay", "floor", "cap"]),
        "geometric" => Some(&["kind", "initial", "decay_bps", "floor", "cap"]),
        _ => None,
    }
}

fn named_schedule(name: &str) -> Option<BTreeMap<String, JsonValue>> {
    let obj = match name {
        "fixed" => JsonValue::object([
            ("kind".into(), JsonValue::String("fixed".into())),
            ("initial".into(), JsonValue::Number(1)),
        ]),
        "halving" => JsonValue::object([
            ("kind".into(), JsonValue::String("halving".into())),
            ("initial".into(), JsonValue::Number(50)),
            ("interval".into(), JsonValue::Number(4)),
        ]),
        "tail" => JsonValue::object([
            ("kind".into(), JsonValue::String("tail".into())),
            ("initial".into(), JsonValue::Number(50)),
            ("interval".into(), JsonValue::Number(4)),
            ("tail".into(), JsonValue::Number(1)),
        ]),
        "linear" => JsonValue::object([
            ("kind".into(), JsonValue::String("linear".into())),
            ("initial".into(), JsonValue::Number(20)),
            ("decay".into(), JsonValue::Number(2)),
            ("floor".into(), JsonValue::Number(1)),
        ]),
        "geometric" => JsonValue::object([
            ("kind".into(), JsonValue::String("geometric".into())),
            ("initial".into(), JsonValue::Number(100)),
            ("decay_bps".into(), JsonValue::Number(1000)),
            ("floor".into(), JsonValue::Number(1)),
        ]),
        _ => return None,
    };
    Some(obj.as_object()?.clone())
}

#[derive(Clone, Debug)]
pub struct RewardSchedule {
    normalized: BTreeMap<String, JsonValue>,
    cap: Option<i64>,
}

impl RewardSchedule {
    pub fn normalized(&self) -> &BTreeMap<String, JsonValue> {
        &self.normalized
    }

    pub fn cap(&self) -> Option<i64> {
        self.cap
    }

    pub fn raw(&self, h: i64) -> Result<i64, String> {
        let kind = self
            .normalized
            .get("kind")
            .and_then(JsonValue::as_str)
            .ok_or_else(|| "invalid schedule kind".to_string())?;
        match kind {
            "fixed" => Ok(self
                .normalized
                .get("initial")
                .and_then(JsonValue::as_i64)
                .unwrap()),
            "halving" => self.raw_halving(h),
            "tail" => {
                let tail = self
                    .normalized
                    .get("tail")
                    .and_then(JsonValue::as_i64)
                    .unwrap();
                Ok(tail.max(self.raw_halving(h)?))
            }
            "linear" => self.raw_linear(h),
            "geometric" => self.raw_geometric(h),
            _ => Err("invalid schedule kind".into()),
        }
    }

    fn raw_halving(&self, h: i64) -> Result<i64, String> {
        let initial = self
            .normalized
            .get("initial")
            .and_then(JsonValue::as_i64)
            .unwrap();
        let interval = self
            .normalized
            .get("interval")
            .and_then(JsonValue::as_i64)
            .unwrap();
        let e = era(h, interval);
        if e >= 53 {
            return Ok(0);
        }
        Ok(initial / 2i64.pow(e as u32))
    }

    fn raw_linear(&self, h: i64) -> Result<i64, String> {
        let initial = self
            .normalized
            .get("initial")
            .and_then(JsonValue::as_i64)
            .unwrap();
        let decay = self
            .normalized
            .get("decay")
            .and_then(JsonValue::as_i64)
            .unwrap();
        let floor = self
            .normalized
            .get("floor")
            .and_then(JsonValue::as_i64)
            .unwrap_or(0);
        let delta = match checked_mul(decay, h - 1) {
            Some(d) => d,
            None => return Ok(floor),
        };
        if initial <= delta {
            return Ok(floor);
        }
        Ok(floor.max(initial - delta))
    }

    fn raw_geometric(&self, h: i64) -> Result<i64, String> {
        let initial = self
            .normalized
            .get("initial")
            .and_then(JsonValue::as_i64)
            .unwrap();
        let decay_bps = self
            .normalized
            .get("decay_bps")
            .and_then(JsonValue::as_i64)
            .unwrap();
        let floor = self
            .normalized
            .get("floor")
            .and_then(JsonValue::as_i64)
            .unwrap_or(0);
        let mut r = initial;
        for _ in 1..h {
            let num = match checked_mul(r, BPS - decay_bps) {
                Some(n) => n,
                None => return Ok(floor),
            };
            r = num / BPS;
            if r < floor {
                return Ok(floor);
            }
        }
        Ok(floor.max(r))
    }

    pub fn mint(&self, h: i64, circulating_before: i64) -> Result<i64, String> {
        let raw = self.raw(h)?;
        let Some(cap) = self.cap else {
            return Ok(raw);
        };
        let room = cap - circulating_before;
        if room <= 0 {
            return Ok(0);
        }
        Ok(raw.min(room))
    }
}

fn normalize_object(
    obj: &BTreeMap<String, JsonValue>,
    genesis_supply: i64,
) -> Result<RewardSchedule, String> {
    let kind = obj
        .get("kind")
        .and_then(JsonValue::as_str)
        .ok_or_else(|| "unknown reward schedule kind".to_string())?;
    let allowed = kind_keys(kind).ok_or_else(|| "unknown reward schedule kind".to_string())?;
    let allowed_set: std::collections::BTreeSet<&str> = allowed.iter().copied().collect();
    for key in obj.keys() {
        if !allowed_set.contains(key.as_str()) {
            return Err(format!("unknown reward schedule key: {key}"));
        }
    }
    let mut cap: Option<i64> = None;
    if let Some(cap_val) = obj.get("cap") {
        let c = is_int(cap_val).ok_or_else(|| "cap out of range".to_string())?;
        if c < genesis_supply || c > MAX_SAFE_INT {
            return Err("cap out of range".into());
        }
        cap = Some(c);
    }
    let initial = obj
        .get("initial")
        .ok_or_else(|| "initial out of range".to_string())?;
    let initial = is_int(initial).ok_or_else(|| "initial out of range".to_string())?;
    if !(0..=MAX_SAFE_INT).contains(&initial) {
        return Err("initial out of range".into());
    }
    let mut normalized: BTreeMap<String, JsonValue> = BTreeMap::new();
    normalized.insert("kind".into(), JsonValue::String(kind.to_owned()));
    normalized.insert("initial".into(), JsonValue::Number(initial));
    if let Some(c) = cap {
        normalized.insert("cap".into(), JsonValue::Number(c));
    }
    match kind {
        "halving" => {
            let interval = obj
                .get("interval")
                .ok_or_else(|| "interval must be >= 1".to_string())?;
            let interval = is_int(interval).ok_or_else(|| "interval must be >= 1".to_string())?;
            if interval < 1 {
                return Err("interval must be >= 1".into());
            }
            normalized.insert("interval".into(), JsonValue::Number(interval));
        }
        "tail" => {
            let interval = obj
                .get("interval")
                .ok_or_else(|| "interval must be >= 1".to_string())?;
            let interval = is_int(interval).ok_or_else(|| "interval must be >= 1".to_string())?;
            if interval < 1 {
                return Err("interval must be >= 1".into());
            }
            let tail = obj
                .get("tail")
                .ok_or_else(|| "tail must be >= 0".to_string())?;
            let tail = is_int(tail).ok_or_else(|| "tail must be >= 0".to_string())?;
            if tail < 0 {
                return Err("tail must be >= 0".into());
            }
            normalized.insert("interval".into(), JsonValue::Number(interval));
            normalized.insert("tail".into(), JsonValue::Number(tail));
        }
        "linear" => {
            let decay = obj
                .get("decay")
                .ok_or_else(|| "decay must be >= 0".to_string())?;
            let decay = is_int(decay).ok_or_else(|| "decay must be >= 0".to_string())?;
            if decay < 0 {
                return Err("decay must be >= 0".into());
            }
            normalized.insert("decay".into(), JsonValue::Number(decay));
            if let Some(floor_val) = obj.get("floor") {
                let floor = is_int(floor_val).ok_or_else(|| "floor must be >= 0".to_string())?;
                if floor < 0 {
                    return Err("floor must be >= 0".into());
                }
                normalized.insert("floor".into(), JsonValue::Number(floor));
            }
        }
        "geometric" => {
            let decay_bps = obj
                .get("decay_bps")
                .ok_or_else(|| "decay_bps out of range".to_string())?;
            let decay_bps =
                is_int(decay_bps).ok_or_else(|| "decay_bps out of range".to_string())?;
            if !(0..=9999).contains(&decay_bps) {
                return Err("decay_bps out of range".into());
            }
            normalized.insert("decay_bps".into(), JsonValue::Number(decay_bps));
            if let Some(floor_val) = obj.get("floor") {
                let floor = is_int(floor_val).ok_or_else(|| "floor must be >= 0".to_string())?;
                if floor < 0 {
                    return Err("floor must be >= 0".into());
                }
                normalized.insert("floor".into(), JsonValue::Number(floor));
            }
        }
        "fixed" => {}
        _ => return Err("unknown reward schedule kind".into()),
    }
    let sched = RewardSchedule { normalized, cap };
    if sched.raw(1)? > MAX_SAFE_INT {
        return Err("schedule overflow".into());
    }
    Ok(sched)
}

pub fn parse_reward_schedule(
    value: &JsonValue,
    genesis_supply: i64,
) -> Result<RewardSchedule, String> {
    if let Some(name) = value.as_str() {
        let named =
            named_schedule(name).ok_or_else(|| "unknown reward schedule name".to_string())?;
        return normalize_object(&named, genesis_supply);
    }
    if let Some(map) = value.as_object() {
        return normalize_object(map, genesis_supply);
    }
    Err("reward_schedule must be an object or name".into())
}
