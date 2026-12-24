//! Fetches the missing ranges of one file over an adaptive number of connections.
//!
//! Workers take pieces from a shared list, largest first. When it
//! runs dry they split the slowest worker's remainder, and near the end they
//! duplicate it, so one bad connection cannot hold up the finish. Connections
//! are added only while they raise throughput.
use crate::{index::Lesson, net::*, play, util::*};
use std::{
    collections::HashMap,
    fs::File,
    io::Read,
    sync::{Arc, Mutex, atomic::{AtomicBool, AtomicU64, Ordering::SeqCst}},
    thread,
    time::{Duration, Instant},
};

/// The server has another file now than when we began.
pub const CHANGED: &str = "The file changed on the server during the download. Run it again to start over";
pub const EXPIRED: &str = "This link no longer works. Paste a new one to continue where it stopped";

const MAX_PIECE: u64 = 256 << 20;
/// The smallest piece worth a connection. On long lines asking early beats asking for much:
/// 96 KB is what a new connection sends in its first three rounds.
fn least(trip: f64) -> u64 {
    if trip > 0.1 { 96 << 10 } else { 256 << 10 }
}
/// The most one connection takes on while somebody is watching.
const SHORT: u64 = 4 << 20;
/// Seconds for a round trip to a server that is close.
const NEAR: f64 = 0.04;
const STALL: Duration = Duration::from_secs(12);
/// How long to keep trying with nothing arriving, e.g. while Wi-Fi reconnects.
const PATIENCE: Duration = Duration::from_secs(60);

pub static STOP: AtomicBool = AtomicBool::new(false);
/// Bytes per second for the whole program; 0 means no limit. May change at any time.
pub static LIMIT: AtomicU64 = AtomicU64::new(0);

/// How much to read at once. Small under a limit, so every connection keeps moving.
pub fn gulp(buf: &mut [u8]) -> &mut [u8] {
    let n = if LIMIT.load(SeqCst) > 0 { buf.len().min(8 << 10) } else { buf.len() };
    &mut buf[..n]
}

/// Call after receiving `n` bytes: waits until the limit allows more.
pub fn throttle(n: usize) {
    static NEXT: Mutex<Option<Instant>> = Mutex::new(None);
    let limit = LIMIT.load(SeqCst);
    if limit == 0 {
        return;
    }
    let until = {
        let mut next = NEXT.lock().unwrap();
        let now = Instant::now();
        // Sleeping often runs over; up to a quarter second of that may be made up.
        let due = next.unwrap_or(now).max(now.checked_sub(Duration::from_millis(250)).unwrap_or(now));
        let at = due + Duration::from_secs_f64(n as f64 / limit as f64);
        *next = Some(at);
        at
    };
    while !STOP.load(SeqCst) && LIMIT.load(SeqCst) == limit && let Some(left) = until.checked_duration_since(Instant::now()) {
        thread::sleep(left.min(Duration::from_millis(50)));
    }
}

struct Active {
    pos: u64,
    end: u64,
    start: Instant,
    from: u64,
    moved: Instant,
    copied: bool,
}

struct State {
    size: u64,
    todo: Vec<(u64, u64)>, // highest offset first, so pop() is the lowest
    active: HashMap<u64, Active>,
    done: Ranges,
    net: u64,
    /// Bytes per second over everything, when last measured.
    rate: f64,
    /// The same, but fresh: over the last few tenths of a second. And its best so far.
    recent: f64,
    peak: f64,
    /// Seconds from asking to the first byte: the best seen so far, or 0. Use `wait()`.
    delay: f64,
    /// The same, of the latest request.
    late: f64,
    /// The smallest piece to hand out.
    least: u64,
    /// Trying out extra connections: keep their pieces short in case they are not kept.
    trial: bool,
    /// Ask for the next piece while the last one is still arriving.
    eager: bool,
    /// The server gives each connection only so much, so the last ones never speed up.
    capped: bool,
    /// The tuner has compared at least two counts and picked one.
    settled: bool,
    workers: usize,
    target: usize,
    ceiling: usize,
    next: u64,
    /// Last time any connection delivered anything.
    moved: Instant,
    /// Last time the server said it was too busy.
    busy: Instant,
    fatal: Option<Fail>,
    /// The server has another file by now. The connections that are open still bring the one we began.
    replaced: bool,
    /// Where somebody is watching. `eye`: this is one of several files that become one, so whoever
    /// joins them says where; otherwise the wish of the whole program counts.
    want: Option<u64>,
    eye: bool,
    /// Another file is what the watching waits for, so this one leaves the line to it.
    calm: bool,
    /// The thread in `run`, woken the moment everything is here.
    boss: Option<thread::Thread>,
}

pub struct Source {
    /// What the user gave us, for when a signed redirect expires.
    pub origin: String,
    pub url: Mutex<String>,
    pub tag: Option<String>,
}

pub struct Job {
    pub net: Arc<Net>,
    pub sources: Vec<Source>,
    pub file: File,
    pub size: u64,
    most: usize,
    /// The file this one becomes a part of, and which part.
    place: Option<(Arc<crate::mp4::Plan>, usize)>,
    s: Mutex<State>,
}

/// The probe's reply, already streaming; the first worker continues it.
pub type First = (Box<dyn Read + Send>, u64);

impl Job {
    #[allow(clippy::too_many_arguments)]
    pub fn new(net: Arc<Net>, sources: Vec<Source>, file: File, size: u64, done: Ranges, max: usize, lesson: Option<Lesson>, trip: f64) -> Arc<Self> {
        // A small file is over before a connection gets up to speed, so more of them share it.
        let small = size <= 4 << 20 && trip < 0.1;
        let least = if small { 160 << 10 } else { least(trip) };
        let mut todo = done.gaps(size);
        todo.reverse();
        let now = Instant::now();
        let s = State {
            size,
            todo, active: HashMap::new(), done, net: 0, rate: 0., workers: 0,
            // Measured, not guessed, in bench/ with 8, 16, 24 and 32. The longer the round
            // trip, the slower each connection gets going, and the more of them it takes.
            // On short ones more only gets in the way of a video call. The tuner and past lessons adjust it.
            target: lesson.map_or(if small { 12 } else if trip < 0.035 { 8 } else if trip < 0.1 { 16 } else { 32 }, |l| l.good).min(size.div_ceil(least).max(1) as usize).min(max), recent: 0., peak: 0., trial: false, capped: false, settled: false, delay: trip, least, eager: true, ceiling: max,
            next: 0, late: 0., moved: now, busy: now, fatal: None, replaced: false, boss: None, want: None, eye: false, calm: false,
        };
        Arc::new(Job { net, sources, file, size, most: max, place: None, s: Mutex::new(s) })
    }

    /// For one of the files that `place` puts together.
    #[allow(clippy::too_many_arguments)]
    pub fn joined(net: Arc<Net>, source: Source, file: File, size: u64, done: Ranges, max: usize, trip: f64, place: (Arc<crate::mp4::Plan>, usize)) -> Arc<Self> {
        let mut j = Self::new(net, vec![source], file, size, done, max, None, trip);
        if let Some(j) = Arc::get_mut(&mut j) {
            j.place = Some(place);
            j.s.get_mut().unwrap().eye = true;
        }
        j
    }

    /// Somebody watches from here on.
    pub fn look_at(&self, at: u64) {
        let mut s = self.s.lock().unwrap();
        s.want = Some(at);
        s.focus(at);
    }

    pub fn calm(&self, yes: bool) {
        self.s.lock().unwrap().calm = yes;
    }

    pub fn failed(&self) -> bool {
        self.s.lock().unwrap().fatal.is_some()
    }

    /// Complete, but the server has a newer one by now.
    pub fn replaced(&self) -> bool {
        self.s.lock().unwrap().replaced
    }

    pub fn give_up(&self) {
        self.s.lock().unwrap().fatal.get_or_insert(Fail { code: NETWORK, msg: String::new() });
    }

    pub fn done(&self) -> Ranges {
        self.s.lock().unwrap().done.clone()
    }

    /// What this download showed about the server, if it ran long enough to show anything.
    pub fn lesson(&self) -> Option<Lesson> {
        let s = self.s.lock().unwrap();
        (s.settled || s.ceiling < self.most).then(|| Lesson { good: s.target.min(s.ceiling), most: s.ceiling })
    }

    /// How much of the file is complete from the start.
    pub fn front(&self) -> u64 {
        self.s.lock().unwrap().done.0.first().filter(|r| r.0 == 0).map_or(0, |r| r.1)
    }

    /// Runs to completion. `tick` is called often, with
    /// (bytes in place, bytes from the network, connections).
    pub fn run(self: &Arc<Self>, first: Option<First>, mut tick: impl FnMut(u64, u64, usize)) -> Res<()> {
        if let Some((body, len)) = first {
            let mut s = self.s.lock().unwrap();
            let len = len.min(self.size);
            // Hand the probe's range to it, if that range is still wanted.
            if s.done.gaps_in(0, len) == [(0, len)] {
                if let Some(last) = s.todo.pop()
                    && last.1 > len
                {
                    s.todo.push((len, last.1));
                }
                let id = s.begin(0, len);
                s.workers += 1;
                let job = self.clone();
                thread::spawn(move || {
                    let r = job.copy(id, body);
                    if job.settle(id, r, &mut 0) {
                        job.work();
                    }
                });
            }
        }
        self.s.lock().unwrap().boss = Some(thread::current());
        let begun = Instant::now();
        let mut look = self.s.lock().unwrap().active.contains_key(&0);
        let mut seen = (begun, 0);
        let mut tuner = Tuner { since: Instant::now(), mark: None, last: 0., before: None, rest: Duration::ZERO, kept: false, refusals: 0 };
        loop {
            {
                let mut s = self.s.lock().unwrap();
                tick(s.done.total(), s.net, s.active.len());
                if let Some(at) = play::wanted().filter(|_| !s.eye) {
                    if s.want != Some(at) {
                        s.want = Some(at);
                        s.focus(at);
                    }
                    play::tell(at, s.done.reach(at));
                }
                if s.done.total() >= self.size {
                    return Ok(());
                }
                if let Some(f) = &s.fatal {
                    return Err(f.clone());
                }
                if STOP.load(SeqCst) {
                    return fail(PAUSED, "Paused");
                }
                // A silent connection: give its range to someone else. Its thread
                // notices when (if ever) the socket wakes up.
                let patience = s.patience();
                let dead: Vec<u64> = s.active.iter().filter(|a| a.1.moved.elapsed() > patience).map(|a| *a.0).collect();
                for id in dead {
                    s.release(id);
                    s.workers -= 1;
                }
                if s.replaced && s.fatal.is_none() && (s.active.is_empty() || !s.todo.is_empty()) {
                    s.fatal = Some(Fail { code: NETWORK, msg: CHANGED.into() });
                }
                if s.moved.elapsed() > PATIENCE && s.fatal.is_none() {
                    s.fatal = Some(Fail { code: NETWORK, msg: "Nothing has arrived for a minute".into() });
                }
                // After a quiet spell, carefully try one more than the server liked.
                if s.ceiling < self.most && s.busy.elapsed() > Duration::from_secs(10) {
                    s.ceiling += 1;
                    s.target = s.ceiling;
                    s.busy = Instant::now();
                }
                if seen.0.elapsed() > Duration::from_millis(150) {
                    let now = (s.net - seen.1) as f64 / seen.0.elapsed().as_secs_f64();
                    s.recent = (s.recent + now) / 2.;
                    s.peak = s.peak.max(s.recent);
                    seen = (Instant::now(), s.net);
                }
                // On a short line a free connection doubles its speed every round trip. One that
                // has not after four is being held back by the server. The tuner would find out, but
                // a small file is over by then.
                if look && begun.elapsed().as_secs_f64() > (s.wait() * 4.).max(0.1) {
                    look = false;
                    if s.active.get(&0).is_some_and(|a| a.pos - a.from < 160_000) {
                        // On a slow line the answers are slow as well; here only the bytes are.
                        let prompt = s.wait() < 0.05 && s.late < s.wait() * 2.5 && s.active.values().filter(|a| a.pos > a.from).count() * 2 > s.active.len();
                        s.even();
                        if prompt {
                            s.capped = true;
                            s.spread();
                        }
                    }
                }
                tuner.step(&mut s, self.size);
                let left = self.size - s.done.total();
                let useful = (left / s.least + 1).min(s.room() as u64) as usize;
                while s.workers < useful {
                    s.workers += 1;
                    let job = self.clone();
                    thread::spawn(move || job.work());
                }
            }
            thread::park_timeout(Duration::from_millis(10));
        }
    }

    fn work(self: Arc<Self>) {
        let mut failures = 0;
        loop {
            let (id, a, b) = {
                let mut s = self.s.lock().unwrap();
                let over = s.workers > s.room();
                if s.fatal.is_some() || STOP.load(SeqCst) || over || s.done.total() >= self.size {
                    s.workers -= 1;
                    return;
                }
                match s.take() {
                    Some(x) => x,
                    None => {
                        drop(s);
                        thread::sleep(Duration::from_millis(20));
                        continue;
                    }
                }
            };
            let r = self.request(id, a, b);
            if !self.settle(id, r, &mut failures) {
                return;
            }
        }
    }

    fn request(&self, id: u64, a: u64, b: u64) -> Result<(), Trouble> {
        let src = &self.sources[id as usize % self.sources.len()];
        let url = src.url.lock().unwrap().clone();
        let asked = Instant::now();
        let o = self.net.open(&url, Some((a, b)), src.tag.as_deref()).map_err(Trouble::Retry)?;
        {
            let mut s = self.s.lock().unwrap();
            let took = asked.elapsed().as_secs_f64().max(0.005);
            s.late = took;
            s.delay = if s.delay > 0. { s.delay.min(took) } else { took };
        }
        match o.res.status().as_u16() {
            206 if content_range(&o.res) == Some((a, self.size)) => self.copy(id, Box::new(o.res.into_body().into_reader())),
            // All of it instead of the part, and still the same file: this one computer behind the
            // address cannot do parts. The next answer may come from another.
            200 if header(&o.res, "content-length").and_then(|n| n.parse().ok()) == Some(self.size) && validator(&o.res) == src.tag => {
                Err(Trouble::Retry("The server cannot continue".into()))
            }
            206 | 200 | 416 => Err(Trouble::Fatal(Fail {
                code: NETWORK,
                msg: CHANGED.into(),
            })),
            429 | 503 => {
                let secs = header(&o.res, "retry-after").and_then(|v| v.parse().ok()).unwrap_or(1u64);
                Err(Trouble::Busy(Duration::from_secs(secs.min(60))))
            }
            c => {
                if c == 401 || c == 403 || c == 404 || c == 410 {
                    // Signed links expire; ask the original address for a new one.
                    if let Ok(o) = self.net.open(&src.origin, Some((a, a + 1)), None) {
                        let ok = o.res.status().is_success();
                        *src.url.lock().unwrap() = o.url;
                        // Some servers say 403 when they mean "too many connections".
                        let alone = self.s.lock().unwrap().active.len() <= 1;
                        if !ok && !alone {
                            return Err(Trouble::Busy(Duration::from_secs(1)));
                        }
                        if !ok {
                            return Err(Trouble::Fatal(Fail { code: NETWORK, msg: EXPIRED.into() }));
                        }
                    }
                }
                Err(Trouble::Retry(format!("The server answered {c}")))
            }
        }
    }

    fn copy(&self, id: u64, mut body: Box<dyn Read + Send>) -> Result<(), Trouble> {
        let mut buf = vec![0; 256 << 10];
        loop {
            let n = body.read(gulp(&mut buf)).map_err(|e| Trouble::Retry(e.to_string()))?;
            throttle(n);
            let (pos, end) = {
                let mut s = self.s.lock().unwrap();
                s.net += n as u64;
                match s.active.get(&id) {
                    Some(a) => (a.pos, a.end),
                    None => return Err(Trouble::Gone),
                }
            };
            if n == 0 {
                return if pos >= end { Ok(()) } else { Err(Trouble::Retry("The connection closed early".into())) };
            }
            let n = (n as u64).min(end.saturating_sub(pos));
            let put = match &self.place {
                // Only what is missing: finished fragments have been given their number already.
                Some((plan, k)) => {
                    let gaps = self.s.lock().unwrap().done.gaps_in(pos, pos + n);
                    gaps.into_iter().try_for_each(|(a, b)| plan.write(&self.file, *k, &buf[(a - pos) as usize..(b - pos) as usize], a))
                }
                None => write_at(&self.file, &buf[..n as usize], pos),
            };
            put.map_err(|e| Trouble::Fatal(Fail {
                code: DISK,
                msg: if e.kind() == std::io::ErrorKind::StorageFull { "The disk is full".into() } else { format!("Cannot write: {e}") },
            }))?;
            let mut s = self.s.lock().unwrap();
            s.done.add(pos, pos + n);
            s.moved = Instant::now();
            if s.done.0.first().is_some_and(|r| *r == (0, self.size)) {
                s.boss.iter().for_each(thread::Thread::unpark);
            }
            let Some(act) = s.active.get_mut(&id) else { return Err(Trouble::Gone) };
            // Somebody may have taken over the rest of it while this was being written.
            act.pos = (pos + n).min(act.end);
            act.moved = Instant::now();
            let (p, e) = (act.pos, act.end);
            // Finished, or a duplicate got there first.
            if p >= e {
                drop(s);
                let _ = body.read(&mut buf[..1]); // see the end, so the connection is reused
                return Ok(());
            }
            if s.done.gaps_in(p, e).is_empty() {
                return Ok(());
            }
        }
    }

    /// Records how a piece ended. False means this thread must stop.
    /// A failure slows down only the connection that failed.
    fn settle(&self, id: u64, r: Result<(), Trouble>, failures: &mut u32) -> bool {
        // Nobody gets anything: the line or the server is gone, not just this connection.
        let mut gone = false;
        let pause = {
            let mut s = self.s.lock().unwrap();
            if !s.active.contains_key(&id) {
                return false; // written off as stalled, and already replaced
            }
            s.release(id);
            match r {
                Ok(()) => {
                    *failures = 0;
                    return true;
                }
                Err(Trouble::Gone) => {
                    s.workers -= 1;
                    return false;
                }
                // Everything that is missing is on its way already: finish what we began.
                Err(Trouble::Fatal(f)) if f.msg == CHANGED && s.covered() => {
                    s.replaced = true;
                    s.workers -= 1;
                    return false;
                }
                Err(Trouble::Fatal(f)) => {
                    s.fatal = Some(f);
                    s.workers -= 1;
                    return false;
                }
                Err(Trouble::Busy(pause)) => {
                    // This many connections is too many here: stay below it.
                    if s.ceiling < self.most { s.eager = false }
                    s.ceiling = s.active.len().clamp(1, s.ceiling);
                    s.target = s.ceiling;
                    s.busy = Instant::now();
                    pause.max(Duration::from_millis(200))
                }
                // Nobody else can bring the rest of the old file.
                Err(_) if s.replaced && !s.covered() => {
                    s.fatal = Some(Fail { code: NETWORK, msg: CHANGED.into() });
                    s.workers -= 1;
                    return false;
                }
                Err(Trouble::Retry(msg)) => {
                    *failures += 1;
                    if s.moved.elapsed() > PATIENCE {
                        s.fatal = Some(Fail { code: NETWORK, msg });
                    }
                    gone = s.moved.elapsed() > Duration::from_millis(500);
                    // Ask often then, so the download goes on the moment it is back.
                    Duration::from_millis(if gone { 400 } else { 50 << (*failures).min(6) })
                }
            }
        };
        let begun = Instant::now();
        while begun.elapsed() < pause && !STOP.load(SeqCst) {
            {
                let s = self.s.lock().unwrap();
                if s.done.total() >= self.size || s.fatal.is_some() || s.workers > s.target || gone && s.moved > begun {
                    break;
                }
            }
            thread::sleep(Duration::from_millis(20));
        }
        true
    }
}

/// Finds how many connections this path rewards. While the ones it has are
/// still gaining speed it waits: they may be enough. Once they level off it
/// tries double, keeps that only if throughput clearly rises, and otherwise
/// goes back and leaves it alone for a while.
struct Tuner {
    since: Instant,
    mark: Option<(Instant, u64)>,
    /// Bytes per second in the previous window.
    last: f64,
    /// (connections, bytes per second) before the current trial.
    before: Option<(usize, f64)>,
    rest: Duration,
    /// A trial has begun; another one means the first was kept.
    kept: bool,
    refusals: u32,
}

impl Tuner {
    fn step(&mut self, s: &mut State, size: u64) {
        // Long enough for several round trips, so slow starts can show themselves.
        // Connections that all run at one steady speed are being held back by the server,
        // each on its own. More of them is the answer, and the sooner the better.
        let held = self.before.is_none() && !self.kept && s.held();
        s.capped |= held;
        let window = Duration::from_secs_f64((s.wait() * 6.).clamp(0.25, 1.) / if held { 2. } else { 1. });
        let Some((at, net)) = self.mark else {
            if self.since.elapsed() >= self.rest + window {
                self.mark = Some((Instant::now(), s.net));
            }
            return;
        };
        if at.elapsed() < window {
            return;
        }
        let rate = (s.net - net) as f64 / at.elapsed().as_secs_f64();
        let rising = rate > self.last * 1.15;
        s.rate = rate;
        self.last = rate;
        self.mark = Some((Instant::now(), s.net));
        if rising && !held {
            return;
        }
        self.rest = Duration::ZERO;
        match self.before.take() {
            Some((count, old)) if rate < old * 1.15 => {
                s.target = count.min(s.ceiling);
                s.trial = false;
                s.settled = true;
                // One unlucky moment on a bad line can spoil a trial, so ask again
                // soon, and less and less often if the answer stays no.
                self.rest = Duration::from_secs(1 << self.refusals.min(5));
                self.refusals += 1;
            }
            // A trial takes a while to pay off. Near the end it only gets in the way.
            _ if s.target < s.ceiling && (size - s.done.total()) as f64 > rate * 4. => {
                s.settled |= self.kept;
                self.kept = true;
                self.before = Some((s.target, rate));
                s.target = (s.target * 2).min(s.ceiling);
                s.trial = true;
                // Nothing left to give them. Cutting others short has its price, which only a long download earns back.
                if s.todo.is_empty() && (size - s.done.total()) as f64 > rate * 15. {
                    s.halve();
                }
            }
            _ => {
                s.settled |= self.kept;
                s.trial = false;
            }
        }
        (self.since, self.mark) = (Instant::now(), None);
    }
}

enum Trouble {
    Retry(String),
    Busy(Duration),
    Fatal(Fail),
    Gone,
}

impl State {
    /// Every connection as fast as the next one, within a few percent.
    fn held(&self) -> bool {
        let v: Vec<f64> = self.active.values().filter(|a| a.start.elapsed().as_secs_f64() > 0.3).map(Active::speed).collect();
        let (low, high) = v.iter().fold((f64::MAX, 0f64), |(l, h), x| (l.min(*x), h.max(*x)));
        v.len() >= 4 && low > high * 0.9
    }

    /// How many may work now. A connection that is about to finish does not count: asking
    /// for the next piece then fills the round trip that would pass in silence.
    fn room(&self) -> usize {
        if self.replaced {
            return 0; // new requests would only get the new file
        }
        if self.calm {
            return self.target.min(2);
        }
        // Somebody waits in front of the screen: what comes next has the line almost to itself,
        // until there is enough for the next moments. Then it is all about speed again.
        if let Some(at) = self.want.filter(|_| !self.capped) {
            let front = self.done.reach(at);
            if front - at < ((self.recent * 1.5) as u64).clamp(256 << 10, 16 << 20) && self.todo.iter().any(|t| t.1 > front) {
                return self.target.min(4);
            }
        }
        if !self.eager || self.todo.is_empty() || LIMIT.load(SeqCst) > 0 {
            return self.target;
        }
        let ending = self.active.values().filter(|a| a.pos > a.from && ((a.end - a.pos) as f64) < a.speed() * self.wait()).count();
        (self.target + ending).min(self.ceiling.max(self.target))
    }

    /// How long a connection may be silent before somebody else gets its work. While the others get
    /// theirs, it is not the line. Its place on the server stays taken for a while, though, so
    /// where those are counted it takes longer to be sure.
    fn patience(&self) -> Duration {
        if self.moved.elapsed() > Duration::from_millis(200) || self.ceiling <= 8 || self.capped || LIMIT.load(SeqCst) > 0 { return STALL }
        let each = self.recent / self.active.len().max(1) as f64;
        Duration::from_secs_f64((self.wait() * 10.).max(1.).max(10. * 32768. / each.max(1.))).min(STALL)
    }

    /// Every missing byte has a connection that is bringing it, not just one that has asked.
    fn covered(&self) -> bool {
        let mut all = self.done.clone();
        self.active.values().filter(|a| a.pos > a.from).for_each(|a| all.add(a.pos, a.end));
        all.total() >= self.size
    }

    fn wait(&self) -> f64 {
        if self.delay > 0. { self.delay } else { 0.2 }
    }

    fn begin(&mut self, a: u64, b: u64) -> u64 {
        let (id, now) = (self.next, Instant::now());
        self.next += 1;
        self.active.insert(id, Active { pos: a, end: b, start: now, from: a, moved: now, copied: false });
        id
    }

    /// The first connection asked before anyone knew how small the file is. If it is no
    /// faster than the others, what it has too much goes to somebody else.
    fn even(&mut self) {
        let mut left: Vec<u64> = self.active.values().map(|a| a.end - a.pos).collect();
        left.sort_unstable();
        let usual = left[left.len() / 2].max(64 << 10);
        if let Some(a) = self.active.get_mut(&0) && a.end - a.pos > usual + usual / 2 {
            self.todo.push((a.pos + usual, a.end));
            a.end = a.pos + usual;
            self.todo.sort_by(|x, y| y.cmp(x));
        }
    }

    /// Twice the connections, now: everyone hands over half of what they have left.
    fn spread(&mut self) {
        self.target = (self.target * 2).min(16).max(self.target).min(self.ceiling);
        self.least = 64 << 10;
        if self.todo.is_empty() { // otherwise there is enough for the new ones already
            self.halve();
        }
    }

    /// Everyone hands over half of what they have left.
    fn halve(&mut self) {
        let trip = self.wait();
        for a in self.active.values_mut().filter(|a| a.end - a.pos > 128 << 10) {
            // The new one needs about three round trips to get going.
            let mid = a.pos + (a.end - a.pos) / 2 + (a.speed() * trip * 1.5) as u64;
            if mid + (32 << 10) < a.end {
                self.todo.push((mid, a.end));
                a.end = mid;
            }
        }
        self.todo.sort_by(|x, y| y.cmp(x));
    }

    fn release(&mut self, id: u64) {
        if let Some(a) = self.active.remove(&id) {
            // Other workers may be on parts of it; only truly unclaimed bytes go back.
            let mut held = self.done.clone();
            self.active.values().for_each(|o| held.add(o.pos, o.end));
            self.todo.iter().for_each(|t| held.add(t.0, t.1));
            self.todo.extend(held.gaps_in(a.pos, a.end));
            self.todo.sort_by(|x, y| y.cmp(x));
            // What lies side by side is one piece again: fewer requests, fewer waits.
            let mut all: Vec<(u64, u64)> = Vec::with_capacity(self.todo.len());
            for t in self.todo.drain(..) {
                match all.last_mut() {
                    Some(l) if l.0 == t.1 => l.0 = t.0,
                    _ => all.push(t),
                }
            }
            self.todo = all;
        }
    }

    /// Somebody wants to watch from `at` on. Whoever is busy elsewhere finishes only a little of that.
    fn focus(&mut self, at: u64) {
        let front = self.done.reach(at);
        if front > at + (64 << 20) {
            return; // there is plenty already; new pieces go to the right place anyway
        }
        let short = self.short(at, front);
        for a in self.active.values_mut() {
            let soon = (a.speed() * 0.3) as u64;
            let near = a.end > front && a.pos < front + (16 << 20);
            let cut = if near && a.pos < front && front - a.pos > soon.max(256 << 10) { front } else { a.pos + if near { short } else { soon.clamp(16 << 10, 1 << 20) } };
            if cut < a.end {
                self.todo.push((cut, a.end));
                a.end = cut;
            }
        }
        self.todo.sort_by(|x, y| y.cmp(x));
    }

    /// How much to ask for at once while somebody watches. All connections share the line, so
    /// what the watching waits for comes sooner if the pieces are small: a few round trips each.
    fn short(&self, at: u64, front: u64) -> u64 {
        let speed = self.active.values().map(Active::speed).fold(0., f64::max);
        ((speed * self.wait() * 5.) as u64).clamp(if front < at + (16 << 20) { SHORT / 32 } else { SHORT / 8 }, SHORT)
    }

    /// The next piece for somebody who is watching: in order from there on, and short, so that
    /// the front moves on evenly. None once everything after it is taken care of.
    fn next_for(&mut self, at: u64) -> Option<(u64, u64, u64)> {
        let front = self.done.reach(at);
        // Everything waits for whoever is at the front. If that one is slow, get it a second time.
        let usual = self.active.values().map(Active::speed).sum::<f64>() / self.active.len().max(1) as f64;
        let late = self.active.iter().find(|(_, a)| a.pos <= front && a.end > front && !a.copied
            && a.start.elapsed().as_secs_f64() > (self.wait() * 5.).max(1.) && (a.speed() < usual / 3. || a.moved.elapsed() > Duration::from_secs(1)));
        if let Some(id) = late.map(|x| *x.0).filter(|_| self.active.len() > 1) {
            let a = self.active.get_mut(&id)?;
            a.copied = true;
            let (pos, end) = (a.pos, a.end);
            let id = self.begin(pos, end);
            self.active.get_mut(&id)?.copied = true;
            return Some((id, pos, end));
        }
        let n = self.todo.iter().rposition(|t| t.1 > front)?;
        let (a, b) = self.todo.remove(n);
        let from = a.max(front);
        if a < from {
            self.todo.insert(n, (a, from));
        }
        let len = self.short(at, front);
        let cut = if b - from > len + len / 4 { from + len } else { b };
        if cut < b {
            self.todo.insert(n, (cut, b));
        }
        Some((self.begin(from, cut), from, cut))
    }

    fn take(&mut self) -> Option<(u64, u64, u64)> {
        if let Some(x) = self.want.and_then(|at| self.next_for(at)) {
            return Some(x);
        }
        if let Some((a, b)) = self.todo.pop() {
            // Hand out big pieces first and smaller ones as the work runs out, so
            // everyone finishes together and little needs splitting: cutting a
            // request short wastes whatever is already on its way. But no piece so
            // small that the round trip to ask for it matters.
            // The first bytes come in a burst, which says nothing about speed yet.
            let speed = self.active.values().map(|a| a.speed() * (a.start.elapsed().as_secs_f64().max(0.05) / self.wait()).min(1.)).fold(0., f64::max);
            let waiting: u64 = b - a + self.todo.iter().map(|t| t.1 - t.0).sum::<u64>();
            // Where each connection has its own limit, the last little bit goes to as many as possible.
            let short = if self.capped && waiting < 1 << 20 { 0 } else { (speed * self.wait() * 5.) as u64 };
            let len = (waiting * 3 / (4 * self.target.max(1) as u64)).max(short).clamp(self.least, if self.eye { 8 << 20 } else { MAX_PIECE }); // video sites slow long answers down
            // Few connections and little left: an equal share each, and nobody has to ask twice.
            let len = if self.ceiling <= 6 && !self.eye { len.max(waiting.div_ceil(self.ceiling as u64).min(1 << 20)) } else { len };
            let len = if self.trial { len.min(short.max(1 << 20) * 2) } else { len };
            // Close to the server all connections run alike, so at the start everything is given out at once.
            // Then nobody has to ask again, and what happens to the server or the file meanwhile hurts less.
            let new = (self.target as u64).saturating_sub(self.next);
            let len = if new > 0 && self.wait() < NEAR && !self.eye { len.max(waiting / new) } else { len };
            // Do not leave a crumb behind.
            let cut = if b - a > len + len / 4 { a + len } else { b };
            if cut < b {
                self.todo.push((cut, b));
            }
            return Some((self.begin(a, cut), a, cut));
        }
        // While the line stays full, whoever is left speeds up by themselves as the
        // others finish. Only a drop in the total means that somebody needs help.
        if !self.capped && self.recent > self.peak * 0.93 {
            return None;
        }
        // Silent for several round trips: most likely a lost packet, which can take a
        // connection seconds to get over. A small rest is quicker fetched again.
        // On a slow line shared by many, silence only means that others are being served.
        let each = self.recent / self.active.len().max(1) as f64;
        let quiet = Duration::from_secs_f64((self.wait() * 3.).max(0.15).max((32768. / each.max(1.)).min(0.5)));
        let rest = 2 * self.least;
        let silent = |a: &Active| a.moved.elapsed() > quiet;
        let stuck = self.active.iter().find(|(id, a)| {
            // Somebody else may be bringing the same bytes already. If they have gone silent
            // too, someone new has to come, as often as it takes.
            a.end > a.pos && a.end - a.pos <= rest && silent(a)
                && !self.active.iter().any(|(o, x)| o != *id && x.pos <= a.pos && x.end > a.pos && !silent(x))
        }).map(|x| *x.0);
        if let Some(a) = stuck.and_then(|id| self.active.get_mut(&id)) {
            let (pos, end) = (a.pos, a.end);
            if end - pos > 16 << 10 && !a.copied {
                // Share it rather than fetch it twice: most come back to life.
                let mid = pos + (end - pos) / 2;
                (a.end, a.moved) = (mid, Instant::now());
                return Some((self.begin(mid, end), mid, end));
            }
            a.copied = true;
            let id = self.begin(pos, end);
            self.active.get_mut(&id)?.copied = true;
            return Some((id, pos, end));
        }
        // If everyone will finish at about the same time, helping only moves work
        // around and wastes what is in flight. Help those who are really behind.
        let open: u64 = self.active.values().map(|a| a.end - a.pos).sum();
        let speed = self.active.values().map(Active::speed).sum::<f64>().max(self.rate).max(1000.);
        let fair = open as f64 / speed;
        let usual = speed / self.active.len().max(1) as f64;
        let help = (self.wait() * 5.).max(0.3); // what it takes for help to get going
        let slow = self.active.values_mut().filter(|a| !a.copied && a.end > a.pos)
            .max_by(|a, b| a.left().total_cmp(&b.left()))?;
        let (pos, end) = (slow.pos, slow.end);
        if slow.left() < help + 1.5 * fair || slow.start.elapsed().as_secs_f64() < help {
            return None; // it may finish before help could arrive
        }
        // Worth sharing: more than a usual connection brings before help gets going.
        if end - pos >= rest.min(((usual * help) as u64).max(16 << 10)) {
            // Leave it what it can finish in the same time as everyone else.
            let own = (slow.speed() * fair.max(0.3)) as u64;
            let mid = pos + own.clamp(4 << 10, (end - pos) / 2);
            slow.end = mid;
            // Back on the list in small pieces, so everyone idle can share it.
            self.todo.push((mid, end));
            return self.take();
        }
        // Fetching something twice is waste unless its connection really is in trouble.
        if slow.left() > 2. * help + 1.5 * fair && slow.speed() < usual / 3. {
            slow.copied = true;
            let id = self.begin(pos, end);
            self.active.get_mut(&id)?.copied = true;
            return Some((id, pos, end));
        }
        None
    }
}

impl Active {
    fn speed(&self) -> f64 {
        (self.pos - self.from) as f64 / self.start.elapsed().as_secs_f64().max(0.05)
    }
    /// Seconds this worker still needs.
    fn left(&self) -> f64 {
        (self.end - self.pos) as f64 / self.speed().max(1000.)
    }
}
