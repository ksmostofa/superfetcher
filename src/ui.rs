//! One line of progress for people, quiet lines for logs, JSON for programs.
use serde_json::{Value, json};
use std::{
    io::{IsTerminal, Write, stderr},
    time::{Duration, Instant},
};

#[derive(Clone, Copy, PartialEq)]
pub enum Mode {
    Terminal,
    Log,
    Json,
    Quiet,
}

pub struct Ui {
    pub mode: Mode,
    label: String,
    start: Instant,
    logged: Instant,
    speed: f64,
    sample: (Instant, u64),
    drawn: bool,
}

pub fn size(n: u64) -> String {
    let v = n as f64;
    match n {
        0..1_000 => format!("{n} B"),
        1_000..1_000_000 => format!("{:.0} KB", v / 1e3),
        1_000_000..10_000_000 => format!("{:.1} MB", v / 1e6),
        10_000_000..1_000_000_000 => format!("{:.0} MB", v / 1e6),
        _ => format!("{:.2} GB", v / 1e9),
    }
}

pub fn span(s: f64) -> String {
    match s as u64 {
        s @ 0..60 => format!("{} sec", s.max(1)),
        s @ 60..3600 => format!("{} min", (s + 30) / 60),
        s => format!("{} h {} min", s / 3600, s % 3600 / 60),
    }
}

fn short(label: &str) -> String {
    match label.char_indices().nth(40) {
        Some((i, _)) => format!("{}…", &label[..i]),
        None => label.into(),
    }
}

impl Ui {
    /// When the real name becomes known only later.
    pub fn rename(&mut self, name: &str) {
        self.label = short(name);
        self.event(json!({"event": "name", "name": name}));
    }

    pub fn new(label: &str, json: bool, quiet: bool) -> Self {
        let mode = match (json, quiet, stderr().is_terminal()) {
            (true, ..) => Mode::Json,
            (_, true, _) => Mode::Quiet,
            (.., true) => Mode::Terminal,
            _ => Mode::Log,
        };
        let now = Instant::now();
        Ui { mode, label: short(label), start: now, logged: now, speed: 0., sample: (now, 0), drawn: false }
    }

    pub fn elapsed(&self) -> Duration {
        self.start.elapsed()
    }

    /// `have` counts everything in place; `net` only what crossed the network.
    pub fn progress(&mut self, have: u64, net: u64, total: Option<u64>, conns: usize) {
        let dt = self.sample.0.elapsed().as_secs_f64();
        if dt >= 0.5 {
            let now = (net.saturating_sub(self.sample.1)) as f64 / dt;
            self.speed = if self.speed == 0. { now } else { self.speed * 0.7 + now * 0.3 };
            self.sample = (Instant::now(), net);
        }
        let left = total.filter(|_| self.speed > 1000.).map(|t| t.saturating_sub(have) as f64 / self.speed);
        let pct = total.filter(|t| *t > 0).map(|t| have.min(t) as f64 / t as f64);
        let amount = match total {
            Some(t) => format!("{} of {}", size(have), size(t)),
            None => size(have),
        };
        let every = Duration::from_millis(if self.mode == Mode::Json { 500 } else { 30_000 });
        match self.mode {
            // Someone else may show it: see tools.rs.
            Mode::Quiet => crate::tools::here(have),
            Mode::Terminal if self.drawn && self.logged.elapsed() < Duration::from_millis(100) => {}
            Mode::Terminal => {
                self.logged = Instant::now();
                self.draw(pct, &amount, left);
            }
            _ if self.logged.elapsed() < every => {}
            Mode::Json => {
                self.logged = Instant::now();
                self.event(json!({"event": "progress", "done": have, "total": total, "network_bytes": net,
                    "bytes_per_second": self.speed as u64, "seconds_left": left.map(|l| l as u64), "connections": conns}));
            }
            Mode::Log => {
                self.logged = Instant::now();
                let pct = pct.map(|p| format!("{:.0}%  ", p * 100.)).unwrap_or_default();
                let left = left.map(|l| format!("  {} left", span(l))).unwrap_or_default();
                eprintln!("{}: {pct}{amount}  {}/s{left}", self.label, size(self.speed as u64));
            }
        }
    }

    fn draw(&mut self, pct: Option<f64>, amount: &str, left: Option<f64>) {
        let cols = columns();
        let mut parts = vec![];
        if let Some(p) = pct {
            parts.push(format!("{:3.0}%", (p * 100.).floor()));
        }
        parts.push(format!("{amount:>16}"));
        parts.push(format!("{:>9}", size(self.speed as u64) + "/s"));
        parts.push(left.map(|l| span(l) + " left").unwrap_or_default());
        let mut label = self.label.clone();
        let room = |label: &str, parts: &[String]| {
            cols as i64 - 3 - label.chars().count() as i64 - parts.iter().map(|p| p.chars().count() as i64 + 2).sum::<i64>()
        };
        while room(&label, &parts) < 10 && parts.len() > 1 {
            parts.pop();
        }
        while room(&label, &parts) < 0 && label.pop().is_some() {}
        let width = room(&label, &parts).clamp(0, 30) as usize;
        let bar = match pct {
            Some(p) if width > 3 => {
                let full = (p * width as f64) as usize;
                format!("\x1b[32m{}\x1b[90m{}\x1b[0m  ", "━".repeat(full), "─".repeat(width - full))
            }
            _ => String::new(),
        };
        eprint!("\x1b[?25l\r{label}  {bar}{}\x1b[K", parts.join("  "));
        let _ = stderr().flush();
        self.drawn = true;
    }

    pub fn clear(&mut self) {
        if self.drawn {
            eprint!("\r\x1b[K\x1b[?25h");
            self.drawn = false;
        }
    }

    pub fn say(&mut self, text: &str) {
        self.clear();
        if matches!(self.mode, Mode::Terminal | Mode::Log) {
            eprintln!("{text}");
        }
    }

    pub fn ok(&mut self, text: &str) {
        let mark = if self.mode == Mode::Terminal { "\x1b[32m✓\x1b[0m " } else { "" };
        self.say(&format!("{mark}{text}"));
    }

    pub fn event(&self, v: Value) {
        if v["event"] == "done" && let Some(p) = v["path"].as_str() {
            *crate::extras::LAST.lock().unwrap() = Some(p.into());
        }
        if self.mode == Mode::Json {
            println!("{v}");
        }
    }
}

impl Drop for Ui {
    fn drop(&mut self) {
        self.clear();
    }
}

#[cfg(unix)]
fn columns() -> usize {
    // ioctl without a libc dependency: the constant and layout are stable per OS.
    #[repr(C)]
    #[derive(Default)]
    struct Winsize(u16, u16, u16, u16);
    unsafe extern "C" {
        fn ioctl(fd: i32, request: std::ffi::c_ulong, ...) -> i32;
    }
    let request = if cfg!(any(target_os = "linux", target_os = "android")) { 0x5413 } else { 0x40087468 };
    let mut w = Winsize::default();
    let ok = unsafe { ioctl(2, request, &mut w) } == 0;
    if ok && w.1 > 0 { w.1 as usize } else { 80 }
}
#[cfg(not(unix))]
fn columns() -> usize {
    std::env::var("COLUMNS").ok().and_then(|c| c.parse().ok()).unwrap_or(80)
}
