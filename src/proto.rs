//! Packet builders / parsers for the DrunkDeer legacy protocol. See PROTOCOL.md.

use crate::hid::{Device, PAYLOAD};
use serde_json::{json, Value};
use std::io;
use std::time::Duration;

pub const SLOTS: usize = 126;
pub const CHUNKS: u8 = 14;
pub const LAYERS: [(&str, u8); 3] = [("keyCodeDefault", 1), ("keyCodeFn1", 2), ("keyCodeFn2", 3)];
pub const CMD_FN: u8 = 255;

const ACK_TIMEOUT: Duration = Duration::from_millis(400);

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Slot {
    pub cmd: u8,
    pub ty: u8,
    pub code: u8,
    /// Extension (not in official exports): modifier mask combined with a type-0 key.
    pub mods: u8,
    /// LW/RDT membership (keyType 4): [rtpNumber, groupNumber, posInGroup, rtMode].
    pub rtp: Option<[u8; 4]>,
}

impl Slot {
    pub fn from_json(v: &Value) -> Slot {
        let g = |k: &str| v.get(k).and_then(Value::as_u64).unwrap_or(0).min(255) as u8;
        Slot { cmd: g("keyCmd"), ty: g("keyType"), code: g("keyCode"), mods: g("modMask"), rtp: None }
    }

    /// 6-byte wire encoding (without the leading index byte handled by caller).
    fn encode(&self, idx: u8, out: &mut [u8]) {
        if let Some(r) = self.rtp {
            out[0] = idx;
            out[1] = 0xF8;
            out[2..6].copy_from_slice(&r);
            return;
        }
        if self.cmd == 0 {
            return; // zeros = firmware default for this position
        }
        out[0] = idx;
        out[1] = self.cmd;
        match self.ty {
            0 => {
                out[2] = self.mods;
                out[3] = self.code;
            }
            1 | 2 => out[2] = self.code,
            _ => {}
        }
    }
}

pub fn remap_packet(layer: &[Slot], chunk: u8, layer_id: u8) -> [u8; PAYLOAD] {
    let mut a = [0u8; PAYLOAD];
    a[..6].copy_from_slice(&[0xA0, 0x02, 0x04, chunk, CHUNKS, layer_id]);
    let base = (chunk as usize - 1) * 9;
    for i in 0..9 {
        let idx = base + i;
        if idx >= SLOTS {
            break;
        }
        let off = 6 + i * 6;
        layer[idx].encode(idx as u8, &mut a[off..off + 6]);
    }
    a[60] = 0xA5;
    a
}

pub fn layer_from_json(arr: Option<&Value>) -> Vec<Slot> {
    let mut out = vec![Slot::default(); SLOTS];
    if let Some(Value::Array(items)) = arr {
        for (i, it) in items.iter().enumerate().take(SLOTS) {
            let idx = it.get("keyIndex").and_then(Value::as_u64).map(|x| x as usize).unwrap_or(i);
            if idx < SLOTS {
                out[idx] = Slot::from_json(it);
            }
        }
    }
    out
}

pub fn identity(dev: &mut Device) -> io::Result<Value> {
    let mut req = [0u8; PAYLOAD];
    req[0] = 0xA0;
    req[1] = 0x02;
    let r = dev
        .transact(&req, ACK_TIMEOUT, |d| d.len() > 20 && d[0] == 0xA0 && d[1] == 0x02 && d[2] == 0)?
        .ok_or_else(|| io::Error::new(io::ErrorKind::TimedOut, "no identity response"))?;
    let model = match (r[4], r[5], r[6]) {
        (11, 1, 1) | (11, 4, 1) => "A75",
        (11, 4, 2) => "A75 ISO",
        (11, 4, 3) => "A75 Pro",
        (11, 4, 4) => "A75 Ultra",
        _ => "unknown",
    };
    let fw: u32 = format!("{}{}", r[8], r[7]).parse().unwrap_or(0);
    Ok(json!({
        "model": model,
        "modelBytes": [r[4], r[5], r[6]],
        "firmware": format!("0.{}{}", r[8], r[7]),
        "firmwareNum": fw,
        "turbo": r[15] != 0,
        "rapidTrigger": r[16] != 0,
        "rdt": r[18] != 0,
        "lw": r[19] != 0,
        "supported": model == "A75",
    }))
}

// ---------------- performance (fw >= 0.35 "high precision" path) ----------------
// Values are bytes in 0.01 mm. Official driver caps everything at 2.00 mm on this path.
pub const ACT_MIN: f64 = 0.20;
pub const RT_MIN: f64 = 0.01;
pub const TRAVEL_MAX: f64 = 2.00;

fn mm_byte(v: Option<&Value>, lo: f64, default: f64) -> u8 {
    let mm = v.and_then(Value::as_f64).unwrap_or(default);
    (mm.clamp(lo, TRAVEL_MAX) * 100.0).round() as u8
}

/// sub: 1 = actuation, 4 = RT downstroke, 5 = RT upstroke. row 0,1: 59 slots; row 2: 8 slots.
pub fn perf_packet(sub: u8, row: u8, vals: &[u8; SLOTS]) -> [u8; PAYLOAD] {
    let mut a = [0u8; PAYLOAD];
    a[..4].copy_from_slice(&[0xB6, sub, 0, row]);
    let (base, n) = if row < 2 { (row as usize * 59, 59) } else { (118, 8) };
    a[4..4 + n].copy_from_slice(&vals[base..base + n]);
    a
}

pub fn common_packet(turbo: bool, rt: bool, lw: bool, rdt: bool) -> [u8; PAYLOAD] {
    let mut a = [0u8; PAYLOAD];
    a[..11].copy_from_slice(&[0xB5, 0, 0x1E, 1, 0, 0, 1, turbo as u8, rt as u8, 0, (lw as u8) | ((rdt as u8) << 1)]);
    a
}

fn perf_array(p: &Value, key: &str, lo: f64, default: f64) -> [u8; SLOTS] {
    let arr = p.get(key).and_then(Value::as_array);
    let mut out = [0u8; SLOTS];
    for (i, o) in out.iter_mut().enumerate() {
        *o = mm_byte(arr.and_then(|a| a.get(i)), lo, default);
    }
    out
}

struct Tx<'a> {
    dev: &'a mut Device,
    acked: usize,
    total: usize,
    missing: Vec<String>,
}

impl Tx<'_> {
    fn send(&mut self, pkt: &[u8; PAYLOAD], label: impl Into<String>, is_ack: impl Fn(&[u8]) -> bool) -> io::Result<()> {
        self.total += 1;
        let ok = self.dev.transact(pkt, ACK_TIMEOUT, &is_ack)?.is_some()
            || self.dev.transact(pkt, ACK_TIMEOUT, &is_ack)?.is_some();
        if ok { self.acked += 1 } else { self.missing.push(label.into()) }
        Ok(())
    }
}

fn first_is(b: u8) -> impl Fn(&[u8]) -> bool {
    move |d: &[u8]| d.first() == Some(&b)
}

// ---------------- LW (Last Win / SOCD) and RDT (Release Dual-Trigger) ----------------
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum SocdMode { Off, Lw, Rdt }

pub struct Socd {
    pub mode: SocdMode,
    pub pairs: Vec<(usize, usize)>,
}

pub fn parse_socd(profile: &Value) -> Option<Socd> {
    let s = profile.get("socd")?;
    let mode = match s.get("mode").and_then(Value::as_str).unwrap_or("off") {
        "lw" => SocdMode::Lw,
        "rdt" => SocdMode::Rdt,
        _ => SocdMode::Off,
    };
    let key = match mode { SocdMode::Lw => "lw", SocdMode::Rdt => "rdt", SocdMode::Off => "" };
    let pairs = s
        .get(key)
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(|p| {
                    let x = p.get(0)?.as_u64()? as usize;
                    let y = p.get(1)?.as_u64()? as usize;
                    (x < SLOTS && y < SLOTS && x != y).then_some((x, y))
                })
                .collect()
        })
        .unwrap_or_default();
    Some(Socd { mode, pairs })
}

/// Mark Default-layer slots for LW/RDT; returns RDT rtp list (rtpNumber, trigger HID usage).
pub fn apply_socd_slots(default: &mut [Slot], socd: &Socd) -> Vec<(u8, u8)> {
    let mut rtps = vec![];
    match socd.mode {
        SocdMode::Off => {}
        SocdMode::Lw => {
            for (g, &(a, b)) in socd.pairs.iter().enumerate() {
                default[a].rtp = Some([0, g as u8, 0, 1]);
                default[b].rtp = Some([0, g as u8, 1, 1]);
            }
        }
        SocdMode::Rdt => {
            let mut by_trigger: Vec<(usize, u8, u8)> = vec![]; // (trigger slot, rtpNumber, group)
            for &(main, trig) in &socd.pairs {
                let (n, g) = match by_trigger.iter().find(|t| t.0 == trig) {
                    Some(t) => (t.1, t.2),
                    None => {
                        let n = by_trigger.len() as u8 + 1;
                        let g = by_trigger.len() as u8;
                        by_trigger.push((trig, n, g));
                        let t = default[trig];
                        let code = if t.cmd == 252 && t.ty == 0 { t.code } else { 0 };
                        rtps.push((n, code));
                        (n, g)
                    }
                };
                default[main].rtp = Some([n, g, 0, 1]);
            }
        }
    }
    rtps
}

pub fn rtp_packets(n: u8, code: u8) -> ([u8; PAYLOAD], [u8; PAYLOAD]) {
    let mut a = [0u8; PAYLOAD];
    a[..5].copy_from_slice(&[0xA7, n, 0, 0x2B, 1]);
    let mut b = [0u8; PAYLOAD];
    b[..7].copy_from_slice(&[0xA8, n, 1, 1, 1, 0x26, 1]);
    b[37..44].copy_from_slice(&[2, code, 1, 0, 0x6D, 3, code]);
    (a, b)
}

/// Write a profile: 3 keymap layers (+ LW/RDT slots), RDT actions, analog settings, mode switches.
pub fn apply_profile(dev: &mut Device, profile: &Value, force: bool) -> io::Result<Value> {
    let mut layers: Vec<(u8, Vec<Slot>)> =
        LAYERS.iter().map(|(k, id)| (*id, layer_from_json(profile.get(*k)))).collect();

    // Safety: never write a Default layer without any Fn key — you'd lose access to the Fn layers.
    if !force && !layers[0].1.iter().any(|s| s.cmd == CMD_FN) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Default layer has no Fn key; refusing to write (would lock you out of Fn layers)",
        ));
    }

    let socd = parse_socd(profile);
    let perf = profile.get("performance").filter(|p| p.is_object());
    let id = if socd.is_some() || perf.is_some() { Some(identity(dev)?) } else { None };
    let rtps = socd.as_ref().map(|s| apply_socd_slots(&mut layers[0].1, s)).unwrap_or_default();

    let mut tx = Tx { dev, acked: 0, total: 0, missing: vec![] };
    for (lid, slots) in &layers {
        for chunk in 1..=CHUNKS {
            let pkt = remap_packet(slots, chunk, *lid);
            let lid = *lid;
            tx.send(&pkt, format!("layer {lid} chunk {chunk}"), move |d: &[u8]| {
                d.len() > 5 && d[..4] == [0xA0, 0x02, 0x04, chunk] && d[5] == lid
            })?;
        }
    }

    if let Some(s) = &socd {
        if s.mode != SocdMode::Off {
            let mut clear = [0u8; PAYLOAD];
            clear[..3].copy_from_slice(&[0xAA, 0, 1]);
            tx.send(&clear, "AA clear", first_is(0xAA))?;
            for &(n, code) in &rtps {
                let (a, b) = rtp_packets(n, code);
                tx.send(&a, format!("A7 {n}"), first_is(0xA7))?;
                tx.send(&b, format!("A8 {n}"), first_is(0xA8))?;
            }
        }
    }

    if let Some(perf) = perf {
        let act = perf_array(perf, "actuation", ACT_MIN, 2.0);
        let down = perf_array(perf, "down", RT_MIN, 0.15);
        let up = perf_array(perf, "up", RT_MIN, 0.15);
        for (sub, vals) in [(1u8, &act), (4, &down), (5, &up)] {
            for row in 0..3u8 {
                tx.send(&perf_packet(sub, row, vals), format!("B6 {sub:02x} row {row}"), first_is(0xB6))?;
            }
        }
    }

    if let Some(id) = id {
        let b = |k: &str| id[k].as_bool().unwrap_or(false);
        let pf = |k: &str, d: bool| perf.and_then(|p| p.get(k)).and_then(Value::as_bool).unwrap_or(d);
        let (mut turbo, mut rt) = (pf("turbo", b("turbo")), pf("rapidTrigger", b("rapidTrigger")));
        let (lw, rdt) = match &socd {
            Some(s) => (s.mode == SocdMode::Lw, s.mode == SocdMode::Rdt),
            None => (b("lw"), b("rdt")),
        };
        if lw || rdt {
            rt = true; // LW/RDT only work with Rapid Trigger on, and not with turbo
            turbo = false;
        }
        tx.send(&common_packet(turbo, rt, lw, rdt), "B5 common", first_is(0xB5))?;
    }

    Ok(json!({ "acked": tx.acked, "total": tx.total, "missing": tx.missing }))
}
