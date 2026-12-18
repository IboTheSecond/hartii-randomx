//! Localhost-only (127.0.0.1) HTTP JSON status server for hartii-hub and dashboards. Zero dependencies.
use crate::json;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::{Arc, Mutex};

#[derive(Clone, Debug, Default)]
pub struct Snapshot {
    pub version: &'static str,
    pub mode: &'static str,
    pub pool: String,
    pub connected: bool,
    pub uptime_sec: u64,
    pub threads: usize,
    pub active_workers: usize,
    pub hashrate: f64,
    pub total_hashes: u64,
    pub accepted: u32,
    pub rejected: u32,
    pub height: u64,
    pub difficulty: f64,
    pub large_pages: bool,
    pub reconnects: u32,
}

impl Snapshot {
    pub fn to_json(&self) -> String {
        format!(
            concat!(
                "{{\"version\":{},\"engine\":\"rust-x86_64-jit\",\"mode\":{},\"pool\":{},",
                "\"connected\":{},\"uptime_sec\":{},\"threads\":{},\"active_workers\":{},",
                "\"hashrate\":{:.2},\"total_hashes\":{},\"accepted\":{},\"rejected\":{},",
                "\"height\":{},\"difficulty\":{:.0},\"large_pages\":{},\"reconnects\":{}}}\n"
            ),
            json::quote(self.version),
            json::quote(self.mode),
            json::quote(&self.pool),
            self.connected,
            self.uptime_sec,
            self.threads,
            self.active_workers,
            self.hashrate,
            self.total_hashes,
            self.accepted,
            self.rejected,
            self.height,
            self.difficulty,
            self.large_pages,
            self.reconnects,
        )
    }
}

/// Live atomic status backing store (never freezes when main loop blocks).
pub struct LiveStatus {
    pub version: &'static str,
    pub mode: &'static str,
    pub pool: String,
    pub started: std::time::Instant,
    pub connected: std::sync::atomic::AtomicBool,
    pub threads: std::sync::atomic::AtomicUsize,
    pub active_workers: std::sync::atomic::AtomicUsize,
    pub hashrate_bits: std::sync::atomic::AtomicU64,
    pub extra_hashes: std::sync::atomic::AtomicU64,
    pub accepted: std::sync::atomic::AtomicU32,
    pub rejected: std::sync::atomic::AtomicU32,
    pub height: std::sync::atomic::AtomicU64,
    pub difficulty_bits: std::sync::atomic::AtomicU64,
    pub large_pages: std::sync::atomic::AtomicBool,
    pub reconnects: std::sync::atomic::AtomicU32,
    pub miner_shared: Mutex<Option<Arc<crate::miner::Shared>>>,
    pub rate_window: Mutex<(u64, std::time::Instant)>,
}

impl LiveStatus {
    pub fn new(version: &'static str, mode: &'static str, pool: String, threads: usize) -> Self {
        use std::sync::atomic::*;
        let now = std::time::Instant::now();
        LiveStatus {
            version,
            mode,
            pool,
            started: now,
            connected: AtomicBool::new(false),
            threads: AtomicUsize::new(threads),
            active_workers: AtomicUsize::new(threads),
            hashrate_bits: AtomicU64::new(0.0f64.to_bits()),
            extra_hashes: AtomicU64::new(0),
            accepted: AtomicU32::new(0),
            rejected: AtomicU32::new(0),
            height: AtomicU64::new(0),
            difficulty_bits: AtomicU64::new(0.0f64.to_bits()),
            large_pages: AtomicBool::new(false),
            reconnects: AtomicU32::new(0),
            miner_shared: Mutex::new(None),
            rate_window: Mutex::new((0, now)),
        }
    }
    pub fn set_hashrate(&self, hr: f64) {
        self.hashrate_bits.store(hr.to_bits(), std::sync::atomic::Ordering::Relaxed);
    }
    pub fn set_difficulty(&self, d: f64) {
        self.difficulty_bits.store(d.to_bits(), std::sync::atomic::Ordering::Relaxed);
    }
    pub fn attach_miner(&self, sh: Arc<crate::miner::Shared>) {
        if let Ok(mut g) = self.miner_shared.lock() {
            *g = Some(sh);
        }
    }
    pub fn reset_rate_window(&self, cur_hashes: u64) {
        self.set_hashrate(0.0);
        if let Ok(mut w) = self.rate_window.lock() {
            *w = (cur_hashes, std::time::Instant::now());
        }
    }
    pub fn snapshot(&self) -> Snapshot {
        use std::sync::atomic::Ordering::Relaxed;
        let connected = self.connected.load(Relaxed);
        let (total_hashes, active_workers) = match self.miner_shared.lock().ok().and_then(|g| g.clone()) {
            Some(sh) => {
                let sum: u64 = sh.counters.iter().map(|c| c.0.load(Relaxed)).sum();
                (sum + self.extra_hashes.load(Relaxed), sh.active.load(Relaxed))
            }
            None => (self.extra_hashes.load(Relaxed), self.active_workers.load(Relaxed)),
        };
        let hashrate = if !connected {
            0.0
        } else {
            if let Ok(mut w) = self.rate_window.lock() {
                let dt = w.1.elapsed().as_secs_f64();
                if dt >= 2.0 && total_hashes >= w.0 && self.miner_shared.lock().map(|g| g.is_some()).unwrap_or(false) {
                    let hr = (total_hashes - w.0) as f64 / dt;
                    self.set_hashrate(hr);
                    *w = (total_hashes, std::time::Instant::now());
                }
            }
            f64::from_bits(self.hashrate_bits.load(Relaxed))
        };
        Snapshot {
            version: self.version,
            mode: self.mode,
            pool: self.pool.clone(),
            connected,
            uptime_sec: self.started.elapsed().as_secs(),
            threads: self.threads.load(Relaxed),
            active_workers,
            hashrate,
            total_hashes,
            accepted: self.accepted.load(Relaxed),
            rejected: self.rejected.load(Relaxed),
            height: self.height.load(Relaxed),
            difficulty: f64::from_bits(self.difficulty_bits.load(Relaxed)),
            large_pages: self.large_pages.load(Relaxed),
            reconnects: self.reconnects.load(Relaxed),
        }
    }
}

pub fn spawn_live(port: u16, state: Arc<LiveStatus>) -> Result<u16, String> {
    let listener = TcpListener::bind(("127.0.0.1", port))
        .map_err(|e| format!("http status bind 127.0.0.1:{}: {}", port, e))?;
    let bound = listener.local_addr().map_err(|e| e.to_string())?.port();
    std::thread::spawn(move || {
        for conn in listener.incoming() {
            let mut stream = match conn { Ok(s) => s, Err(_) => continue };
            let _ = stream.set_read_timeout(Some(std::time::Duration::from_secs(2)));
            let mut buf = [0u8; 512];
            let n = stream.read(&mut buf).unwrap_or(0);
            let req = std::str::from_utf8(&buf[..n]).unwrap_or("");
            let first = req.lines().next().unwrap_or("");
            let ok_path = first.starts_with("GET /status ")
                || first.starts_with("GET /api/status ")
                || first.starts_with("GET / ");
            let (status, body) = if ok_path {
                ("200 OK", state.snapshot().to_json())
            } else {
                ("404 Not Found", "{\"error\":\"not found\"}\n".into())
            };
            let resp = format!(
                "HTTP/1.1 {}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                status, body.len(), body
            );
            let _ = stream.write_all(resp.as_bytes());
        }
    });
    Ok(bound)
}

/// Bind `127.0.0.1:<port>` and serve `GET /status` or `GET /api/status` on a background thread.
pub fn spawn(port: u16, state: Arc<Mutex<Snapshot>>) -> Result<(), String> {
    let listener = TcpListener::bind(("127.0.0.1", port))
        .map_err(|e| format!("http status bind 127.0.0.1:{}: {}", port, e))?;
    std::thread::spawn(move || {
        for conn in listener.incoming() {
            let mut stream = match conn {
                Ok(s) => s,
                Err(_) => continue,
            };
            let _ = stream.set_read_timeout(Some(std::time::Duration::from_secs(2)));
            let mut buf = [0u8; 512];
            let n = stream.read(&mut buf).unwrap_or(0);
            let req = std::str::from_utf8(&buf[..n]).unwrap_or("");
            let first = req.lines().next().unwrap_or("");
            let ok_path = first.starts_with("GET /status ")
                || first.starts_with("GET /api/status ")
                || first.starts_with("GET / ");
            let (status, body) = if ok_path {
                let body = state.lock().map(|g| g.to_json()).unwrap_or_else(|_| "{}\n".into());
                ("200 OK", body)
            } else {
                ("404 Not Found", "{\"error\":\"not found\"}\n".into())
            };
            let resp = format!(
                "HTTP/1.1 {}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                status,
                body.len(),
                body
            );
            let _ = stream.write_all(resp.as_bytes());
        }
    });
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn snapshot_json_roundtrips() {
        let snap = Snapshot {
            version: "1.0.0",
            mode: "full",
            pool: "pool.example:3333".into(),
            connected: true,
            uptime_sec: 42,
            threads: 8,
            active_workers: 8,
            hashrate: 1024.5,
            total_hashes: 43000,
            accepted: 3,
            rejected: 0,
            height: 3300000,
            difficulty: 25000.0,
            large_pages: false,
            reconnects: 1,
        };
        let txt = snap.to_json();
        let parsed = json::parse(txt.trim()).expect("valid json");
        assert_eq!(parsed.get("version").and_then(|v| v.str()), Some("1.0.0"));
        assert_eq!(parsed.get("engine").and_then(|v| v.str()), Some("rust-x86_64-jit"));
        assert_eq!(parsed.get("height").and_then(|v| v.num()), Some(3300000.0));
        assert_eq!(parsed.get("accepted").and_then(|v| v.num()), Some(3.0));
    }

    #[test]
    fn live_status_serves_atomic_counters_uptime_and_large_pages_over_http() {
        use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering};
        let live = Arc::new(LiveStatus::new("1.3.0", "full", "127.0.0.1:3333".into(), 6));
        live.connected.store(true, Ordering::Relaxed);
        live.large_pages.store(true, Ordering::Relaxed);
        live.accepted.store(7, Ordering::Relaxed);
        live.rejected.store(1, Ordering::Relaxed);
        live.reconnects.store(2, Ordering::Relaxed);
        live.height.store(3310000, Ordering::Relaxed);
        live.set_difficulty(50000.0);
        live.set_hashrate(985.5);
        live.extra_hashes.store(12345, Ordering::Relaxed);
        live.active_workers.store(5, Ordering::Relaxed);
        let _ = (AtomicBool::new(false), AtomicU32::new(0), AtomicU64::new(0), AtomicUsize::new(0));

        let bound_port = spawn_live(0, live.clone()).expect("bind ephemeral status server");
        std::thread::sleep(std::time::Duration::from_millis(1100));

        let mut s = std::net::TcpStream::connect(("127.0.0.1", bound_port)).expect("connect status");
        s.write_all(b"GET /status HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n").unwrap();
        let mut resp = String::new();
        s.read_to_string(&mut resp).unwrap();
        let body = resp.split("\r\n\r\n").nth(1).expect("http body");
        let parsed = json::parse(body.trim()).expect("valid status json");

        assert!(parsed.get("uptime_sec").and_then(|v| v.num()).unwrap_or(0.0) >= 1.0, "uptime froze: {}", body);
        assert!(matches!(parsed.get("large_pages"), Some(json::J::Bool(true))), "large_pages not true: {}", body);
        assert!(matches!(parsed.get("connected"), Some(json::J::Bool(true))));
        assert_eq!(parsed.get("accepted").and_then(|v| v.num()), Some(7.0));
        assert_eq!(parsed.get("rejected").and_then(|v| v.num()), Some(1.0));
        assert_eq!(parsed.get("reconnects").and_then(|v| v.num()), Some(2.0));
        assert_eq!(parsed.get("total_hashes").and_then(|v| v.num()), Some(12345.0));
        assert_eq!(parsed.get("active_workers").and_then(|v| v.num()), Some(5.0));
    }
}
