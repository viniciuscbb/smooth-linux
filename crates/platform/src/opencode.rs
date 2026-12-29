//! The sessions of OpenCode, from the SQLite database it keeps on Linux. Nothing is written there.
use crate::sqlite::Db;
use smooth_core::agents::Row;
use std::ffi::CString;
use std::fs::File;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

pub fn database() -> Option<PathBuf> {
    let dir = |k: &str| std::env::var_os(k).filter(|v| !v.is_empty()).map(PathBuf::from);
    let data = dir("XDG_DATA_HOME").or_else(|| Some(dir("HOME")?.join(".local/share")))?;
    Some(data.join("opencode/opencode.db")).filter(|f| f.is_file())
}

pub fn stamp(db: &Path) -> Option<(u64, SystemTime)> {
    let m = File::open(db.with_extension("db-wal")).or_else(|_| File::open(db)).ok()?.metadata().ok()?;
    Some((m.len(), m.modified().ok()?))
}

const SESSIONS: &str = "
s AS (SELECT *, COALESCE(time_busy > COALESCE(time_idle, 0), 0) AND time_updated > ?1 - 43200000 AS busy FROM session_v2
  WHERE time_updated > ?1 - 172800000 AND time_archived IS NULL)
SELECT id, title, directory, parent_id, time_busy,
  CASE WHEN busy THEN 'running' WHEN idle_outcome = 'succeeded' THEN 'completed' WHEN idle_outcome = 'failed' THEN 'failed' END,
  CASE WHEN busy AND EXISTS (SELECT 1 FROM session_part p WHERE p.session_id = s.id AND p.type = 'tool'
    AND json_extract(p.data, '$.name') = 'question' AND json_extract(p.data, '$.state.status') = 'running') THEN 'user_input' END
FROM s";

const OLDER: &str = "
s AS (SELECT s.*, m.id AS last, m.data, json_extract(m.data, '$.error.name') AS error,
    COALESCE((SELECT MAX(p.time_updated) FROM part p WHERE p.message_id = m.id), m.time_created) AS heard
  FROM session s LEFT JOIN message m ON m.id = (SELECT n.id FROM message n WHERE n.session_id = s.id ORDER BY n.time_created DESC, n.id DESC LIMIT 1)
  WHERE s.time_updated > ?1 - 172800000 AND s.time_archived IS NULL)
SELECT id, title, directory, parent_id, last,
  CASE WHEN error = 'MessageAbortedError' THEN '' WHEN error IS NOT NULL THEN 'failed'
    WHEN json_extract(data, '$.time.completed') IS NOT NULL AND COALESCE(json_extract(data, '$.finish'), '') NOT IN ('tool-calls', 'unknown') THEN 'completed'
    WHEN heard > ?1 - 1800000 THEN 'running' END,
  CASE WHEN heard > ?1 - 43200000 AND EXISTS (SELECT 1 FROM part p WHERE p.message_id = last
    AND json_extract(p.data, '$.tool') = 'question' AND json_extract(p.data, '$.state.status') = 'running') THEN 'user_input' END
FROM s";

pub fn read(db: &Path) -> Option<Vec<Row>> {
    sessions(&Db::open(db)?, "", crate::util::now() * 1000)
}

fn sessions(db: &Db, tables: &str, now: i64) -> Option<Vec<Row>> {
    let ask = |what: &str| db.rows(&CString::new(format!("WITH {tables}{what}")).ok()?, now);
    let rows = ask(SESSIONS).filter(|r| !r.is_empty()).or_else(|| ask(OLDER))?;
    let row = |v: Vec<String>| {
        let [id, title, directory, parent, run, status, request] = <[String; 7]>::try_from(v).ok()?;
        let project = directory.trim_end_matches(['/', '\\']).rsplit(['/', '\\']).next().unwrap_or_default().to_string();
        let title = if title.trim().is_empty() { "OpenCode".into() } else { title };
        Some(Row { id, title, project, parent, run, status, request, ..Default::default() })
    };
    rows.into_iter().map(row).collect()
}

pub fn link(app: &str, session: &str) -> String {
    let id = smooth_core::search::encode(session);
    if app.starts_with("OpenChamber") {
        format!("openchamber://session/{id}?host=local")
    } else {
        format!("opencode://session/{id}")
    }
}
