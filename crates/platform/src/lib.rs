//! Everything the shell asks of Linux (Zorin OS / GNOME Shell / X11), one module per feature.
//!
//! Slow or blocking calls run on worker threads and report back through a `Post` closure.
//! Nothing here knows about the interface.
pub mod agents;
pub mod apps;
pub mod audio;
pub mod backdrop;
pub mod clipboard;
pub mod files;
pub mod image;
pub mod keys;
pub mod media;
pub mod net;
pub mod notify;
pub mod phone;
pub mod power;
pub mod privacy;
pub mod sqlite;
pub mod stats;
pub mod taskbar;
pub mod tray;
pub mod util;
pub mod wallpaper;
pub mod web;
pub mod wins;

use std::sync::Arc;

/// How a worker thread reports back.
pub type Post<T> = Arc<dyn Fn(T) + Send + Sync>;

pub type Error = String;
pub type Result<T> = std::result::Result<T, Error>;
