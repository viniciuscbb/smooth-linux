//! Dragging files/text out of the stash (Linux adapter).
use crate::jobs::Link;
use std::sync::atomic::AtomicBool;

pub enum Load {
    Files(Vec<String>),
    Text(String),
}

pub static OURS: AtomicBool = AtomicBool::new(false);

pub fn start(_link: &Link, _load: Load) -> bool {
    false
}
