//! Update checker for Linux (checks GitHub releases cleanly without overwriting the binary).
use crate::jobs::{Link, Msg};
use smooth_core::release::{self, Release, REPO};
use smooth_platform::util::thread;
use smooth_platform::web;
use std::path::PathBuf;
use std::process::{Command, Stdio};

pub enum Answer {
    Newest(Release),
    Nothing,
    Silence,
}

pub fn memory_file() -> PathBuf {
    crate::app::file("update.json")
}

pub fn clean() {}

pub fn clean_beside(_exe: &std::path::Path) {}

fn gh(args: &[&str]) -> Option<Vec<u8>> {
    let out = Command::new("gh").arg("api").args(args).stdin(Stdio::null()).stderr(Stdio::null()).output().ok()?;
    out.status.success().then_some(out.stdout)
}

pub fn look(link: &Link) {
    let link = link.clone();
    thread("update", move || {
        let path = format!("repos/{REPO}/releases/latest");
        let text = match web::get(&format!("https://api.github.com/{path}")) {
            Err(e) if web::missing(&e) => Ok(gh(&[&path]).map(|b| String::from_utf8_lossy(&b).into_owned())),
            r => r.map(Some),
        };
        link.send(Msg::Release(match text {
            Ok(t) => t.and_then(|t| release::read(&t)).map_or(Answer::Nothing, Answer::Newest),
            Err(_) => Answer::Silence,
        }));
    });
}

pub fn fetch(link: &Link, _r: Release, _trial: bool) {
    link.send(Msg::Updated(Err("Self-update is Windows-only; pull and rebuild on Linux.".into())));
}

pub fn hand_over(_pid: u32, _version: &str, _args: &[String]) {}
