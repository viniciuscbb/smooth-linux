//! Minimal HTTPS client powered by pure-Rust `ureq` (rustls).
use crate::{Error, Result};
use std::io::Read;
use std::time::Duration;

const LIMIT: usize = 8 * 1024 * 1024;

pub fn get(url: &str) -> Result<String> {
    get_up_to(url, LIMIT)
}

pub fn get_up_to(url: &str, limit: usize) -> Result<String> {
    fetch(url, limit, |_| {}).map(|b| String::from_utf8_lossy(&b).into_owned())
}

pub fn missing(e: &Error) -> bool {
    e.contains("404")
}

pub fn fetch(url: &str, limit: usize, mut so_far: impl FnMut(usize)) -> Result<Vec<u8>> {
    if !url.starts_with("https://") {
        return Err("only https URLs are allowed".into());
    }
    let agent = ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(5))
        .timeout_read(Duration::from_secs(10))
        .user_agent(concat!("Smooth/", env!("CARGO_PKG_VERSION")))
        .build();
    let resp = agent.get(url).call().map_err(|e| match e {
        ureq::Error::Status(code, _) => format!("HTTP {code}"),
        ureq::Error::Transport(t) => t.to_string(),
    })?;
    let mut reader = resp.into_reader();
    let mut out = vec![];
    let mut buf = [0u8; 16384];
    loop {
        let n = reader.read(&mut buf).map_err(|e| e.to_string())?;
        if n == 0 || out.len() > limit {
            break;
        }
        out.extend_from_slice(&buf[..n]);
        so_far(out.len());
    }
    Ok(out)
}
