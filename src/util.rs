//! Small shared helpers.
use aws_lc_rs::digest::{Context, SHA256};
use std::{fs::File, path::Path};

pub type Res<T> = Result<T, Fail>;

/// Exit codes are part of the interface: scripts and agents branch on them.
#[derive(Debug, Clone)]
pub struct Fail {
    pub code: i32,
    pub msg: String,
}

pub const NETWORK: i32 = 1;
pub const USAGE: i32 = 2;
pub const NOT_FOUND: i32 = 3;
pub const CORRUPT: i32 = 4;
pub const DISK: i32 = 5;
pub const PAUSED: i32 = 130;

pub fn fail<T>(code: i32, msg: impl Into<String>) -> Res<T> {
    Err(Fail { code, msg: msg.into() })
}

impl From<std::io::Error> for Fail {
    fn from(e: std::io::Error) -> Self {
        Fail { code: DISK, msg: format!("Cannot use the file: {e}") }
    }
}

/// Sorted, merged, half-open byte ranges.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Ranges(pub Vec<(u64, u64)>);

impl Ranges {
    pub fn add(&mut self, a: u64, b: u64) {
        if a >= b {
            return;
        }
        let i = self.0.partition_point(|r| r.1 < a);
        let (mut lo, mut hi, mut j) = (a, b, i);
        while j < self.0.len() && self.0[j].0 <= b {
            lo = lo.min(self.0[j].0);
            hi = hi.max(self.0[j].1);
            j += 1;
        }
        self.0.splice(i..j, [(lo, hi)]);
    }
    /// The end of what is here from `at` on; `at` itself if nothing is.
    pub fn reach(&self, at: u64) -> u64 {
        self.0.get(self.0.partition_point(|r| r.1 <= at)).filter(|r| r.0 <= at).map_or(at, |r| r.1)
    }
    pub fn total(&self) -> u64 {
        self.0.iter().map(|r| r.1 - r.0).sum()
    }
    /// What is missing from `0..size`.
    pub fn gaps(&self, size: u64) -> Vec<(u64, u64)> {
        self.gaps_in(0, size)
    }
    pub fn gaps_in(&self, a: u64, b: u64) -> Vec<(u64, u64)> {
        let (mut at, mut out) = (a, vec![]);
        for &(x, y) in &self.0[self.0.partition_point(|r| r.1 <= a)..] {
            if x >= b {
                break;
            }
            if x > at {
                out.push((at, x));
            }
            at = at.max(y);
        }
        if at < b {
            out.push((at, b));
        }
        out
    }
}

/// SHA-256 from the TLS library, which uses whatever the processor offers.
pub struct Sha(Context);

impl Sha {
    pub fn new() -> Self {
        Sha(Context::new(&SHA256))
    }
    pub fn update(&mut self, b: &[u8]) {
        self.0.update(b);
    }
    pub fn hex(self) -> String {
        hex(self.0.finish().as_ref())
    }
}

pub fn sha256_file(path: &Path) -> std::io::Result<String> {
    sha256_of(&File::open(path)?)
}

/// Through the handle we already have: on Windows a locked file cannot be read by another.
pub fn sha256_of(f: &File) -> std::io::Result<String> {
    let (size, mut at, mut h, mut buf) = (f.metadata()?.len(), 0, Sha::new(), vec![0; 1 << 20]);
    while at < size {
        let n = (size - at).min(buf.len() as u64) as usize;
        read_at(f, &mut buf[..n], at)?;
        h.update(&buf[..n]);
        at += n as u64;
    }
    Ok(h.hex())
}

pub fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

pub fn is_sha256(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|c| c.is_ascii_hexdigit())
}

/// Standard base64, only as needed for checksum headers.
pub fn unbase64(s: &str) -> Option<Vec<u8>> {
    let (mut acc, mut bits, mut out) = (0u32, 0, vec![]);
    for c in s.trim_end_matches('=').bytes() {
        let v = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => return None,
        };
        acc = (acc << 6 | v as u32) & 0xffffff;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
        }
    }
    Some(out)
}

pub fn base64(b: &[u8]) -> String {
    const A: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    b.chunks(3).map(|c| {
        let n = u32::from_be_bytes([0, c[0], *c.get(1).unwrap_or(&0), *c.get(2).unwrap_or(&0)]);
        (0..4).map(|i| if i <= c.len() { A[(n >> (18 - 6 * i)) as usize & 63] as char } else { '=' }).collect::<String>()
    }).collect()
}

pub fn percent_decode(s: &str) -> String {
    let (b, mut out, mut i) = (s.as_bytes(), vec![], 0);
    while i < b.len() {
        let v = (b[i] == b'%')
            .then(|| s.get(i + 1..i + 3).and_then(|h| u8::from_str_radix(h, 16).ok()))
            .flatten();
        out.push(v.unwrap_or(b[i]));
        i += if v.is_some() { 3 } else { 1 };
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[cfg(unix)]
pub fn write_at(f: &File, buf: &[u8], at: u64) -> std::io::Result<()> {
    std::os::unix::fs::FileExt::write_all_at(f, buf, at)
}
#[cfg(unix)]
pub fn read_at(f: &File, buf: &mut [u8], at: u64) -> std::io::Result<()> {
    std::os::unix::fs::FileExt::read_exact_at(f, buf, at)
}
#[cfg(windows)]
pub fn write_at(f: &File, mut buf: &[u8], mut at: u64) -> std::io::Result<()> {
    use std::os::windows::fs::FileExt;
    while !buf.is_empty() {
        let n = f.seek_write(buf, at)?;
        if n == 0 {
            return Err(std::io::ErrorKind::WriteZero.into());
        }
        buf = &buf[n..];
        at += n as u64;
    }
    Ok(())
}
#[cfg(windows)]
pub fn read_at(f: &File, buf: &mut [u8], mut at: u64) -> std::io::Result<()> {
    use std::os::windows::fs::FileExt;
    let mut done = 0;
    while done < buf.len() {
        let n = f.seek_read(&mut buf[done..], at)?;
        if n == 0 {
            return Err(std::io::ErrorKind::UnexpectedEof.into());
        }
        done += n;
        at += n as u64;
    }
    Ok(())
}

/// Different after every start of the computer. None where that cannot be told.
pub fn boot() -> Option<String> {
    let said = if cfg!(any(target_os = "linux", target_os = "android")) {
        std::fs::read_to_string("/proc/sys/kernel/random/boot_id").ok()?
    } else if cfg!(target_os = "macos") {
        String::from_utf8(std::process::Command::new("/usr/sbin/sysctl").args(["-n", "kern.bootsessionuuid"]).output().ok()?.stdout).ok()?
    } else {
        return None;
    };
    Some(said.trim().to_string()).filter(|s| !s.is_empty())
}

/// True if another run has this file. Where files cannot be locked at all, nobody has it.
pub fn taken(f: &File) -> bool {
    matches!(f.try_lock(), Err(std::fs::TryLockError::WouldBlock))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn ranges() {
        let mut r = Ranges::default();
        for (a, b) in [(10, 20), (30, 40), (20, 25), (24, 31), (5, 5), (0, 2)] {
            r.add(a, b);
        }
        assert_eq!(r.0, [(0, 2), (10, 40)]);
        assert_eq!(r.gaps(50), [(2, 10), (40, 50)]);
        assert_eq!(r.gaps_in(12, 45), [(40, 45)]);
        assert_eq!(r.gaps_in(12, 30), []);
        assert_eq!(r.total(), 32);
        assert_eq!([0, 2, 10, 39, 40].map(|n| r.reach(n)), [2, 2, 40, 40, 40]);
    }
    #[test]
    fn decoding() {
        assert_eq!(unbase64("aGVsbG8=").unwrap(), b"hello");
        assert_eq!(percent_decode("a%20b%zz%"), "a b%zz%");
    }
}
