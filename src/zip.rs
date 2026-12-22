//! Finds which parts of a remote ZIP are already inside an older local one.
//!
//! A ZIP ends with a directory listing every member's CRC-32, sizes and
//! offset. Reading only that is enough to line the two archives up. Member data
//! is copied from the old file; local headers are rebuilt from the old header
//! plus the new directory entry. None of this is trusted: the caller accepts
//! the result only if the whole file matches its published SHA-256.
use crate::util::{Ranges, read_at};
use std::{collections::HashMap, fs::File, io};

/// A copy shorter than this, with network on both sides, costs more than it saves.
const WORTH: u64 = 64 << 10;

#[derive(Debug, Clone, PartialEq)]
pub struct Member {
    at: u64,
    /// Bytes from this local header to the next one (or to the directory).
    span: u64,
    version: [u8; 2],
    flags: [u8; 2],
    time: [u8; 4],
    method: [u8; 2],
    crc: u32,
    packed: u32,
    size: u32,
    name: Vec<u8>,
}

pub enum Piece {
    Copy { from: u64, to: u64, len: u64 },
    Bytes { to: u64, data: Vec<u8> },
}

fn u16at(b: &[u8], i: usize) -> usize {
    u16::from_le_bytes([b[i], b[i + 1]]) as usize
}
fn u32at(b: &[u8], i: usize) -> u32 {
    u32::from_le_bytes(b[i..i + 4].try_into().unwrap())
}

pub const TAIL: u64 = 22 + 65535;

/// Directory (offset, length) from the last bytes of the archive. ZIP64 is not handled.
pub fn locate(tail: &[u8], size: u64) -> Option<(u64, u64)> {
    let start = size - tail.len() as u64;
    (0..=tail.len().checked_sub(22)?).rev().find_map(|i| {
        if tail[i..i + 4] != *b"PK\x05\x06" || i + 22 + u16at(tail, i + 20) != tail.len() {
            return None;
        }
        let (len, at) = (u32at(tail, i + 12), u32at(tail, i + 16));
        (at != u32::MAX && at as u64 + len as u64 <= start + i as u64).then_some((at as u64, len as u64))
    })
}

pub fn parse(dir: &[u8], dir_at: u64) -> Option<Vec<Member>> {
    let (mut o, mut all) = (0, vec![]);
    while o < dir.len() {
        let h = dir.get(o..o + 46)?;
        if h[..4] != *b"PK\x01\x02" {
            break; // digital signature or ZIP64 trailer
        }
        let (n, e, c) = (u16at(h, 28), u16at(h, 30), u16at(h, 32));
        let m = Member {
            at: u32at(h, 42) as u64,
            span: 0,
            version: [h[6], h[7]],
            flags: [h[8], h[9]],
            method: [h[10], h[11]],
            time: h[12..16].try_into().unwrap(),
            crc: u32at(h, 16),
            packed: u32at(h, 20),
            size: u32at(h, 24),
            name: dir.get(o + 46..o + 46 + n)?.to_vec(),
        };
        if m.at as u32 == u32::MAX || m.packed == u32::MAX || m.size == u32::MAX || m.at >= dir_at {
            return None;
        }
        all.push(m);
        o += 46 + n + e + c;
    }
    all.sort_by_key(|m| m.at);
    for i in 0..all.len() {
        let next = all.get(i + 1).map_or(dir_at, |m| m.at);
        all[i].span = next - all[i].at;
        if all[i].span < 30 + all[i].packed as u64 {
            return None;
        }
    }
    Some(all)
}

pub fn read_local(f: &File) -> io::Result<Option<Vec<Member>>> {
    let size = f.metadata()?.len();
    let len = size.min(TAIL);
    let mut tail = vec![0; len as usize];
    read_at(f, &mut tail, size - len)?;
    let Some((at, len)) = locate(&tail, size) else { return Ok(None) };
    let mut dir = vec![0; len as usize];
    read_at(f, &mut dir, at)?;
    Ok(parse(&dir, at))
}

/// Plan how to build `new` from `old_file`. Pieces come back in file order.
pub fn plan(old_file: &File, old: &[Member], new: &[Member]) -> Vec<Piece> {
    let key = |m: &Member| (m.method, m.crc, m.packed, m.size);
    let mut by_name = HashMap::new();
    let mut by_data = HashMap::new();
    for m in old {
        by_name.insert((&m.name, key(m)), m);
        by_data.insert(key(m), m);
    }
    let mut out = vec![];
    for n in new {
        let Some(o) = by_name.get(&(&n.name, key(n))).or_else(|| by_data.get(&key(n))) else { continue };
        // Everything but the name must have the same length, or the hidden parts
        // of the new local header differ from the old one in unknown ways.
        let rest = |m: &Member| m.span.checked_sub(m.name.len() as u64);
        if rest(o) != rest(n) {
            continue;
        }
        let mut head = vec![0; 30];
        if read_at(old_file, &mut head, o.at).is_err() || head[..4] != *b"PK\x03\x04" {
            continue;
        }
        let (name, extra) = (u16at(&head, 26), u16at(&head, 28));
        let body = 30 + name as u64 + extra as u64;
        if name != o.name.len() || body + o.packed as u64 > o.span {
            continue;
        }
        let mut tail = vec![0; extra];
        if read_at(old_file, &mut tail, o.at + 30 + name as u64).is_err() {
            continue;
        }
        head[4..6].copy_from_slice(&n.version);
        head[6..8].copy_from_slice(&n.flags);
        head[10..14].copy_from_slice(&n.time);
        head[26..28].copy_from_slice(&(n.name.len() as u16).to_le_bytes());
        head.extend(&n.name);
        head.extend(tail);
        let to = n.at + head.len() as u64;
        out.push(Piece::Bytes { to: n.at, data: head });
        out.push(Piece::Copy { from: o.at + body, to, len: o.span - body });
    }
    // Drop isolated crumbs: each gap they create is another request.
    let mut runs = Ranges::default();
    for p in &out {
        let (a, b) = p.range();
        runs.add(a, b);
    }
    runs.0.retain(|r| r.1 - r.0 >= WORTH);
    out.retain(|p| {
        let (a, b) = p.range();
        runs.gaps_in(a, b).is_empty()
    });
    out
}

impl Piece {
    pub fn range(&self) -> (u64, u64) {
        match self {
            Piece::Copy { to, len, .. } => (*to, to + len),
            Piece::Bytes { to, data } => (*to, to + data.len() as u64),
        }
    }
}
