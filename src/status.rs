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
}
