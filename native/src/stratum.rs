//! XMRig-style stratum JSON-RPC client over plain TCP (no TLS: std has none and the crate takes no dependencies).
use crate::json::{self, J};
use crate::vectors::unhex;
use std::io::{BufRead, BufReader, Write};
use std::net::TcpStream;
use std::sync::mpsc::Sender;

#[derive(Debug, Clone)]
pub struct PoolJob {
    pub job_id: String,
    pub blob: Vec<u8>,
    pub target: u64,
    pub difficulty: f64,
    pub seed: Vec<u8>,
    pub height: u64,
}

pub enum Event {
    Job(PoolJob),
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
        Some(u64::from_le_bytes(b[..8].try_into().ok()?))
    } else {
        None
    }
}

fn unhex_checked(s: &str) -> Option<Vec<u8>> {
    if s.len() % 2 != 0 || !s.bytes().all(|c| c.is_ascii_hexdigit()) { return None; }
    Some(unhex(s))
}

fn job_of(j: &J) -> Option<PoolJob> {
    let target = parse_target(j.get("target")?.str()?)?;
    Some(PoolJob {
        job_id: j.get("job_id")?.str()?.to_string(),
        blob: unhex_checked(j.get("blob")?.str()?)?,
        target,
        difficulty: u64::MAX as f64 / target.max(1) as f64,
        seed: unhex_checked(j.get("seed_hash").and_then(|x| x.str()).unwrap_or(""))?,
        height: j.get("height").and_then(|x| x.num()).unwrap_or(0.0) as u64,
    })
}

pub struct Stratum {
    w: TcpStream,
    next_id: u64,
    pub session: String,
}

impl Stratum {
    /// Connect, log in, and start the reader thread. Returns the client and the first job (if the login reply has one).
    pub fn connect(host: &str, port: u16, login: &str, pass: &str, tx: Sender<Event>) -> Result<Stratum, String> {
        let s = TcpStream::connect((host, port)).map_err(|e| format!("connect {}:{}: {}", host, port, e))?;
        s.set_nodelay(true).ok();
        let r = s.try_clone().map_err(|e| e.to_string())?;
        let mut st = Stratum { w: s, next_id: 1, session: String::new() };
        let req = format!(
            "{{\"id\":{},\"jsonrpc\":\"2.0\",\"method\":\"login\",\"params\":{{\"login\":{},\"pass\":{},\"agent\":\"hartii-rx/0.1.0\",\"algo\":[\"rx/0\"]}}}}\n",
            st.next_id, json::quote(login), json::quote(pass)
        );
        st.next_id += 1;
        st.w.write_all(req.as_bytes()).map_err(|e| e.to_string())?;
        let mut rd = BufReader::new(r);
        let mut line = String::new();
        loop {
            line.clear();
            if rd.read_line(&mut line).map_err(|e| e.to_string())? == 0 { return Err("pool closed the connection during login".into()); }
            let m = match json::parse(line.trim()) { Some(m) => m, None => continue };
            if m.get("id").and_then(|x| x.num()) == Some(1.0) {
                if let Some(e) = m.get("error") {
                    if !e.is_null() { return Err(format!("login rejected: {}", e.get("message").and_then(|x| x.str()).unwrap_or("?"))); }
                }
                let res = m.get("result").ok_or("login reply has no result")?;
                st.session = res.get("id").and_then(|x| x.str()).unwrap_or("").to_string();
                if let Some(j) = res.get("job").and_then(job_of) { tx.send(Event::Job(j)).ok(); }
                break;
            }
            if m.get("method").and_then(|x| x.str()) == Some("job") {
                if let Some(j) = m.get("params").and_then(job_of) { tx.send(Event::Job(j)).ok(); }
            }
        }
        std::thread::spawn(move || {
            let mut line = String::new();
            loop {
                line.clear();
                match rd.read_line(&mut line) {
                    Ok(0) => { tx.send(Event::Closed("closed by pool".into())).ok(); return; }
                    Err(e) => { tx.send(Event::Closed(e.to_string())).ok(); return; }
                    Ok(_) => {}
                }
                let m = match json::parse(line.trim()) { Some(m) => m, None => continue };
                if m.get("method").and_then(|x| x.str()) == Some("job") {
                    if let Some(j) = m.get("params").and_then(job_of) { tx.send(Event::Job(j)).ok(); }
                } else if let Some(id) = m.get("id").and_then(|x| x.num()) {
                    let err = m.get("error").filter(|e| !e.is_null()).map(|e| e.get("message").and_then(|x| x.str()).unwrap_or("error").to_string());
                    let status_ok = m.get("result").and_then(|r| r.get("status")).and_then(|s| s.str()).map_or(true, |s| s == "OK" || s == "KEEPALIVED");
                    tx.send(Event::Reply(id as u64, err.is_none() && status_ok, err.unwrap_or_default())).ok();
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
        self.w.write_all(req.as_bytes()).map_err(|e| e.to_string())?;
        Ok(id)
    }

    pub fn keepalive(&mut self) {
        let id = self.next_id;
        self.next_id += 1;
        let req = format!("{{\"id\":{},\"jsonrpc\":\"2.0\",\"method\":\"keepalived\",\"params\":{{\"id\":{}}}}}\n", id, json::quote(&self.session));
        let _ = self.w.write_all(req.as_bytes());
    }

    pub fn close(&self) {
        let _ = self.w.shutdown(std::net::Shutdown::Both);
    }
}

