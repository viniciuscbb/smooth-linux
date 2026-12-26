//! Read-only SQLite wrapper backed by bundled `rusqlite`.
use rusqlite::{Connection, OpenFlags};
use std::ffi::CStr;
use std::path::Path;

pub struct Db(Connection);

impl Db {
    pub fn open(path: &Path) -> Option<Db> {
        let conn = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX).ok()?;
        let _ = conn.busy_timeout(std::time::Duration::from_millis(250));
        Some(Db(conn))
    }
    pub fn rows(&self, sql: &CStr, arg: i64) -> Option<Vec<Vec<String>>> {
        let sql = sql.to_str().ok()?;
        let mut stmt = self.0.prepare(sql).ok()?;
        let cols = stmt.column_count();
        let params: &[&dyn rusqlite::ToSql] = if sql.contains('?') { &[&arg] } else { &[] };
        let rows = stmt
            .query_map(params, |row| {
                let mut v = Vec::with_capacity(cols);
                for i in 0..cols {
                    let s = match row.get_ref(i)? {
                        rusqlite::types::ValueRef::Null => String::new(),
                        rusqlite::types::ValueRef::Integer(n) => n.to_string(),
                        rusqlite::types::ValueRef::Real(f) => f.to_string(),
                        rusqlite::types::ValueRef::Text(b) => String::from_utf8_lossy(b).into_owned(),
                        rusqlite::types::ValueRef::Blob(b) => String::from_utf8_lossy(b).into_owned(),
                    };
                    v.push(s);
                }
                Ok(v)
            })
            .ok()?;
        let mut out = vec![];
        for r in rows {
            out.push(r.ok()?);
        }
        Some(out)
    }
}
