//! T3 Code agent state and usage limits read from `~/.t3` (or `$T3CODE_HOME`) on Linux. Nothing is written there.
use crate::sqlite::Db;
use crate::util::read as text;
use smooth_core::agents::Row;
use std::ffi::CStr;
use std::fs::File;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

/// Only what has moved in the last days, and of a conversation nothing but its title.
const THREADS: &CStr = c"
SELECT t.thread_id, t.title,
  (SELECT p.title FROM projection_projects p WHERE p.project_id = t.project_id),
  CASE json_extract(t.payload_json, '$.lineage.relationshipToParent')
    WHEN 'subagent' THEN json_extract(t.payload_json, '$.lineage.parentThreadId') END,
  r.run_id, r.status,
  EXISTS (SELECT 1 FROM orchestration_v2_projection_runs q WHERE q.thread_id = t.thread_id AND q.status = 'queued'),
  (SELECT q.kind FROM orchestration_v2_projection_runtime_requests q
    WHERE q.thread_id = t.thread_id AND q.status = 'pending' ORDER BY q.created_at DESC LIMIT 1),
  (SELECT json_extract(p.payload_json, '$.pendingBackgroundTasks') FROM orchestration_v2_projection_provider_threads p
    WHERE p.provider_thread_id = t.active_provider_thread_id)
FROM orchestration_v2_projection_threads t
LEFT JOIN orchestration_v2_projection_runs r ON r.run_id = (
  SELECT l.run_id FROM orchestration_v2_projection_runs l
  WHERE l.thread_id = t.thread_id AND l.status <> 'queued' ORDER BY l.ordinal DESC LIMIT 1)
WHERE t.updated_at > strftime('%Y-%m-%dT%H:%M:%fZ', 'now', '-' || ?1 || ' days')
  AND t.archived_at IS NULL AND t.deleted_at IS NULL";

/// The folder of T3 Code (`$T3CODE_HOME` or `~/.t3`).
pub fn root() -> Option<PathBuf> {
    if let Some(p) = std::env::var_os("T3CODE_HOME").filter(|p| !p.is_empty()) {
        return Some(PathBuf::from(p));
    }
    let home = crate::util::home_dir()?;
    let primary = home.join(".t3");
    if is_present(&primary) {
        return Some(primary);
    }
    for rel in [".config/t3-code", ".config/T3 Code", ".local/share/t3-code", ".local/share/T3 Code"] {
        let p = home.join(rel);
        if is_present(&p) {
            return Some(p);
        }
    }
    Some(primary)
}

fn database(root: &Path) -> PathBuf {
    root.join("userdata/statev2.sqlite")
}

fn is_present(root: &Path) -> bool {
    root.join("caches").is_dir()
        || root.join("userdata/desktop-settings.json").exists()
        || root.join("userdata/settings.json").exists()
        || database(root).exists()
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
    let env = text(root.join("userdata/environment-id"))?;
    let e = smooth_core::search::encode;
    Some(format!("t3code://threads/{}/{}", e(env.trim()), e(thread)))
}

/// The files in which T3 Code keeps the state of its providers (`~/.t3/caches/*.json`), one for each.
/// Returns `None` when T3 Code has not been used on this computer. While `wanted` is false, nothing is read.
pub fn limits(wanted: bool) -> Option<Vec<String>> {
    limits_in(&root()?, wanted)
}

fn limits_in(root: &Path, wanted: bool) -> Option<Vec<String>> {
    if !is_present(root) {
        return None;
    }
    if !wanted {
        return Some(vec![]);
    }
    Some(files(&root.join("caches")).unwrap_or_default())
}

fn files(dir: &Path) -> Option<Vec<String>> {
    let mut v: Vec<_> = std::fs::read_dir(dir)
        .ok()?
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e == "json"))
        .collect();
    v.sort();
    Some(v.iter().filter_map(text).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_t3_cache_json_files_and_detects_installation() {
        let dir = std::env::temp_dir().join(format!("smooth-t3-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        assert_eq!(limits_in(&dir, false), None);
        assert_eq!(limits_in(&dir, true), None);

        std::fs::create_dir_all(dir.join("caches")).unwrap();
        std::fs::write(dir.join("caches/a.json"), r#"{"ok":1}"#).unwrap();
        std::fs::write(dir.join("caches/b.json"), r#"{"ok":2}"#).unwrap();
        std::fs::write(dir.join("caches/ignore.txt"), "nope").unwrap();

        assert_eq!(limits_in(&dir, false), Some(vec![]));
        assert_eq!(limits_in(&dir, true), Some(vec![r#"{"ok":1}"#.into(), r#"{"ok":2}"#.into()]));

        let _ = std::fs::remove_dir_all(&dir);
    }
}
