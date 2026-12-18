//! Minimal JSON parser (enough for stratum JSON-RPC lines). No dependencies.
#[derive(Debug, Clone)]
pub enum J {
    Null,
    Bool(bool),
    Num(f64),
    Str(String),
    Arr(Vec<J>),
    Obj(Vec<(String, J)>),
}

impl J {
    pub fn get(&self, k: &str) -> Option<&J> {
        match self {
            J::Obj(v) => v.iter().find(|(n, _)| n == k).map(|(_, x)| x),
            _ => None,
        }
    }
    pub fn str(&self) -> Option<&str> {
        match self {
            J::Str(s) => Some(s),
            _ => None,
        }
    }
    pub fn num(&self) -> Option<f64> {
        match self {
            J::Num(n) => Some(*n),
            _ => None,
        }
    }
    pub fn is_null(&self) -> bool {
        matches!(self, J::Null)
    }
}

pub const MAX_DEPTH: u32 = 32;

pub fn parse(s: &str) -> Option<J> {
    let b = s.as_bytes();
    let mut i = 0;
    let v = value(b, &mut i, 0)?;
    ws(b, &mut i);
    if i == b.len() { Some(v) } else { None }
}

fn ws(b: &[u8], i: &mut usize) {
    while *i < b.len() && matches!(b[*i], b' ' | b'\t' | 0x0d | b'\n') {
        *i += 1;
    }
}

fn value(b: &[u8], i: &mut usize, depth: u32) -> Option<J> {
    ws(b, i);
    match *b.get(*i)? {
        b'{' => {
            if depth >= MAX_DEPTH { return None; }
            *i += 1;
            let mut v = vec![];
            ws(b, i);
            if *b.get(*i)? == b'}' { *i += 1; return Some(J::Obj(v)); }
            loop {
                ws(b, i);
                let k = string(b, i)?;
                ws(b, i);
                if *b.get(*i)? != b':' { return None; }
                *i += 1;
                v.push((k, value(b, i, depth + 1)?));
                ws(b, i);
                match *b.get(*i)? {
                    b',' => *i += 1,
                    b'}' => { *i += 1; return Some(J::Obj(v)); }
                    _ => return None,
                }
            }
        }
        b'[' => {
            if depth >= MAX_DEPTH { return None; }
            *i += 1;
            let mut v = vec![];
            ws(b, i);
            if *b.get(*i)? == b']' { *i += 1; return Some(J::Arr(v)); }
            loop {
                v.push(value(b, i, depth + 1)?);
                ws(b, i);
                match *b.get(*i)? {
                    b',' => *i += 1,
                    b']' => { *i += 1; return Some(J::Arr(v)); }
                    _ => return None,
                }
            }
        }
        b'"' => Some(J::Str(string(b, i)?)),
        b't' if b[*i..].starts_with(b"true") => { *i += 4; Some(J::Bool(true)) }
        b'f' if b[*i..].starts_with(b"false") => { *i += 5; Some(J::Bool(false)) }
        b'n' if b[*i..].starts_with(b"null") => { *i += 4; Some(J::Null) }
        _ => {
            let st = *i;
            while *i < b.len() && matches!(b[*i], b'-' | b'+' | b'.' | b'e' | b'E' | b'0'..=b'9') { *i += 1; }
            std::str::from_utf8(&b[st..*i]).ok()?.parse().ok().map(J::Num)
        }
    }
}

fn string(b: &[u8], i: &mut usize) -> Option<String> {
    if *b.get(*i)? != b'"' { return None; }
    *i += 1;
    let mut out = Vec::new();
    loop {
        let c = *b.get(*i)?;
        *i += 1;
        match c {
            b'"' => return String::from_utf8(out).ok(),
            b'\\' => {
                let e = *b.get(*i)?;
                *i += 1;
                match e {
                    b'n' => out.push(b'\n'),
                    b't' => out.push(b'\t'),
                    b'r' => out.push(b'\r'),
                    b'b' => out.push(8),
                    b'f' => out.push(12),
                    b'u' => {
                        let h = std::str::from_utf8(b.get(*i..*i + 4)?).ok()?;
                        *i += 4;
                        let ch = char::from_u32(u32::from_str_radix(h, 16).ok()?).unwrap_or('?');
                        let mut buf = [0u8; 4];
                        out.extend_from_slice(ch.encode_utf8(&mut buf).as_bytes());
                    }
                    o => out.push(o),
                }
            }
            c => out.push(c),
        }
    }
}

pub fn quote(s: &str) -> String {
    let mut o = String::from("\"");
    for c in s.chars() {
        match c {
            '"' => o.push_str("\\\""),
            '\\' => o.push_str("\\\\"),
            '\n' => o.push_str("\\n"),
            c if (c as u32) < 32 => o.push_str(&format!("\\u{:04x}", c as u32)),
            c => o.push(c),
        }
    }
    o.push('"');
    o
}

/// Sanitize untrusted pool/network text before printing to a terminal or log line:
/// replaces ASCII/Unicode control characters (ANSI ESC, CR, LF, BEL, C1 CSI) with '?' and bounds length.
pub fn sanitize_terminal(s: &str, max_chars: usize) -> String {
    let mut out = String::with_capacity(s.len().min(max_chars + 3));
    for (idx, c) in s.chars().enumerate() {
        if idx >= max_chars {
            out.push_str("...");
            break;
        }
        if c.is_control() {
            out.push('?');
        } else {
            out.push(c);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_valid_stratum_messages_and_escapes() {
        let line = r#"{"id":1,"jsonrpc":"2.0","error":null,"result":{"id":"sess-1","job":{"blob":"0707","job_id":"j1","target":"b88d0600","height":3300123,"seed_hash":"aaaa"},"status":"OK"}}"#;
        let j = parse(line).expect("valid stratum login reply");
        assert_eq!(j.get("id").and_then(|x| x.num()), Some(1.0));
        assert!(j.get("error").unwrap().is_null());
        let res = j.get("result").unwrap();
        assert_eq!(res.get("id").and_then(|x| x.str()), Some("sess-1"));
        assert_eq!(res.get("status").and_then(|x| x.str()), Some("OK"));

        let esc = parse(r#"{"msg":"a\nb\tc\"d\\e\u0041\u00e9"}"#).expect("escapes");
        assert_eq!(esc.get("msg").and_then(|x| x.str()), Some("a\nb\tc\"d\\eA\u{00e9}"));
    }

    #[test]
    fn parse_rejects_malformed_and_fuzz_inputs() {
        for bad in [
            "",
            "   ",
            "{",
            "[1, 2,]",
            r#"{"a":1,}"#,
            r#"{"a":1} trailing"#,
            r#""unterminated"#,
            r#""\u12""#,
            r#""\uZZZZ""#,
            "-",
            "tru",
            "nul",
            "[1 2]",
            r#"{"a" 1}"#,
        ] {
            assert!(parse(bad).is_none(), "must reject malformed input: {:?}", bad);
        }
        // Surrogate codepoints in \uXXXX must not panic or produce invalid UTF-8
        let surr = parse(r#""\ud800\udfff""#).expect("surrogate fallback");
        assert_eq!(surr.str(), Some("??"));
    }

    #[test]
    fn quote_escapes_all_control_chars() {
        let raw = "a\"b\\c\nd\r\x07\x1b[31m";
        let q = quote(raw);
        let parsed = parse(&q).expect("quoted string must parse back");
        assert_eq!(parsed.str(), Some(raw));
    }

    #[test]
    fn deep_nesting_is_capped_at_32() {
        // 32 nested arrays must succeed
        let ok32 = format!("{}1{}", "[".repeat(32), "]".repeat(32));
        assert!(parse(&ok32).is_some(), "depth 32 should parse");

        // 33 nested arrays or objects must be rejected cleanly
        let bad33 = format!("{}1{}", "[".repeat(33), "]".repeat(33));
        assert!(parse(&bad33).is_none(), "depth 33 array must be rejected");

        let bad_obj33 = format!("{}1{}", "{\"a\":".repeat(33), "}".repeat(33));
        assert!(parse(&bad_obj33).is_none(), "depth 33 object must be rejected");

        // Hostile 100,000-deep JSON on a constrained 256 KiB stack thread must return None with zero stack overflow
        let handle = std::thread::Builder::new()
            .stack_size(256 * 1024)
            .spawn(|| {
                let bomb_arr = format!("{}{}", "[".repeat(100_000), "]".repeat(100_000));
                assert!(parse(&bomb_arr).is_none());
                let bomb_obj = format!("{}1{}", "{\"x\":".repeat(50_000), "}".repeat(50_000));
                assert!(parse(&bomb_obj).is_none());
            })
            .unwrap();
        handle.join().expect("deep JSON must not overflow 256 KiB thread stack");
    }

    #[test]
    fn sanitize_terminal_strips_controls_and_truncates() {
        let hostile = "Low diff\x1b[31m\x1b]0;PWN\x07\r\n[   15s] share ACCEPTED\u{009b}2J";
        let clean = sanitize_terminal(hostile, 80);
        assert!(!clean.chars().any(|c| c.is_control()), "controls left in {:?}", clean);
        assert!(clean.starts_with("Low diff?"), "unexpected prefix: {:?}", clean);

        let long = "x".repeat(300);
        let trunc = sanitize_terminal(&long, 64);
        assert!(trunc.chars().count() <= 67, "must truncate long pool strings: len={}", trunc.len());
        assert!(trunc.ends_with("..."));
    }
}
