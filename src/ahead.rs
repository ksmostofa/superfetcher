//! Opens the other connections while the server is still thinking about the first request.
//!
//! Most of the wait before a download gets going is round trips: one to connect, one or
//! two more for https, one to ask. The extra connections used to begin only after the
//! first answer. Now they are ready by then, which saves one to three round trips.
use std::{
    cell::RefCell,
    collections::{HashMap, VecDeque},
    sync::{Arc, Mutex, mpsc},
    thread,
    time::{Duration, Instant},
};
use ureq::unversioned::{
    resolver::DefaultResolver,
    transport::{Buffers, ConnectionDetails, Connector, DefaultConnector, NextTimeout, Transport},
};

/// As many as a browser would open, roughly.
const SPARE: usize = 7;
/// Servers hang up on connections that say nothing for long.
const FRESH: Duration = Duration::from_secs(5);

type Ready = mpsc::Receiver<(Box<dyn Transport>, Instant)>;

thread_local! {
    /// Set while this thread asks for a file, not for a checksum. Holds a server to leave out.
    static ON: RefCell<Option<String>> = const { RefCell::new(None) };
}

/// Runs `f`, and gets connections ready for every server it meets, except for `skip`.
pub fn with<T>(skip: &str, f: impl FnOnce() -> T) -> T {
    ON.set(Some(skip.into()));
    let r = f();
    ON.set(None);
    r
}

#[derive(Clone, Default)]
pub struct Ahead {
    inner: Arc<DefaultConnector>,
    ready: Arc<Mutex<HashMap<String, VecDeque<Ready>>>>,
}

impl std::fmt::Debug for Ahead {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Ahead")
    }
}

impl Ahead {
    fn open(&self, d: &ConnectionDetails, place: &str) {
        for _ in 0..SPARE {
            let (tx, rx) = mpsc::channel();
            self.ready.lock().unwrap().entry(place.into()).or_default().push_back(rx);
            let (uri, addrs, config, now, timeout) = (d.uri.clone(), d.addrs.clone(), d.config.clone(), d.now, d.timeout);
            let (current_time, run_connector, register_shutdown, inner) = (d.current_time.clone(), d.run_connector.clone(), d.register_shutdown.clone(), self.inner.clone());
            thread::spawn(move || {
                let d = ConnectionDetails { uri: &uri, addrs, config: &config, request_level: false, resolver: &DefaultResolver::default(), now, timeout, current_time, run_connector, register_shutdown };
                if let Ok(Some(t)) = inner.connect(&d, None) {
                    let _ = tx.send((t, Instant::now()));
                }
            });
        }
    }
}

/// A connection that is not used again once the server said on it that it is too busy.
/// It has not moved anything yet, so it is slow, and the next request would get it
/// instead of one that is up to speed.
struct Once {
    inner: Box<dyn Transport>,
    asked: bool,
    refused: bool,
}

impl std::fmt::Debug for Once {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.inner.fmt(f)
    }
}

impl Transport for Once {
    fn buffers(&mut self) -> &mut dyn Buffers {
        self.inner.buffers()
    }
    fn transmit_output(&mut self, amount: usize, timeout: NextTimeout) -> Result<(), ureq::Error> {
        self.asked = true;
        self.inner.transmit_output(amount, timeout)
    }
    fn await_input(&mut self, timeout: NextTimeout) -> Result<bool, ureq::Error> {
        let r = self.inner.await_input(timeout);
        if std::mem::take(&mut self.asked) {
            let said = self.inner.buffers().input();
            self.refused = said.starts_with(b"HTTP/1.1 503") || said.starts_with(b"HTTP/1.1 429");
        }
        r
    }
    fn is_open(&mut self) -> bool {
        !self.refused && self.inner.is_open()
    }
    fn is_tls(&self) -> bool {
        self.inner.is_tls()
    }
}

impl Connector<()> for Ahead {
    type Out = Box<dyn Transport>;

    fn connect(&self, d: &ConnectionDetails, _: Option<()>) -> Result<Option<Self::Out>, ureq::Error> {
        Ok(self.get(d)?.map(|inner| Box::new(Once { inner, asked: false, refused: false }) as Self::Out))
    }
}

impl Ahead {
    fn get(&self, d: &ConnectionDetails) -> Result<Option<Box<dyn Transport>>, ureq::Error> {
        if d.config.proxy().is_some() {
            return self.inner.connect(d, None);
        }
        let place = format!("{}://{}", d.uri.scheme_str().unwrap_or(""), d.uri.authority().map_or("", |a| a.as_str()));
        // Nobody else waits while this one does, so the lock goes first.
        let next = || self.ready.lock().unwrap().get_mut(&place).and_then(VecDeque::pop_front);
        while let Some(r) = next() {
            if let Ok((t, at)) = r.recv_timeout(Duration::from_secs(10)) && at.elapsed() < FRESH {
                return Ok(Some(t));
            }
        }
        let first = ON.with_borrow(|o| o.as_ref().is_some_and(|skip| d.uri.host() != Some(skip))) && !self.ready.lock().unwrap().contains_key(&place);
        // A simple server may serve one connection at a time, the first to arrive. That must be
        // the one that asks. It costs nothing: the others have until the answer to get ready.
        if first && d.needs_tls() {
            self.open(d, &place);
        }
        let t = self.inner.connect(d, None);
        if first && !d.needs_tls() && matches!(t, Ok(Some(_))) {
            self.open(d, &place);
        }
        t
    }
}
