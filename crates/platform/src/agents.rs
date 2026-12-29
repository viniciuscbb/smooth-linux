//! T3 Code agent state read from its SQLite database on Linux (`~/.t3`).
use crate::sqlite::Db;
use smooth_core::agents::Row;
use std::ffi::CStr;
use std::fs::File;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

const THREADS: &CStr = c"
    SELECT t.thread_id, t.title, COALESCE(p.name, ''), COALESCE(t.parent_thread_id, ''),
           COALESCE(r.state, ''), COALESCE(r.status, ''), COALESCE(r.has_queued_messages, 0),
           COALESCE(r.pending_request_kind, ''), COALESCE(r.has_background_tasks, 0)
    FROM threads t
    LEFT JOIN projects p ON p.project_id = t.project_id
    LEFT JOIN thread_runtime r ON r.thread_id = t.thread_id
    WHERE t.archived = 0
    LIMIT 200
";

pub fn root() -> Option<PathBuf> {
    std::env::var_os("T3CODE_HOME")
        .map(PathBuf::from)
        .or_else(|| crate::util::home_dir().map(|h| h.join(".t3")))
}

fn database(root: &Path) -> PathBuf {
    root.join("userdata/statev2.sqlite")
}

pub fn stamp(root: &Path) -> Option<(u64, SystemTime)> {
    let db = database(root);
    let m = File::open(db.with_extension("sqlite-wal")).or_else(|_| File::open(&db)).ok()?.metadata().ok()?;
    Some((m.len(), m.modified().ok()?))
}

pub fn read(root: &Path) -> Option<Vec<Row>> {
    let rows = Db::open(&database(root))?.rows(THREADS, 2)?;
    let row = |v: Vec<String>| {
        let [id, title, project, parent, run, status, queued, request, background] = <[String; 9]>::try_from(v).ok()?;
        Some(Row { id, title, project, parent, run, status, queued: queued == "1", request, background })
    };
    rows.into_iter().map(row).collect()
}

pub fn link(root: &Path, thread: &str) -> Option<String> {
    let env = std::fs::read_to_string(root.join("userdata/environment-id")).ok()?;
    let e = smooth_core::search::encode;
    Some(format!("t3code://threads/{}/{}", e(env.trim()), e(thread)))
}

/// Usage limits files written by T3 Code (when `wanted` is true).
pub fn limits(wanted: bool) -> Option<Vec<String>> {
    if !wanted {
        return None;
    }
    let root = root()?;
    let mut out = vec![];
    for rel in ["userdata/limits.json", "limits.json"] {
        if let Ok(text) = std::fs::read_to_string(root.join(rel)) {
            if !text.trim().is_empty() {
                out.push(text);
            }
        }
    }
    (!out.is_empty()).then_some(out)
}
