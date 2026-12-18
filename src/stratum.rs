//! XMRig-style stratum JSON-RPC client over plain TCP (no TLS: std has none and the crate takes no dependencies).
use crate::json::{self, J};
use crate::vectors::unhex;
use std::io::{BufRead, BufReader, Write};
use std::net::TcpStream;
use std::sync::mpsc::Sender;
use std::time::{Duration, Instant};

pub const MAX_LINE_BYTES: usize = 64 * 1024;

#[derive(Debug, Clone, Copy)]
pub struct Timeouts {
    pub connect: Duration,
    pub login: Duration,
    pub read_tick: Duration,
    pub write: Duration,
    pub rpc_reply: Duration,
    pub idle_silence: Duration,
}

impl Default for Timeouts {
    fn default() -> Self {
        Timeouts {
            connect: Duration::from_secs(10),
            login: Duration::from_secs(15),
            read_tick: Duration::from_secs(2),
            write: Duration::from_secs(10),
            rpc_reply: Duration::from_secs(30),
            idle_silence: Duration::from_secs(90),
        }
    }
}

#[derive(Debug, Clone)]
pub struct PoolJob {
    pub job_id: String,
    pub blob: Vec<u8>,
    pub target: u64,
    pub difficulty: f64,
    pub seed: Vec<u8>,
    pub height: u64,
}

#[derive(Debug)]
pub enum Event {
    Job(PoolJob),
    BadJob(String),
    /// (request id, accepted, error text)
    Reply(u64, bool, String),
    Closed(String),
}

/// 8 hex chars: compact 32-bit target (XMRig convention); 16 hex: little-endian u64.
pub fn parse_target(hex: &str) -> Option<u64> {
    let b = unhex_checked(hex)?;
    if b.len() == 4 {
        let t = u32::from_le_bytes(b[..4].try_into().ok()?) as u64;
        if t == 0 { return None; }
        Some(u64::MAX / (0xFFFF_FFFFu64 / t))
    } else if b.len() == 8 {
        let t = u64::from_le_bytes(b[..8].try_into().ok()?);
        if t == 0 { None } else { Some(t) }
    } else {
        None
    }
}

fn unhex_checked(s: &str) -> Option<Vec<u8>> {
    if s.len() % 2 != 0 || !s.bytes().all(|c| c.is_ascii_hexdigit()) { return None; }
    Some(unhex(s))
}

pub fn parse_job(j: &J) -> Result<PoolJob, String> {
    let job_id_raw = j.get("job_id").and_then(|x| x.str()).ok_or("missing job_id")?;
    if job_id_raw.is_empty() || job_id_raw.len() > 128 {
        return Err("invalid job_id length".into());
    }
    let target_s = j.get("target").and_then(|x| x.str()).ok_or("missing target")?;
    let target = parse_target(target_s).ok_or("invalid target hex")?;
    let blob_s = j.get("blob").and_then(|x| x.str()).ok_or("missing blob")?;
    let blob = unhex_checked(blob_s).ok_or("invalid blob hex")?;
    if blob.len() < crate::miner::NONCE_OFFSET + 4 || blob.len() > 1024 {
        return Err(format!("invalid blob length {} bytes", blob.len()));
    }
    let seed_s = j.get("seed_hash").and_then(|x| x.str()).unwrap_or("");
    let seed = unhex_checked(seed_s).ok_or("invalid seed_hash hex")?;
    if seed.is_empty() {
        return Err("missing seed_hash".into());
    }
    let height = j
        .get("height")
        .and_then(|x| x.num())
        .filter(|n| n.is_finite() && *n >= 0.0)
        .unwrap_or(0.0) as u64;
    Ok(PoolJob {
        job_id: job_id_raw.to_string(),
        blob,
        target,
        difficulty: u64::MAX as f64 / target.max(1) as f64,
        seed,
        height,
    })
}

pub fn build_login_req(id: u64, login: &str, pass: &str) -> String {
    format!(
        "{{\"id\":{},\"jsonrpc\":\"2.0\",\"method\":\"login\",\"params\":{{\"login\":{},\"pass\":{},\"agent\":{},\"algo\":[\"rx/0\"]}}}}\n",
        id,
        json::quote(login),
        json::quote(pass),
        json::quote(concat!("hartii-rx/", env!("CARGO_PKG_VERSION")))
    )
}

/// Exponential reconnect backoff (2s .. 60s) that only resets once a session proves healthy.
pub struct Backoff {
    pub cur_sec: u64,
    pub min_sec: u64,
    pub max_sec: u64,
    pub stable_after: Duration,
}

impl Backoff {
    pub fn new(min_sec: u64, max_sec: u64, stable_after: Duration) -> Self {
        Backoff { cur_sec: min_sec, min_sec, max_sec, stable_after }
    }
    pub fn on_connected(&mut self) {
        // Do not reset backoff immediately upon TCP/login: wait until session proves stable.
    }
    pub fn check_stable(&mut self, elapsed: Duration, has_valid_job: bool, rpc_confirmed: bool) -> bool {
        if (has_valid_job && elapsed >= self.stable_after) || rpc_confirmed {
            self.cur_sec = self.min_sec;
            true
        } else {
            false
        }
    }
    pub fn next_delay(&mut self) -> u64 {
        let d = self.cur_sec;
        self.cur_sec = (self.cur_sec * 2).min(self.max_sec);
        d
    }
}

/// Tracks in-flight submit & keepalive RPC deadlines and pool receive silence.
pub struct RpcTracker {
    pub submits: std::collections::HashMap<u64, Instant>,
    pub pings: std::collections::HashMap<u64, Instant>,
    pub last_rx: Instant,
}

impl RpcTracker {
    pub fn new(now: Instant) -> Self {
        RpcTracker {
            submits: std::collections::HashMap::new(),
            pings: std::collections::HashMap::new(),
            last_rx: now,
        }
    }
    pub fn record_submit(&mut self, id: u64, now: Instant) {
        self.submits.insert(id, now);
    }
    pub fn record_ping(&mut self, id: u64, now: Instant) {
        self.pings.insert(id, now);
    }
    pub fn record_rx(&mut self, now: Instant) {
        self.last_rx = now;
    }
    /// Returns `Some(true)` if reply was for a share submit, `Some(false)` if for a keepalive ping, `None` if unknown id.
    pub fn handle_reply(&mut self, id: u64, now: Instant) -> Option<bool> {
        self.last_rx = now;
        if self.submits.remove(&id).is_some() {
            Some(true)
        } else if self.pings.remove(&id).is_some() {
            Some(false)
        } else {
            None
        }
    }
    pub fn check_timeouts(&self, now: Instant, t: &Timeouts) -> Result<(), &'static str> {
        if self.submits.values().any(|&sent| now.saturating_duration_since(sent) > t.rpc_reply) {
            return Err("share submit timed out without pool reply");
        }
        if self.pings.values().any(|&sent| now.saturating_duration_since(sent) > t.rpc_reply) {
            return Err("keepalive timed out without pool reply");
        }
        if now.saturating_duration_since(self.last_rx) > t.idle_silence {
            return Err("pool silent beyond idle timeout");
        }
        Ok(())
    }
}

enum PollErr {
    Eof,
    TooLong,
    Io(String),
}

fn parse_rpc_id(v: &J) -> Option<u64> {
    const MAX_SAFE_INT: f64 = 9_007_199_254_740_992.0; // 2^53
    let n = v.num()?;
    if n.is_finite() && n >= 0.0 && n <= MAX_SAFE_INT && n.fract() == 0.0 {
        Some(n as u64)
    } else {
        None
    }
}

fn parse_reply(m: &J) -> Option<(u64, bool, String)> {
    let id = m.get("id").and_then(parse_rpc_id)?;
    let err = m
        .get("error")
        .filter(|e| !e.is_null())
        .map(|e| json::sanitize_terminal(e.get("message").and_then(|x| x.str()).unwrap_or("error"), 160));
    let (status_ok, status_err) = match &err {
        Some(_) => (false, None),
        None => match m.get("result") {
            Some(J::Obj(_)) => match m.get("result").and_then(|r| r.get("status")) {
                None => (true, None),
                Some(J::Str(s)) if s == "OK" || s == "KEEPALIVED" => (true, None),
                Some(J::Str(s)) => (false, Some(json::sanitize_terminal(s, 160))),
                Some(_) => (false, Some("malformed pool reply: invalid status".to_string())),
            },
            _ => (false, Some("malformed pool reply: missing result object".to_string())),
        },
    };
    let ok = err.is_none() && status_ok;
    let msg = err.or(status_err).unwrap_or_default();
    Some((id, ok, msg))
}

/// Read up to one `\n`-terminated line without losing partial bytes across `WouldBlock`/`TimedOut`
/// ticks and enforcing `max_len` strictly before growing the buffer.
fn poll_line<R: BufRead>(rd: &mut R, pending: &mut Vec<u8>, max_len: usize) -> Result<Option<String>, PollErr> {
    loop {
        let (found_nl, take_n, too_long) = match rd.fill_buf() {
            Ok(&[]) => return Err(PollErr::Eof),
            Ok(chunk) => {
                let (found_nl, n) = match chunk.iter().position(|&b| b == b'\n') {
                    Some(pos) => (true, pos + 1),
                    None => (false, chunk.len()),
                };
                let too_long = pending.len().saturating_add(n) > max_len;
                if !too_long {
                    pending.extend_from_slice(&chunk[..n]);
                }
                (found_nl, n, too_long)
            }
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock || e.kind() == std::io::ErrorKind::TimedOut => {
                return Ok(None);
            }
            Err(e) => return Err(PollErr::Io(e.to_string())),
        };
        rd.consume(take_n);
        if too_long {
            pending.clear();
            return Err(PollErr::TooLong);
        }
        if found_nl {
            let bytes = std::mem::take(pending);
            let s = String::from_utf8(bytes).map_err(|_| PollErr::Io("pool sent invalid UTF-8".into()))?;
            return Ok(Some(s));
        }
    }
}

fn connect_tcp_timeout(host: &str, port: u16, timeout: Duration) -> Result<TcpStream, String> {
    use std::net::ToSocketAddrs;
    let addrs: Vec<_> = (host, port)
        .to_socket_addrs()
        .map_err(|e| format!("resolve {}:{}: {}", json::sanitize_terminal(host, 96), port, json::sanitize_terminal(&e.to_string(), 120)))?
        .collect();
    if addrs.is_empty() {
        return Err(format!("resolve {}:{}: no addresses", json::sanitize_terminal(host, 96), port));
    }
    let mut last_err = String::from("connect failed");
    for addr in addrs {
        match TcpStream::connect_timeout(&addr, timeout) {
            Ok(s) => return Ok(s),
            Err(e) => last_err = format!("connect {}: {}", addr, json::sanitize_terminal(&e.to_string(), 120)),
        }
    }
    Err(last_err)
}

pub struct Stratum {
    w: TcpStream,
    next_id: u64,
    pub session: String,
}

impl Stratum {
    pub fn connect(host: &str, port: u16, login: &str, pass: &str, tx: Sender<Event>) -> Result<Stratum, String> {
        Self::connect_with_timeouts(host, port, login, pass, tx, Timeouts::default())
    }

    /// Connect with explicit connect/login/read/write timeouts, bounded 64 KiB line reader, and sanitized pool strings.
    pub fn connect_with_timeouts(host: &str, port: u16, login: &str, pass: &str, tx: Sender<Event>, timeouts: Timeouts) -> Result<Stratum, String> {
        let s = connect_tcp_timeout(host, port, timeouts.connect)?;
        s.set_nodelay(true).ok();
        s.set_write_timeout(Some(timeouts.write)).ok();
        let login_tick = timeouts.read_tick.min(timeouts.login).max(Duration::from_millis(20));
        s.set_read_timeout(Some(login_tick)).ok();
        let r = s.try_clone().map_err(|e| json::sanitize_terminal(&e.to_string(), 120))?;
        let _ = r.set_read_timeout(Some(login_tick));
        let mut st = Stratum { w: s, next_id: 1, session: String::new() };
        let req = build_login_req(st.next_id, login, pass);
        st.next_id += 1;
        st.w.write_all(req.as_bytes()).map_err(|e| json::sanitize_terminal(&e.to_string(), 120))?;

        let mut rd = BufReader::new(r);
        let mut pending_buf = Vec::with_capacity(1024);
        let deadline = Instant::now() + timeouts.login;
        loop {
            if Instant::now() >= deadline {
                let _ = st.w.shutdown(std::net::Shutdown::Both);
                return Err(format!("pool login timed out after {:.1} s", timeouts.login.as_secs_f64()));
            }
            let line = match poll_line(&mut rd, &mut pending_buf, MAX_LINE_BYTES) {
                Ok(Some(l)) => l,
                Ok(None) => continue,
                Err(PollErr::Eof) => return Err("pool closed the connection during login".into()),
                Err(PollErr::TooLong) => {
                    let _ = st.w.shutdown(std::net::Shutdown::Both);
                    return Err("pool line too long (> 64 KiB) during login".into());
                }
                Err(PollErr::Io(e)) => return Err(json::sanitize_terminal(&e, 160)),
            };
            let m = match json::parse(line.trim()) { Some(m) => m, None => continue };
            if m.get("id").and_then(parse_rpc_id) == Some(1) {
                if let Some(e) = m.get("error") {
                    if !e.is_null() {
                        let msg = json::sanitize_terminal(e.get("message").and_then(|x| x.str()).unwrap_or("?"), 160);
                        return Err(format!("login rejected: {}", msg));
                    }
                }
                let res = m.get("result").ok_or("login reply has no result")?;
                let sess = res.get("id").and_then(|x| x.str()).ok_or("login reply missing session id")?;
                if sess.is_empty() {
                    return Err("login reply has empty session id".into());
                }
                st.session = sess.to_string();
                if let Some(job_j) = res.get("job") {
                    match parse_job(job_j) {
                        Ok(j) => { tx.send(Event::Job(j)).ok(); }
                        Err(why) => { tx.send(Event::BadJob(json::sanitize_terminal(&why, 160))).ok(); }
                    }
                }
                break;
            }
            if m.get("method").and_then(|x| x.str()) == Some("job") {
                if let Some(params) = m.get("params") {
                    match parse_job(params) {
                        Ok(j) => { tx.send(Event::Job(j)).ok(); }
                        Err(why) => { tx.send(Event::BadJob(json::sanitize_terminal(&why, 160))).ok(); }
                    }
                }
            }
        }
        let _ = rd.get_ref().set_read_timeout(Some(timeouts.read_tick.max(Duration::from_millis(20))));
        std::thread::spawn(move || {
            loop {
                let line = match poll_line(&mut rd, &mut pending_buf, MAX_LINE_BYTES) {
                    Ok(Some(l)) => l,
                    Ok(None) => continue,
                    Err(PollErr::Eof) => {
                        tx.send(Event::Closed("closed by pool".into())).ok();
                        return;
                    }
                    Err(PollErr::TooLong) => {
                        tx.send(Event::Closed("pool line too long (> 64 KiB)".into())).ok();
                        return;
                    }
                    Err(PollErr::Io(e)) => {
                        tx.send(Event::Closed(json::sanitize_terminal(&e, 160))).ok();
                        return;
                    }
                };
                let m = match json::parse(line.trim()) { Some(m) => m, None => continue };
                if m.get("method").and_then(|x| x.str()) == Some("job") {
                    match m.get("params").ok_or_else(|| "missing job params".to_string()).and_then(parse_job) {
                        Ok(j) => { tx.send(Event::Job(j)).ok(); }
                        Err(why) => { tx.send(Event::BadJob(json::sanitize_terminal(&why, 160))).ok(); }
                    }
                } else if let Some((id, ok, msg)) = parse_reply(&m) {
                    tx.send(Event::Reply(id, ok, msg)).ok();
                }
            }
        });
        Ok(st)
    }

    /// Submit a share; returns the request id (replies arrive as Event::Reply).
    pub fn submit(&mut self, job_id: &str, nonce: u32, result: &[u8; 32]) -> Result<u64, String> {
        let id = self.next_id;
        self.next_id += 1;
        let n = nonce.to_le_bytes();
        let req = format!(
            "{{\"id\":{},\"jsonrpc\":\"2.0\",\"method\":\"submit\",\"params\":{{\"id\":{},\"job_id\":{},\"nonce\":\"{}\",\"result\":\"{}\"}}}}\n",
            id, json::quote(&self.session), json::quote(job_id), crate::vectors::hex(&n), crate::vectors::hex(result)
        );
        self.w.write_all(req.as_bytes()).map_err(|e| json::sanitize_terminal(&e.to_string(), 120))?;
        Ok(id)
    }

    /// Send a keepalive ping; returns the request id so unanswered keepalives trigger RPC reply timeout.
    pub fn keepalive(&mut self) -> Result<u64, String> {
        let id = self.next_id;
        self.next_id += 1;
        let req = format!("{{\"id\":{},\"jsonrpc\":\"2.0\",\"method\":\"keepalived\",\"params\":{{\"id\":{}}}}}\n", id, json::quote(&self.session));
        self.w.write_all(req.as_bytes()).map_err(|e| json::sanitize_terminal(&e.to_string(), 120))?;
        Ok(id)
    }

    pub fn close(&self) {
        let _ = self.w.shutdown(std::net::Shutdown::Both);
    }
}

impl Drop for Stratum {
    fn drop(&mut self) {
        self.close();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;
    use std::sync::mpsc::channel;

    #[test]
    fn parse_target_vectors_and_zero_u64_rejection() {
        assert_eq!(parse_target("b88d0600"), Some(1844674407370955));
        assert_eq!(parse_target("ffffffff"), Some(u64::MAX));
        assert_eq!(parse_target("0100000000000000"), Some(1));
        for bad in ["", "00000000", "0000000000000000", "abc", "zzzzzzzz", "1122"] {
            assert_eq!(parse_target(bad), None, "target {:?} must be rejected", bad);
        }
    }

    #[test]
    fn login_request_uses_cargo_pkg_version() {
        let req = build_login_req(1, "44wallet", "worker1");
        let expected_agent = concat!("hartii-rx/", env!("CARGO_PKG_VERSION"));
        assert!(req.contains(expected_agent), "login agent mismatch: {}", req);
    }

    #[test]
    fn login_times_out_against_silent_pool() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let srv = std::thread::spawn(move || {
            let (_sock, _) = listener.accept().unwrap();
            std::thread::sleep(Duration::from_millis(1200));
        });
        let (tx, _rx) = channel();
        let t0 = Instant::now();
        let mut to = Timeouts::default();
        to.login = Duration::from_millis(200);
        to.read_tick = Duration::from_millis(50);
        let res = Stratum::connect_with_timeouts("127.0.0.1", port, "w", "p", tx, to);
        let elapsed = t0.elapsed();
        let _ = srv.join();
        assert!(res.is_err(), "silent pool login must error");
        assert!(elapsed < Duration::from_millis(750), "login did not enforce 200ms timeout (took {:?})", elapsed);
    }

    #[test]
    fn oversized_line_over_64kib_rejected_in_login_and_reader() {
        // 1. Oversized line during login
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let srv = std::thread::spawn(move || {
            let (mut sock, _) = listener.accept().unwrap();
            let big = vec![b'a'; MAX_LINE_BYTES + 4096];
            let _ = sock.write_all(&big);
            std::thread::sleep(Duration::from_millis(300));
        });
        let (tx, _rx) = channel();
        let err = match Stratum::connect_with_timeouts("127.0.0.1", port, "w", "p", tx, Timeouts::default()) {
            Ok(_) => panic!("oversized login line must fail"),
            Err(e) => e,
        };
        let _ = srv.join();
        assert!(err.contains("64 KiB") || err.contains("too long"), "unexpected error: {}", err);

        // 2. Oversized line after login in reader thread
        let listener2 = TcpListener::bind("127.0.0.1:0").unwrap();
        let port2 = listener2.local_addr().unwrap().port();
        let srv2 = std::thread::spawn(move || {
            let (mut sock, _) = listener2.accept().unwrap();
            let mut br = BufReader::new(sock.try_clone().unwrap());
            let mut l = String::new();
            let _ = br.read_line(&mut l);
            let _ = sock.write_all(b"{\"id\":1,\"jsonrpc\":\"2.0\",\"error\":null,\"result\":{\"id\":\"s1\",\"status\":\"OK\"}}\n");
            let big = vec![b'x'; MAX_LINE_BYTES + 4096];
            let _ = sock.write_all(&big);
            std::thread::sleep(Duration::from_millis(300));
        });
        let (tx2, rx2) = channel();
        let st = Stratum::connect_with_timeouts("127.0.0.1", port2, "w", "p", tx2, Timeouts::default()).expect("login ok");
        let ev = rx2.recv_timeout(Duration::from_secs(2)).expect("expected Closed event on oversized line");
        st.close();
        let _ = srv2.join();
        match ev {
            Event::Closed(why) => assert!(why.contains("64 KiB") || why.contains("too long"), "unexpected close reason: {}", why),
            other => panic!("expected Event::Closed, got {:?}", other),
        }
    }

    #[test]
    fn rpc_tracker_detects_unanswered_submits_pings_and_silence() {
        let t0 = Instant::now();
        let mut to = Timeouts::default();
        to.rpc_reply = Duration::from_secs(30);
        to.idle_silence = Duration::from_secs(90);

        let mut tr = RpcTracker::new(t0);
        tr.record_submit(2, t0);
        assert!(tr.check_timeouts(t0 + Duration::from_secs(10), &to).is_ok());
        assert!(tr.check_timeouts(t0 + Duration::from_secs(31), &to).is_err(), "31s unanswered submit must time out");

        assert_eq!(tr.handle_reply(2, t0 + Duration::from_secs(5)), Some(true));
        tr.record_ping(3, t0 + Duration::from_secs(35));
        assert!(tr.check_timeouts(t0 + Duration::from_secs(66), &to).is_err(), "31s unanswered keepalive must time out");
        assert_eq!(tr.handle_reply(3, t0 + Duration::from_secs(40)), Some(false));

        assert!(tr.check_timeouts(t0 + Duration::from_secs(131), &to).is_err(), "91s silence must time out");
    }

    #[test]
    fn backoff_escalates_on_rapid_disconnects_until_session_is_stable() {
        let mut b = Backoff::new(2, 60, Duration::from_secs(30));
        // Rapid login + 200ms flap must NOT reset backoff!
        let mut delays = Vec::new();
        for _ in 0..5 {
            b.on_connected();
            assert!(!b.check_stable(Duration::from_millis(200), true, false));
            delays.push(b.next_delay());
        }
        assert_eq!(delays, vec![2, 4, 8, 16, 32], "rapid disconnects must escalate backoff");

        // Once a session runs >= 30s with a valid job (or gets RPC confirmation), backoff resets to 2s
        assert!(b.check_stable(Duration::from_secs(31), true, false));
        assert_eq!(b.next_delay(), 2);
    }

    #[test]
    fn parse_job_rejects_short_blob_and_sanitizes_pool_messages() {
        // Blob with only 4 bytes (< NONCE_OFFSET + 4 = 43 bytes) must be rejected
        let short_json = json::parse(r#"{"job_id":"j1","blob":"01020304","target":"b88d0600","seed_hash":"0000000000000000000000000000000000000000000000000000000000000000"}"#).unwrap();
        assert!(parse_job(&short_json).is_err(), "short 4-byte blob must be rejected");

        let valid_blob = "07".repeat(76);
        let valid_seed = "ab".repeat(32);
        let ok_json = json::parse(&format!(
            r#"{{"job_id":"j2","blob":"{}","target":"b88d0600","seed_hash":"{}","height":123}}"#,
            valid_blob, valid_seed
        )).unwrap();
        let pj = parse_job(&ok_json).expect("76-byte blob job must parse");
        assert_eq!(pj.job_id, "j2");
        assert_eq!(pj.height, 123);

        // End-to-end loopback fake pool: login -> job -> submit -> sanitized error reply -> keepalive
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let srv = std::thread::spawn(move || {
            let (mut sock, _) = listener.accept().unwrap();
            let mut br = BufReader::new(sock.try_clone().unwrap());
            let mut l = String::new();
            br.read_line(&mut l).unwrap();
            let login_reply = format!(
                "{{\"id\":1,\"jsonrpc\":\"2.0\",\"error\":null,\"result\":{{\"id\":\"sess99\",\"job\":{{\"job_id\":\"j9\",\"blob\":\"{}\",\"target\":\"ffffffff\",\"seed_hash\":\"{}\",\"height\":42}}}}}}\n",
                "07".repeat(76),
                "11".repeat(32)
            );
            sock.write_all(login_reply.as_bytes()).unwrap();
            l.clear();
            br.read_line(&mut l).unwrap(); // submit id=2
            sock.write_all(b"{\"id\":2,\"jsonrpc\":\"2.0\",\"error\":{\"code\":-1,\"message\":\"Low diff\\u001b[31m\\nSPOOF\"}}\n").unwrap();
            l.clear();
            br.read_line(&mut l).unwrap(); // keepalive id=3
            sock.write_all(b"{\"id\":3,\"jsonrpc\":\"2.0\",\"error\":null,\"result\":{\"status\":\"KEEPALIVED\"}}\n").unwrap();
        });
        let (tx, rx) = channel();
        let mut st = Stratum::connect("127.0.0.1", port, "w", "p", tx).expect("loopback login");
        assert_eq!(st.session, "sess99");
        match rx.recv_timeout(Duration::from_secs(2)).unwrap() {
            Event::Job(j) => assert_eq!(j.job_id, "j9"),
            other => panic!("expected Job, got {:?}", other),
        }
        let sub_id = st.submit("j9", 7, &[0u8; 32]).expect("submit");
        assert_eq!(sub_id, 2);
        match rx.recv_timeout(Duration::from_secs(2)).unwrap() {
            Event::Reply(2, false, msg) => {
                assert!(!msg.chars().any(|c| c.is_control()), "unsanitized pool reply error: {:?}", msg);
                assert!(msg.starts_with("Low diff?"));
            }
            other => panic!("expected rejected sanitized Reply, got {:?}", other),
        }
        let ka_id = st.keepalive().expect("keepalive");
        assert_eq!(ka_id, 3);
        match rx.recv_timeout(Duration::from_secs(2)).unwrap() {
            Event::Reply(3, true, _) => {}
            other => panic!("expected KEEPALIVED Reply, got {:?}", other),
        }
        st.close();
        let _ = srv.join();
    }

    #[test]
    fn malformed_result_null_and_non_ok_status_and_id_bounds() {
        let null_res = json::parse(r#"{"id":2,"jsonrpc":"2.0","error":null,"result":null}"#).unwrap();
        let (id, ok, msg) = parse_reply(&null_res).expect("reply parsed");
        assert_eq!(id, 2);
        assert!(!ok, "result: null must never count as accepted share");
        assert!(!msg.is_empty(), "malformed result: null must surface error");

        let missing_res = json::parse(r#"{"id":3,"jsonrpc":"2.0","error":null}"#).unwrap();
        let (_, ok_m, msg_m) = parse_reply(&missing_res).expect("reply parsed");
        assert!(!ok_m);
        assert!(!msg_m.is_empty());

        let str_res = json::parse(r#"{"id":4,"jsonrpc":"2.0","error":null,"result":"OK"}"#).unwrap();
        let (_, ok_s, msg_s) = parse_reply(&str_res).expect("reply parsed");
        assert!(!ok_s);
        assert!(!msg_s.is_empty());

        let bad_status = json::parse("{\"id\":5,\"jsonrpc\":\"2.0\",\"error\":null,\"result\":{\"status\":\"STALE\\u001b[31m\"}}").unwrap();
        let (_, ok_b, msg_b) = parse_reply(&bad_status).expect("reply parsed");
        assert!(!ok_b);
        assert!(!msg_b.chars().any(|c| c.is_control()), "unsanitized status: {:?}", msg_b);
        assert!(msg_b.starts_with("STALE?"), "expected sanitized status, got {:?}", msg_b);

        let non_str_status = json::parse(r#"{"id":6,"jsonrpc":"2.0","error":null,"result":{"status":123}}"#).unwrap();
        let (_, ok_n, msg_n) = parse_reply(&non_str_status).expect("reply parsed");
        assert!(!ok_n);
        assert!(!msg_n.is_empty());

        assert_eq!(parse_rpc_id(&J::Num(0.0)), Some(0));
        assert_eq!(parse_rpc_id(&J::Num(9_007_199_254_740_992.0)), Some(9_007_199_254_740_992));
        for bad in [
            J::Num(-1.0),
            J::Num(1.5),
            J::Num(9_007_199_254_740_994.0),
            J::Num(1e20),
            J::Num(f64::NAN),
            J::Num(f64::INFINITY),
            J::Null,
            J::Str("1".into()),
        ] {
            assert_eq!(parse_rpc_id(&bad), None, "id {:?} must be rejected", bad);
        }
    }

    #[test]
    fn login_rejects_empty_session_id() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let srv = std::thread::spawn(move || {
            let (mut sock, _) = listener.accept().unwrap();
            let mut br = BufReader::new(sock.try_clone().unwrap());
            let mut l = String::new();
            let _ = br.read_line(&mut l);
            let _ = sock.write_all(b"{\"id\":1,\"jsonrpc\":\"2.0\",\"error\":null,\"result\":{\"id\":\"\",\"status\":\"OK\"}}\n");
        });
        let (tx, _rx) = channel();
        let err = match Stratum::connect_with_timeouts("127.0.0.1", port, "w", "p", tx, Timeouts::default()) {
            Ok(_) => panic!("empty login session id must fail"),
            Err(e) => e,
        };
        let _ = srv.join();
        assert!(err.contains("empty session id"), "unexpected error: {}", err);
    }
}

