//! The local webhook (#284): `POST http://127.0.0.1:<port>/hook/<job>`, for programs on this
//! computer (a build script, `gh webhook forward`). It listens on the loopback address only. A
//! call counts when its body is signed with the job's secret as GitHub signs its webhooks
//! (`X-Hub-Signature-256: sha256=<HMAC-SHA256 of the body>`); the compare takes the same time
//! for every wrong one. What it costs to be called by anyone else is bounded: headers, body,
//! time and calls a minute all have a limit. This file knows HTTP and the signature; which
//! jobs there are and what a call starts is the [`Receiver`]'s.

use std::collections::{HashMap, VecDeque};
use std::io::{Read, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use hmac::{Hmac, KeyInit, Mac};
use sha2::{Digest, Sha256};

pub const BODY_MAX: usize = 256 * 1024;
const HEAD_MAX: usize = 16 * 1024;
const TIME_MAX: Duration = Duration::from_secs(10);
/// Calls answered at the same time, and a minute (for each job, and for unknown addresses).
const AT_ONCE: usize = 8;
const PER_MINUTE: usize = 60;
/// Where a port is looked for: below the range systems hand out to outgoing connections.
const PORTS: std::ops::Range<u16> = 28_470..28_570;
const DELIVERY_MAX: usize = 128;

/// What the job form shows of a job's webhook.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hook {
    pub address: String,
    pub secret: String,
}

/// A call whose signature was right.
#[derive(Debug, PartialEq, Eq)]
pub struct Call {
    /// The sender's id for it, or one made from the body: the same call twice is one event.
    pub delivery: String,
    /// `X-GitHub-Event`, or empty.
    pub name: String,
    pub body: String,
}

/// What became of a call that was signed right.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Taken {
    Yes,
    /// This delivery came before.
    Again,
    /// Too many already wait; the sender may try later.
    Full,
    /// It could not be saved, so it does not count.
    Failed,
}

/// The jobs' side of the listener. Called from its threads.
pub trait Receiver: Send + Sync + 'static {
    /// The secret of a job that waits for calls now; None: no such job.
    fn secret(&self, job: &str) -> Option<String>;
    fn take(&self, job: &str, call: Call) -> Taken;
    /// A call was refused. `job`: only when there is such a job; never anything the caller
    /// wrote.
    fn refused(&self, job: Option<&str>, why: &'static str);
}

/// 32 random bytes as hex.
pub fn new_secret() -> Result<String, String> {
    let mut b = [0u8; 32];
    getrandom::fill(&mut b).map_err(|e| format!("No random numbers: {e}"))?;
    Ok(b.iter().map(|b| format!("{b:02x}")).collect())
}

/// A port nobody listens on, or None when the whole range is taken. From a random place on: a
/// second copy of the app (another user's) looks elsewhere.
pub fn free_port() -> Option<u16> {
    let mut b = [0u8; 2];
    let _ = getrandom::fill(&mut b);
    let from = u16::from_le_bytes(b) % PORTS.len() as u16;
    let (low, high) = (
        PORTS.start..PORTS.start + from,
        PORTS.start + from..PORTS.end,
    );
    high.chain(low).find(|p| bind(*p).is_ok())
}

pub fn address(port: u16, job: &str) -> String {
    format!("http://127.0.0.1:{port}/hook/{job}")
}

fn bind(port: u16) -> std::io::Result<TcpListener> {
    TcpListener::bind((Ipv4Addr::LOCALHOST, port))
}

fn hmac(secret: &str, body: &[u8]) -> Hmac<Sha256> {
    let mut mac = Hmac::<Sha256>::new_from_slice(secret.as_bytes()).expect("any key length");
    mac.update(body);
    mac
}

/// `sha256=<64 hex>` of the body with the secret, compared in constant time.
pub fn signed(secret: &str, body: &[u8], header: &str) -> bool {
    let Some(hex) = header.trim().strip_prefix("sha256=") else {
        return false;
    };
    if secret.is_empty() || hex.len() != 64 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return false;
    }
    let sum: Vec<u8> = (0..64)
        .step_by(2)
        .filter_map(|i| u8::from_str_radix(&hex[i..i + 2], 16).ok())
        .collect();
    hmac(secret, body).verify_slice(&sum).is_ok()
}

/// The listener, until dropped.
pub struct Server {
    pub port: u16,
    stop: Arc<AtomicBool>,
}

impl Server {
    pub fn start(port: u16, to: Arc<dyn Receiver>) -> std::io::Result<Server> {
        let listener = bind(port)?;
        let port = listener.local_addr()?.port();
        let stop = Arc::new(AtomicBool::new(false));
        let (stopped, now) = (stop.clone(), Arc::new(AtomicUsize::new(0)));
        let calls: Arc<Mutex<Calls>> = Arc::default();
        std::thread::Builder::new()
            .name("webhook".into())
            .spawn(move || {
                for stream in listener.incoming() {
                    if stopped.load(Ordering::Relaxed) {
                        return;
                    }
                    let Ok(stream) = stream else {
                        // Out of file handles: don't spin on it.
                        std::thread::sleep(Duration::from_millis(100));
                        continue;
                    };
                    if now.load(Ordering::Relaxed) >= AT_ONCE {
                        continue;
                    }
                    now.fetch_add(1, Ordering::Relaxed);
                    let (to, calls, guard) = (to.clone(), calls.clone(), Busy(now.clone()));
                    let _ = std::thread::Builder::new()
                        .name("webhook-call".into())
                        .spawn(move || {
                            let _guard = guard;
                            answer(stream, &*to, &calls);
                        });
                }
            })?;
        Ok(Server { port, stop })
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        // Wakes the listener, which then ends.
        let to = SocketAddr::from((Ipv4Addr::LOCALHOST, self.port));
        let _ = TcpStream::connect_timeout(&to, Duration::from_millis(200));
    }
}

/// Counts one call less when it ends, however it ends.
struct Busy(Arc<AtomicUsize>);

impl Drop for Busy {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::Relaxed);
    }
}

/// The times of the last minute's calls, by job ("" for addresses that are none).
type Calls = HashMap<String, VecDeque<Instant>>;

/// Whether one more call of this job is fine now; counts it.
fn allowed(calls: &Mutex<Calls>, job: &str, now: Instant) -> bool {
    let mut calls = calls.lock().unwrap_or_else(PoisonError::into_inner);
    let last = calls.entry(job.to_string()).or_default();
    while last
        .front()
        .is_some_and(|t| now.duration_since(*t) >= Duration::from_secs(60))
    {
        last.pop_front();
    }
    if last.len() >= PER_MINUTE {
        return false;
    }
    last.push_back(now);
    true
}

struct Head {
    method: String,
    path: String,
    headers: Vec<(String, String)>,
}

impl Head {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(k, _)| k == name)
            .map(|(_, v)| v.as_str())
    }
}

/// A refusal: status, and the reason for the log.
type Refusal = (u16, &'static str);

fn answer(mut stream: TcpStream, to: &dyn Receiver, calls: &Mutex<Calls>) {
    let deadline = Instant::now() + TIME_MAX;
    let _ = stream.set_write_timeout(Some(Duration::from_secs(2)));
    let mut job = None;
    let status = match call(&mut stream, to, calls, deadline, &mut job) {
        Ok(Taken::Yes) => 202,
        Ok(Taken::Again) => 200,
        Ok(Taken::Full) => 503,
        Ok(Taken::Failed) => 500,
        Err((status, why)) => {
            to.refused(job.as_deref(), why);
            status
        }
    };
    let (reason, text) = match status {
        200 => ("OK", "already received"),
        202 => ("Accepted", "accepted"),
        400 => ("Bad Request", "bad request"),
        405 => ("Method Not Allowed", "use POST"),
        408 => ("Request Timeout", "too slow"),
        411 => ("Length Required", "send a Content-Length"),
        413 => ("Content Too Large", "too large"),
        429 => ("Too Many Requests", "too many calls"),
        500 => ("Internal Server Error", "could not save it"),
        503 => ("Service Unavailable", "too many wait"),
        // The same for a wrong address and a wrong signature: it says nothing about either.
        _ => ("Unauthorized", "unknown address or wrong signature"),
    };
    let _ = write!(
        stream,
        "HTTP/1.1 {status} {reason}\r\nContent-Type: text/plain\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{text}\n",
        text.len() + 1
    );
    let _ = stream.flush();
}

/// Reads and checks one call. `job` is set once the address is known to be a job's.
fn call(
    stream: &mut TcpStream,
    to: &dyn Receiver,
    calls: &Mutex<Calls>,
    deadline: Instant,
    job: &mut Option<String>,
) -> Result<Taken, Refusal> {
    let mut buf = Vec::new();
    let end = loop {
        if let Some(at) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            break at;
        }
        if buf.len() > HEAD_MAX {
            return Err((400, "headers too large"));
        }
        read_more(stream, &mut buf, deadline)?;
    };
    let head = parse_head(&buf[..end]).ok_or((400, "not a readable request"))?;
    let id = head.path.strip_prefix("/hook/").unwrap_or("");
    let secret = to.secret(id);
    if !allowed(calls, secret.as_ref().map_or("", |_| id), Instant::now()) {
        *job = secret.map(|_| id.to_string());
        return Err((429, "too many calls"));
    }
    let secret = secret.ok_or((401, "no job at this address"))?;
    *job = Some(id.to_string());
    if head.method != "POST" {
        return Err((405, "not a POST"));
    }
    let length: usize = head
        .header("content-length")
        .ok_or((411, "no length"))?
        .parse()
        .map_err(|_| (400, "not a readable request"))?;
    if length > BODY_MAX {
        return Err((413, "body too large"));
    }
    let mut body = buf.split_off(end + 4);
    if body.len() < length && head.header("expect").is_some() {
        let _ = stream.write_all(b"HTTP/1.1 100 Continue\r\n\r\n");
    }
    while body.len() < length {
        read_more(stream, &mut body, deadline)?;
    }
    body.truncate(length);
    let signature = head.header("x-hub-signature-256").unwrap_or("");
    if signature.is_empty() {
        return Err((401, "no signature"));
    }
    if !signed(&secret, &body, signature) {
        return Err((401, "wrong signature"));
    }
    let name = head.header("x-github-event").unwrap_or("");
    // GitHub's test call when a webhook is made.
    if name == "ping" {
        return Ok(Taken::Again);
    }
    let sent_id = ["x-github-delivery", "x-delivery-id", "idempotency-key"]
        .iter()
        .find_map(|h| head.header(h))
        .filter(|d| (1..=DELIVERY_MAX).contains(&d.len()));
    let delivery = match sent_id {
        Some(d) => format!("id:{d}"),
        None => {
            let sum = Sha256::digest(&body);
            let hex: String = sum.iter().map(|b| format!("{b:02x}")).collect();
            format!("body:{hex}")
        }
    };
    let body = String::from_utf8(body).map_err(|_| (400, "body is not text"))?;
    Ok(to.take(
        id,
        Call {
            delivery,
            name: name.chars().take(60).collect(),
            body,
        },
    ))
}

/// More of the request, at most until the deadline.
fn read_more(stream: &mut TcpStream, buf: &mut Vec<u8>, deadline: Instant) -> Result<(), Refusal> {
    let left = deadline.saturating_duration_since(Instant::now());
    if left.is_zero() {
        return Err((408, "too slow"));
    }
    let _ = stream.set_read_timeout(Some(left));
    let mut chunk = [0u8; 8192];
    match stream.read(&mut chunk) {
        Ok(0) => Err((400, "ended early")),
        Ok(n) => {
            buf.extend_from_slice(&chunk[..n]);
            Ok(())
        }
        Err(e) if e.kind() == std::io::ErrorKind::Interrupted => Ok(()),
        Err(_) => Err((408, "too slow")),
    }
}

/// The request line and headers; None when they can't be read one way only.
fn parse_head(bytes: &[u8]) -> Option<Head> {
    let text = std::str::from_utf8(bytes).ok()?;
    let mut lines = text.split("\r\n");
    let mut first = lines.next()?.split(' ');
    let (method, target, version) = (first.next()?, first.next()?, first.next()?);
    if first.next().is_some() || !version.starts_with("HTTP/1.") {
        return None;
    }
    let mut headers: Vec<(String, String)> = Vec::new();
    for l in lines {
        let (k, v) = l.split_once(':')?;
        let k = k.to_ascii_lowercase();
        let single = matches!(k.as_str(), "content-length" | "x-hub-signature-256");
        if k == "transfer-encoding" || (single && headers.iter().any(|(h, _)| *h == k)) {
            return None;
        }
        headers.push((k, v.trim().to_string()));
    }
    Some(Head {
        method: method.into(),
        path: target.split('?').next().unwrap_or("").into(),
        headers,
    })
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;

    /// The header a sender with this secret adds.
    pub fn sign(secret: &str, body: &[u8]) -> String {
        let sum = hmac(secret, body).finalize().into_bytes();
        let hex: String = sum.iter().map(|b| format!("{b:02x}")).collect();
        format!("sha256={hex}")
    }

    /// Sends a request, whole; the status it got.
    pub fn send(port: u16, request: &[u8]) -> u16 {
        let mut s = TcpStream::connect((Ipv4Addr::LOCALHOST, port)).unwrap();
        s.set_read_timeout(Some(Duration::from_secs(15))).unwrap();
        s.write_all(request).unwrap();
        let mut out = String::new();
        let _ = s.read_to_string(&mut out);
        out.split(' ').nth(1).map_or(0, |c| c.parse().unwrap_or(0))
    }

    pub fn post(port: u16, job: &str, headers: &str, body: &str) -> u16 {
        send(
            port,
            format!(
                "POST /hook/{job} HTTP/1.1\r\nHost: x\r\nContent-Length: {}\r\n{headers}\r\n{body}",
                body.len()
            )
            .as_bytes(),
        )
    }

    #[derive(Default)]
    struct Jobs {
        taken: Mutex<Vec<Call>>,
        refused: Mutex<Vec<(Option<String>, &'static str)>>,
    }

    impl Receiver for Jobs {
        fn secret(&self, job: &str) -> Option<String> {
            (job == "j-1").then(|| "s3cret".into())
        }
        fn take(&self, _: &str, call: Call) -> Taken {
            self.taken.lock().unwrap().push(call);
            Taken::Yes
        }
        fn refused(&self, job: Option<&str>, why: &'static str) {
            self.refused
                .lock()
                .unwrap()
                .push((job.map(Into::into), why));
        }
    }

    fn server() -> (Arc<Jobs>, Server) {
        let jobs = Arc::new(Jobs::default());
        let server = Server::start(0, jobs.clone()).unwrap();
        (jobs, server)
    }

    #[test]
    fn github_s_own_example_verifies() {
        // docs.github.com, "Validating webhook deliveries".
        let sum = "sha256=757107ea0eb2509fc211221cce984b8a37570b6d7586c22c46f4379c8b043e17";
        let secret = "It's a Secret to Everybody";
        assert!(signed(secret, b"Hello, World!", sum));
        assert!(!signed(secret, b"Hello, World?", sum));
        assert!(!signed("other", b"Hello, World!", sum));
        for bad in ["", "sha256=", &sum[7..], &sum[..70], "sha1=00"] {
            assert!(!signed(secret, b"Hello, World!", bad), "{bad}");
        }
        assert!(
            !signed("", b"x", &sign("", b"x")),
            "no secret signs nothing"
        );
    }

    #[test]
    fn a_signed_call_is_taken_and_anything_else_refused() {
        let (jobs, s) = server();
        let ok = |body: &str| {
            format!(
                "X-Hub-Signature-256: {}\r\n",
                sign("s3cret", body.as_bytes())
            )
        };
        let with_id = format!(
            "{}X-GitHub-Delivery: d1\r\nX-GitHub-Event: push\r\n",
            ok("{}")
        );
        assert_eq!(post(s.port, "j-1", &with_id, "{}"), 202);
        assert_eq!(post(s.port, "j-1", &ok("plain"), "plain"), 202);
        {
            let taken = jobs.taken.lock().unwrap();
            assert_eq!(
                (taken[0].delivery.as_str(), taken[0].name.as_str()),
                ("id:d1", "push")
            );
            assert!(taken[1].delivery.starts_with("body:") && taken[1].body == "plain");
        }
        assert!(jobs.refused.lock().unwrap().is_empty());

        let wrong = format!("X-Hub-Signature-256: {}\r\n", sign("guess", b"TOP SECRET"));
        assert_eq!(post(s.port, "j-1", &wrong, "TOP SECRET"), 401);
        assert_eq!(post(s.port, "j-1", "", "x"), 401);
        assert_eq!(post(s.port, "j-2", &ok("x"), "x"), 401);
        assert_eq!(send(s.port, b"GET /hook/j-1 HTTP/1.1\r\n\r\n"), 405);
        assert_eq!(send(s.port, b"POST /hook/j-1 HTTP/1.1\r\n\r\n"), 411);
        let big = format!(
            "POST /hook/j-1 HTTP/1.1\r\nContent-Length: {}\r\n\r\n",
            BODY_MAX + 1
        );
        assert_eq!(send(s.port, big.as_bytes()), 413);
        let twice = "POST /hook/j-1 HTTP/1.1\r\nContent-Length: 1\r\nContent-Length: 9\r\n\r\nx";
        assert_eq!(send(s.port, twice.as_bytes()), 400);
        let ping = format!("{}X-GitHub-Event: ping\r\n", ok("z"));
        assert_eq!(post(s.port, "j-1", &ping, "z"), 200);
        let why: Vec<_> = jobs.refused.lock().unwrap().clone();
        let job = || Some("j-1".to_string());
        assert_eq!(
            why,
            [
                (job(), "wrong signature"),
                (job(), "no signature"),
                (None, "no job at this address"),
                (job(), "not a POST"),
                (job(), "no length"),
                (job(), "body too large"),
                (None, "not a readable request"),
            ]
        );
        assert_eq!(jobs.taken.lock().unwrap().len(), 2);
    }

    #[test]
    fn a_minute_takes_so_many_calls_and_no_more() {
        let calls = Mutex::default();
        let t = Instant::now();
        assert!((0..PER_MINUTE).all(|_| allowed(&calls, "a", t)));
        assert!(!allowed(&calls, "a", t));
        assert!(allowed(&calls, "b", t), "each job has its own");
        assert!(allowed(&calls, "a", t + Duration::from_secs(60)));
    }

    #[test]
    fn it_listens_on_this_computer_only_and_stops() {
        let (_, s) = server();
        let port = s.port;
        assert!(bind(port).is_err());
        drop(s);
        // The port is free again shortly after.
        let free = (0..50).any(|_| {
            std::thread::sleep(Duration::from_millis(20));
            bind(port).is_ok()
        });
        assert!(free);
    }

    #[test]
    fn secrets_differ() {
        let a = new_secret().unwrap();
        assert!(a.len() == 64 && a != new_secret().unwrap());
    }
}
