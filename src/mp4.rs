//! Joins picture and sound that a site keeps apart, without any other program.
//!
//! Such files are lists of short fragments with an index in front. From both indexes follows
//! where every fragment will be in one common file, before any of it is here. So both can be
//! written straight into it, in any order, and it can be watched while it grows. When all is
//! here, `finish` makes the ordinary kind of MP4 of it, which every program and phone opens.
use crate::util::{read_at, write_at};
use std::{fs::File, io::{BufWriter, Write}};

type Io<T> = std::io::Result<T>;

fn n32(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_be_bytes(b.get(at..at + 4)?.try_into().ok()?))
}
fn n64(b: &[u8], at: usize) -> Option<u64> {
    Some(u64::from_be_bytes(b.get(at..at + 8)?.try_into().ok()?))
}

/// The boxes in `b`: (type, content, where the box begins).
fn boxes(b: &[u8]) -> Vec<([u8; 4], &[u8], usize)> {
    let (mut at, mut out) = (0, vec![]);
    while let (Some(n), Some(kind)) = (n32(b, at), b.get(at + 4..at + 8)) {
        let n = if n == 0 { b.len() - at } else { n as usize };
        let Some(inside) = b.get(at + 8..at.saturating_add(n)).filter(|_| n >= 8) else { break };
        out.push((kind.try_into().unwrap(), inside, at));
        at += n;
    }
    out
}
fn find<'a>(b: &'a [u8], path: &[&[u8; 4]]) -> Option<&'a [u8]> {
    path.iter().try_fold(b, |b, k| boxes(b).into_iter().find(|x| x.0 == **k).map(|x| x.1))
}
fn wrap(kind: &[u8; 4], parts: &[&[u8]]) -> Vec<u8> {
    let mut v = (8 + parts.iter().map(|p| p.len() as u32).sum::<u32>()).to_be_bytes().to_vec();
    v.extend(kind);
    parts.iter().for_each(|p| v.extend(*p));
    v
}

/// The exact name of the most common codec for pictures, from the file itself.
fn codec(moov: &[u8]) -> Option<String> {
    let all = find(moov, &[b"trak", b"mdia", b"minf", b"stbl", b"stsd"])?;
    let (kind, inside, _) = boxes(all.get(8..)?).into_iter().next()?;
    let c = find(inside.get(78..).filter(|_| matches!(&kind, b"avc1" | b"avc3"))?, &[b"avcC"])?;
    Some(format!("{}.{:02x}{:02x}{:02x}", String::from_utf8_lossy(&kind), c.get(1)?, c.get(2)?, c.get(3)?))
}

/// One of the files, as far as its index tells.
#[derive(Debug, Clone)]
pub struct Track {
    moov: Vec<u8>,
    scale: u32,
    first: u64,
    /// (where, how long, seconds as units of `scale`)
    parts: Vec<(u64, u32, u32)>,
}

pub enum Head {
    Fine(Track),
    /// Ask again with this much of the beginning.
    More(u64),
    /// Not this kind of file.
    Other,
}

/// Reads the beginning of a file that is `size` long.
pub fn head(b: &[u8], size: u64) -> Head {
    let (mut at, mut moov) = (0usize, None);
    loop {
        let Some((n, kind)) = n32(b, at).zip(b.get(at + 4..at + 8)) else { return if (at as u64) < size && moov.is_some() { Head::More(at as u64 + (64 << 10)) } else { Head::Other } };
        let end = at.saturating_add(n as usize);
        if n < 8 || !matches!(kind, b"ftyp" | b"styp" | b"moov" | b"sidx" | b"free" | b"skip" | b"emsg" | b"uuid") {
            return Head::Other;
        }
        let Some(inside) = b.get(at + 8..end) else { return if end as u64 >= size || end > 16 << 20 { Head::Other } else { Head::More(end as u64) } };
        match kind {
            b"moov" => moov = Some(inside.to_vec()),
            b"sidx" => return moov.and_then(|m| index(inside, end as u64, size, m)).map_or(Head::Other, Head::Fine),
            _ => {}
        }
        at = end;
    }
}

fn index(b: &[u8], end: u64, size: u64, moov: Vec<u8>) -> Option<Track> {
    let scale = n32(b, 8).filter(|s| *s > 0)?;
    let (first, skip, mut at) = if b[0] == 0 { (n32(b, 12)? as u64, n32(b, 16)? as u64, 20) } else { (n64(b, 12)?, n64(b, 20)?, 28) };
    let count = u16::from_be_bytes(b.get(at + 2..at + 4)?.try_into().ok()?);
    at += 4;
    let (mut pos, mut parts) = (end.checked_add(skip)?, vec![]);
    for _ in 0..count {
        let (n, long) = (n32(b, at)?, n32(b, at + 4)?);
        if n >> 31 == 1 || n < 8 {
            return None; // an index of indexes
        }
        parts.push((pos, n, long));
        pos += n as u64;
        at += 12;
    }
    let one = boxes(&moov).iter().filter(|x| &x.0 == b"trak").count() == 1;
    // Some have a little more behind the last fragment. Nobody needs it.
    (pos <= size && size - pos < 1 << 20 && one && !parts.is_empty()).then_some(Track { moov, scale, first, parts })
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Chunk {
    pub at: u64,
    pub track: usize,
    pub from: u64,
    pub len: u64,
}

/// The common file: what begins it, and where every fragment goes.
#[derive(Debug)]
pub struct Plan {
    pub head: Vec<u8>,
    pub chunks: Vec<Chunk>,
    pub size: u64,
    tracks: Vec<Track>,
}

/// What people want to know about it later.
#[derive(Default)]
pub struct Tags {
    pub title: String,
    pub artist: String,
    pub date: String,
    pub from: String,
    /// A JPEG.
    pub cover: Vec<u8>,
    /// (seconds, name)
    pub chapters: Vec<(f64, String)>,
}

/// The track box with another number, and its length in the units of the whole film.
fn trak(t: &Track, id: u32, scale: u32, stbl: Option<&[u8]>) -> Option<Vec<u8>> {
    fn walk(b: &[u8], id: u32, long: u64, stbl: Option<&[u8]>, media: u64) -> Vec<u8> {
        boxes(b).into_iter().flat_map(|(k, v, _)| match &k {
            b"tkhd" => {
                let (mut v, wide) = (v.to_vec(), v.first() == Some(&1));
                let at = if wide { 20 } else { 12 };
                if v.len() >= at + 20 {
                    v[at..at + 4].copy_from_slice(&id.to_be_bytes());
                    if wide { v[at + 8..at + 16].copy_from_slice(&long.to_be_bytes()) } else { v[at + 8..at + 12].copy_from_slice(&(long.min(u32::MAX as u64) as u32).to_be_bytes()) }
                }
                wrap(&k, &[&v])
            }
            b"mdhd" if stbl.is_some() && v.first() == Some(&0) && v.len() >= 20 => {
                let mut v = v.to_vec();
                v[16..20].copy_from_slice(&(media.min(u32::MAX as u64) as u32).to_be_bytes());
                wrap(&k, &[&v])
            }
            b"mdia" | b"minf" => wrap(&k, &[&walk(v, id, long, stbl, media)]),
            b"stbl" if stbl.is_some() => wrap(&k, &[stbl.unwrap()]),
            _ => wrap(&k, &[v]),
        }).collect()
    }
    let all: u64 = t.parts.iter().map(|p| p.2 as u64).sum();
    let inner = find(&t.moov, &[b"trak"])?;
    let media = find(inner, &[b"mdia", b"mdhd"]).and_then(|m| if m[0] == 0 { n32(m, 12) } else { n32(m, 20) })?;
    let of = |scale: u32| (all as f64 / t.scale as f64 * scale as f64) as u64;
    Some(wrap(b"trak", &[&walk(inner, id, of(scale), stbl, of(media))]))
}

/// The film's own header with its length filled in, and the number of tracks.
fn mvhd(tracks: &[Track]) -> Option<(Vec<u8>, u32)> {
    let mut m = find(&tracks[0].moov, &[b"mvhd"])?.to_vec();
    let at = if m[0] == 0 { 12 } else { 20 };
    let scale = n32(&m, at).filter(|s| *s > 0)?;
    let long = tracks.iter().map(|t| t.parts.iter().map(|p| p.2 as u64).sum::<u64>() as f64 / t.scale as f64).fold(0., f64::max) * scale as f64;
    if m[0] == 0 { m.get_mut(16..20)?.copy_from_slice(&(long as u32).to_be_bytes()) } else { m.get_mut(24..32)?.copy_from_slice(&(long as u64).to_be_bytes()) }
    let n = m.len();
    m[n - 4..].copy_from_slice(&(tracks.len() as u32 + 1).to_be_bytes());
    Some((wrap(b"mvhd", &[&m]), scale))
}

/// The first of `tracks` is the picture, if there is one.
pub fn plan(tracks: Vec<Track>) -> Option<Plan> {
    let (film, scale) = mvhd(&tracks)?;
    let mut moov = film;
    let mut defaults = vec![];
    for (n, t) in tracks.iter().enumerate() {
        moov.extend(trak(t, n as u32 + 1, scale, None)?);
        let mut x = find(&t.moov, &[b"mvex", b"trex"])?.to_vec();
        x.get_mut(4..8)?.copy_from_slice(&(n as u32 + 1).to_be_bytes());
        defaults.extend(wrap(b"trex", &[&x]));
    }
    moov.extend(wrap(b"mvex", &[&defaults]));
    let mut head = wrap(b"ftyp", &[b"isom\0\0\x02\0isomiso2iso6mp41"]);
    head.extend(wrap(b"moov", &[&moov]));
    // The sound goes behind the picture it begins with.
    let lead = &tracks[0];
    let (mut chunks, mut time, mut next) = (vec![], lead.first as f64, vec![0; tracks.len()]);
    // For every track the same stretches of the file, each with its own times. A player that
    // finds an index for the picture only looks for the sound by reading everything in between.
    let mut lists = vec![vec![]; tracks.len()];
    let mut at = 0;
    for (n, p) in lead.parts.iter().enumerate() {
        let begun = at;
        chunks.push(Chunk { at, track: 0, from: p.0, len: p.1 as u64 });
        at += p.1 as u64;
        time += p.2 as f64;
        let mut long = vec![p.2; tracks.len()];
        for (k, t) in tracks.iter().enumerate().skip(1) {
            let mut when = t.first as f64 + t.parts[..next[k]].iter().map(|p| p.2 as f64).sum::<f64>();
            long[k] = 0;
            while let Some(p) = t.parts.get(next[k]).filter(|_| n + 1 == lead.parts.len() || when / (t.scale as f64) < time / lead.scale as f64) {
                chunks.push(Chunk { at, track: k, from: p.0, len: p.1 as u64 });
                at += p.1 as u64;
                when += p.2 as f64;
                long[k] += p.2;
                next[k] += 1;
            }
        }
        if at - begun >= 1 << 31 {
            return None;
        }
        for (l, long) in lists.iter_mut().zip(long) {
            l.extend([(at - begun) as u32, long, 0x9000_0000].map(u32::to_be_bytes).concat());
        }
    }
    let each = 40 + lists[0].len();
    for (k, (t, list)) in tracks.iter().zip(&lists).enumerate() {
        let mut x = vec![1, 0, 0, 0];
        x.extend((k as u32 + 1).to_be_bytes());
        x.extend(t.scale.to_be_bytes());
        x.extend(t.first.to_be_bytes());
        x.extend((((tracks.len() - 1 - k) * each) as u64).to_be_bytes()); // the other indexes lie in between
        x.extend([0; 2]);
        x.extend((lead.parts.len() as u16).to_be_bytes());
        x.extend(list);
        head.extend(wrap(b"sidx", &[&x]));
    }
    chunks.iter_mut().for_each(|c| c.at += head.len() as u64);
    Some(Plan { size: head.len() as u64 + at, head, chunks, tracks })
}

impl Plan {
    /// Writes what came for `track` at `pos` of its own file to where it belongs.
    pub fn write(&self, file: &File, track: usize, mut buf: &[u8], mut pos: u64) -> Io<()> {
        let begin = pos;
        let mut mine = self.chunks.iter().filter(|c| c.track == track && c.from + c.len > begin);
        while !buf.is_empty() {
            let Some(c) = mine.next() else { return Ok(()) };
            if pos < c.from {
                let skip = (c.from - pos).min(buf.len() as u64);
                buf = &buf[skip as usize..];
                pos += skip;
            }
            let n = (c.from + c.len - pos).min(buf.len() as u64) as usize;
            write_at(file, &buf[..n], c.at + pos - c.from)?;
            buf = &buf[n..];
            pos += n as u64;
        }
        Ok(())
    }
    /// The chunk that holds this byte of the common file.
    pub fn chunk(&self, at: u64) -> usize {
        self.chunks.partition_point(|c| c.at + c.len <= at)
    }
    /// For the player of our own page, which gives picture and sound to the browser one by one, as
    /// the pages of video sites do. Browsers get lost when they jump in the common file: the
    /// library in them (FFmpeg) reads a fragment only once, and forgets the sound in it.
    /// `kinds`: what yt-dlp calls each codec.
    pub fn pieces(&self, kinds: &[&str]) -> Option<serde_json::Value> {
        let (film, scale) = mvhd(&self.tracks)?;
        let all = self.tracks.iter().enumerate().map(|(k, t)| {
            let video = find(&t.moov, &[b"trak", b"mdia", b"minf", b"vmhd"]).is_some();
            let mut x = find(&t.moov, &[b"mvex", b"trex"])?.to_vec();
            x.get_mut(4..8)?.copy_from_slice(&(k as u32 + 1).to_be_bytes());
            let moov = wrap(b"moov", &[&film, &trak(t, k as u32 + 1, scale, None)?, &wrap(b"mvex", &[&wrap(b"trex", &[&x])])]);
            let init = [wrap(b"ftyp", &[b"isom\0\0\x02\0isomiso2iso6mp41"]), moov].concat();
            let codec = codec(&t.moov).or_else(|| kinds.get(k).filter(|c| c.contains('.')).map(|c| c.to_string()))?;
            let mut time = t.first as f64 / t.scale as f64;
            let parts: Vec<_> = self.chunks.iter().filter(|c| c.track == k).zip(&t.parts).map(|(c, p)| {
                let begin = time;
                time += p.2 as f64 / t.scale as f64;
                serde_json::json!([c.at, c.len, (begin * 1000.).round() as u64, (time * 1000.).round() as u64])
            }).collect();
            Some(serde_json::json!({"mime": format!("{}/mp4; codecs=\"{codec}\"", if video { "video" } else { "audio" }), "init": crate::util::base64(&init), "parts": parts}))
        }).collect::<Option<Vec<_>>>()?;
        Some(all.into())
    }

    /// Every file calls its only track number one. In the common file each needs its own number.
    pub fn number(&self, file: &File, c: &Chunk) -> Io<()> {
        let mut b = vec![0; c.len.min(4096) as usize];
        read_at(file, &mut b, c.at)?;
        // Inside moof and traf, behind the first field of tfhd.
        let place = boxes_at(&b, 0, b"moof").and_then(|m| boxes_at(&b, m + 8, b"traf")).and_then(|t| boxes_at(&b, t + 8, b"tfhd"));
        match place {
            Some(p) => write_at(file, &(c.track as u32 + 1).to_be_bytes(), c.at + p as u64 + 12),
            None => Err(std::io::ErrorKind::InvalidData.into()),
        }
    }

    /// The ordinary file, with one table for everything in front.
    pub fn finish(&self, from: &File, to: &File, tags: &Tags) -> Io<()> {
        let bad = || std::io::Error::from(std::io::ErrorKind::InvalidData);
        let mut all: Vec<Table> = self.tracks.iter().map(|_| Table::default()).collect();
        let mut runs: Vec<(u64, u64)> = vec![]; // where in `from`, and how much
        for c in &self.chunks {
            let mut b = vec![0; 8];
            read_at(from, &mut b, c.at)?;
            let mut at = 0;
            // Some fragments have small things in front.
            while &b[4..8] != b"moof" {
                at += n32(&b, 0).filter(|n| *n >= 8).ok_or_else(bad)? as u64;
                if at + 8 > c.len { return Err(bad()) }
                read_at(from, &mut b, c.at + at)?;
            }
            let n = n32(&b, 0).filter(|n| (*n as u64) <= c.len - at).ok_or_else(bad)?;
            let mut b = vec![0; n as usize];
            read_at(from, &mut b, c.at + at)?;
            let base = c.at + at;
            all[c.track].read(b.get(8..).ok_or_else(bad)?, find(&self.tracks[c.track].moov, &[b"mvex", b"trex"]).ok_or_else(bad)?, base, c.at + c.len, &mut runs).ok_or_else(bad)?;
        }
        let data: u64 = runs.iter().map(|r| r.1).sum();
        let (film, scale) = mvhd(&self.tracks).ok_or_else(bad)?;
        let video = find(&self.tracks[0].moov, &[b"trak", b"mdia", b"minf", b"vmhd"]).is_some();
        let front = wrap(b"ftyp", &[if video { b"isom\0\0\x02\0isomiso2mp41" } else { b"M4A \0\0\x02\0isomiso2mp41" }]);
        let more = tags.write();
        let wide = data > 4_000_000_000;
        let make = |shift: u64| -> Option<Vec<u8>> {
            let mut m = film.clone();
            for (n, t) in self.tracks.iter().enumerate() {
                let what = find(&t.moov, &[b"trak", b"mdia", b"minf", b"stbl", b"stsd"])?;
                m.extend(trak(t, n as u32 + 1, scale, Some(&all[n].write(what, shift, wide)))?);
            }
            m.extend(&more);
            Some(wrap(b"moov", &[&m]))
        };
        let size = make(0).ok_or_else(bad)?.len();
        let moov = make((front.len() + size + 16) as u64).ok_or_else(bad)?;
        let mut w = BufWriter::with_capacity(1 << 20, to);
        w.write_all(&front)?;
        w.write_all(&moov)?;
        w.write_all(&1u32.to_be_bytes())?;
        w.write_all(b"mdat")?;
        w.write_all(&(data + 16).to_be_bytes())?;
        let mut buf = vec![0; 1 << 20];
        for (mut at, mut n) in runs {
            while n > 0 {
                let k = n.min(buf.len() as u64) as usize;
                read_at(from, &mut buf[..k], at)?;
                w.write_all(&buf[..k])?;
                (at, n) = (at + k as u64, n - k as u64);
            }
        }
        w.flush()
    }
}

/// Where in `b` the first box of this kind is, looking from `at` over its neighbours.
fn boxes_at(b: &[u8], mut at: usize, kind: &[u8; 4]) -> Option<usize> {
    while b.get(at + 4..at + 8)? != kind {
        at += n32(b, at).filter(|n| *n >= 8)? as usize;
    }
    Some(at)
}

/// Every frame of a track, in order.
#[derive(Default)]
struct Table {
    /// Same values in a row are kept once: (count, value).
    long: Vec<(u32, u32)>,
    shift: Vec<(u32, i32)>,
    sizes: Vec<u32>,
    /// Frames that can be jumped to, from 1. None missing: all of them.
    keys: Vec<u32>,
    /// (where in the new file's data, frames)
    chunks: Vec<(u64, u32)>,
    time: u64,
}

fn count<T: PartialEq>(v: &mut Vec<(u32, T)>, x: T) {
    match v.last_mut() {
        Some(l) if l.1 == x => l.0 += 1,
        _ => v.push((1, x)),
    }
}

impl Table {
    fn read(&mut self, moof: &[u8], usual: &[u8], base: u64, end: u64, runs: &mut Vec<(u64, u64)>) -> Option<()> {
        for (_, t, _) in boxes(moof).into_iter().filter(|x| &x.0 == b"traf") {
            let h = find(t, &[b"tfhd"])?;
            let flags = n32(h, 0)? & 0xff_ffff;
            if flags & 1 != 0 {
                return None; // places counted from the start of a file that is not this one
            }
            let mut at = 8;
            let mut own = |bit: u32, usual: Option<u32>| if flags & bit != 0 { at += 4; n32(h, at - 4) } else { usual };
            own(2, None);
            let (long, size, kind) = (own(8, n32(usual, 12))?, own(16, n32(usual, 16))?, own(32, n32(usual, 20))?);
            if let Some(d) = find(t, &[b"tfdt"]) {
                let when = if *d.first()? == 1 { n64(d, 4)? } else { n32(d, 4)? as u64 };
                // A hole: the frame before it stays that much longer.
                if when > self.time && !self.sizes.is_empty() {
                    let l = self.long.last_mut()?;
                    let gap = (when - self.time) as u32 + l.1;
                    l.0 -= 1;
                    if l.0 == 0 { self.long.pop(); }
                    count(&mut self.long, gap);
                    self.time = when;
                } else if self.sizes.is_empty() {
                    self.time = when;
                }
            }
            let mut pos = base;
            for (_, r, _) in boxes(t).into_iter().filter(|x| &x.0 == b"trun") {
                let (flags, n, mut at) = (n32(r, 0)?, n32(r, 4)?, 8);
                let mut next = |bit: u32| if flags & bit != 0 { at += 4; n32(r, at - 4).map(Some) } else { Some(None) };
                if let Some(d) = next(1)? { pos = base.checked_add_signed(d as i32 as i64)? }
                let first = next(4)?;
                let mut all = 0;
                let data: u64 = runs.iter().map(|r| r.1).sum();
                for i in 0..n {
                    let (l, s, k, c) = (next(0x100)?.unwrap_or(long), next(0x200)?.unwrap_or(size), next(0x400)?.or(first.filter(|_| i == 0)).unwrap_or(kind), next(0x800)?.unwrap_or(0));
                    count(&mut self.long, l);
                    count(&mut self.shift, c as i32);
                    self.sizes.push(s);
                    if k & 0x1_0000 == 0 { self.keys.push(self.sizes.len() as u32) }
                    self.time += l as u64;
                    all += s as u64;
                }
                if pos.checked_add(all)? > end {
                    return None;
                }
                runs.push((pos, all));
                self.chunks.push((data, n));
                pos += all;
            }
        }
        Some(())
    }

    fn write(&self, what: &[u8], shift: u64, wide: bool) -> Vec<u8> {
        let table = |kind: &[u8; 4], version: u32, count: usize, rows: Vec<u8>| wrap(kind, &[&(version << 24).to_be_bytes(), &(count as u32).to_be_bytes(), &rows]);
        let mut b = wrap(b"stsd", &[what]);
        b.extend(table(b"stts", 0, self.long.len(), self.long.iter().flat_map(|x| [x.0.to_be_bytes(), x.1.to_be_bytes()].concat()).collect()));
        if self.shift.iter().any(|s| s.1 != 0) {
            let below = self.shift.iter().any(|s| s.1 < 0) as u32;
            b.extend(table(b"ctts", below, self.shift.len(), self.shift.iter().flat_map(|x| [x.0.to_be_bytes(), x.1.to_be_bytes()].concat()).collect()));
        }
        if self.keys.len() < self.sizes.len() {
            b.extend(table(b"stss", 0, self.keys.len(), self.keys.iter().flat_map(|k| k.to_be_bytes()).collect()));
        }
        let mut rows: Vec<(u32, u32)> = vec![];
        for (n, c) in self.chunks.iter().enumerate() {
            if rows.last().is_none_or(|r| r.1 != c.1) { rows.push((n as u32 + 1, c.1)) }
        }
        b.extend(table(b"stsc", 0, rows.len(), rows.iter().flat_map(|r| [r.0, r.1, 1].map(u32::to_be_bytes).concat()).collect()));
        b.extend(wrap(b"stsz", &[&[0; 8], &(self.sizes.len() as u32).to_be_bytes(), &self.sizes.iter().flat_map(|s| s.to_be_bytes()).collect::<Vec<_>>()]));
        b.extend(if wide { table(b"co64", 0, self.chunks.len(), self.chunks.iter().flat_map(|c| (c.0 + shift).to_be_bytes()).collect()) }
            else { table(b"stco", 0, self.chunks.len(), self.chunks.iter().flat_map(|c| ((c.0 + shift) as u32).to_be_bytes()).collect()) });
        b
    }
}

impl Tags {
    fn write(&self) -> Vec<u8> {
        let one = |kind: &[u8; 4], what: u32, v: &[u8]| if v.is_empty() { vec![] } else { wrap(kind, &[&wrap(b"data", &[&what.to_be_bytes(), &[0; 4], v])]) };
        let list = [one(b"\xa9nam", 1, self.title.as_bytes()), one(b"\xa9ART", 1, self.artist.as_bytes()), one(b"\xa9day", 1, self.date.as_bytes()), one(b"\xa9cmt", 1, self.from.as_bytes()), one(b"covr", 13, &self.cover)].concat();
        let mut all = wrap(b"meta", &[&[0; 4], &wrap(b"hdlr", &[&[0; 8], b"mdirappl", &[0; 9]]), &wrap(b"ilst", &[&list])]);
        if !self.chapters.is_empty() {
            let some = &self.chapters[..self.chapters.len().min(255)];
            let mut v = vec![1, 0, 0, 0, 0, 0, 0, 0, some.len() as u8];
            for (at, name) in some {
                let mut n = name.len().min(255);
                while !name.is_char_boundary(n) { n -= 1 }
                v.extend(((at * 1e7) as u64).to_be_bytes());
                v.push(n as u8);
                v.extend(&name.as_bytes()[..n]);
            }
            all.extend(wrap(b"chpl", &[&v]));
        }
        wrap(b"udta", &[&all])
    }
}
