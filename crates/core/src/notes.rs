//! Quick Markdown / plain-text notes stored as ordinary `.md` files in `~/.local/share/smooth/notes/`.
//!
//! Zero proprietary lock-in: every note is a clean UTF-8 Markdown file you can open in Obsidian,
//! VS Code, Apostrophe, or any text editor. Interactive checkboxes (`- [ ]` / `- [x]`) toggle in place.
use crate::search;
use crate::store::write_atomic;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

const PIN_TAG: &str = "<!-- smooth:pinned -->";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct QuickNote {
    pub id: String,
    pub path: PathBuf,
    pub title: String,
    pub body: String,
    pub pinned: bool,
    pub updated: i64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MdBlock {
    Heading { level: u8, text: String, line: usize },
    Check { done: bool, text: String, line: usize },
    Bullet { text: String, line: usize },
    Quote { text: String, line: usize },
    Code { text: String, line: usize },
    Text { text: String, line: usize },
}

impl MdBlock {
    pub fn line(&self) -> usize {
        match self {
            MdBlock::Heading { line, .. }
            | MdBlock::Check { line, .. }
            | MdBlock::Bullet { line, .. }
            | MdBlock::Quote { line, .. }
            | MdBlock::Code { line, .. }
            | MdBlock::Text { line, .. } => *line,
        }
    }
}

/// Derive a clean human title from the first non-empty line or the file stem.
pub fn derive_title(body: &str, fallback: &str) -> String {
    for line in body.lines() {
        let t = line.trim();
        if t.is_empty() || t == PIN_TAG {
            continue;
        }
        let stripped = t
            .trim_start_matches('#')
            .trim_start()
            .trim_start_matches("- [ ] ")
            .trim_start_matches("- [x] ")
            .trim_start_matches("- [X] ")
            .trim_start_matches("- ")
            .trim_start_matches("* ")
            .trim_start_matches("> ")
            .trim();
        if !stripped.is_empty() {
            return stripped.chars().take(64).collect();
        }
    }
    fallback.replace(['-', '_'], " ").trim().to_string()
}

/// Clean one-line summary preview for sidebar & Home cards (skips the first heading/title line).
pub fn snippet(body: &str) -> String {
    let mut skipped_title = false;
    for line in body.lines() {
        let t = line.trim();
        if t.is_empty() || t == PIN_TAG {
            continue;
        }
        if !skipped_title {
            skipped_title = true;
            continue;
        }
        let clean = t
            .trim_start_matches('#')
            .trim_start()
            .trim_start_matches("- [ ] ")
            .trim_start_matches("- [x] ")
            .trim_start_matches("- [X] ")
            .trim_start_matches("- ")
            .trim_start_matches("* ")
            .trim_start_matches("> ")
            .trim();
        if !clean.is_empty() {
            return clean.chars().take(90).collect();
        }
    }
    String::new()
}

/// Parse Markdown body into structured renderable blocks with 0-based line indices.
pub fn parse_blocks(body: &str) -> Vec<MdBlock> {
    let mut out = Vec::new();
    let mut in_fence = false;
    for (line, raw) in body.lines().enumerate() {
        let trimmed = raw.trim();
        if trimmed == PIN_TAG {
            continue;
        }
        if trimmed.starts_with("```") {
            in_fence = !in_fence;
            continue;
        }
        if in_fence {
            out.push(MdBlock::Code { text: raw.to_string(), line });
            continue;
        }
        if trimmed.is_empty() {
            continue;
        }
        if let Some(rest) = trimmed.strip_prefix("### ") {
            out.push(MdBlock::Heading { level: 3, text: rest.trim().into(), line });
        } else if let Some(rest) = trimmed.strip_prefix("## ") {
            out.push(MdBlock::Heading { level: 2, text: rest.trim().into(), line });
        } else if let Some(rest) = trimmed.strip_prefix("# ") {
            out.push(MdBlock::Heading { level: 1, text: rest.trim().into(), line });
        } else if let Some(rest) = trimmed.strip_prefix("- [ ] ").or_else(|| trimmed.strip_prefix("* [ ] ")) {
            out.push(MdBlock::Check { done: false, text: rest.trim().into(), line });
        } else if let Some(rest) = trimmed
            .strip_prefix("- [x] ")
            .or_else(|| trimmed.strip_prefix("- [X] "))
            .or_else(|| trimmed.strip_prefix("* [x] "))
            .or_else(|| trimmed.strip_prefix("* [X] "))
        {
            out.push(MdBlock::Check { done: true, text: rest.trim().into(), line });
        } else if let Some(rest) = trimmed.strip_prefix("- ").or_else(|| trimmed.strip_prefix("* ")) {
            out.push(MdBlock::Bullet { text: rest.trim().into(), line });
        } else if let Some(rest) = trimmed.strip_prefix("> ") {
            out.push(MdBlock::Quote { text: rest.trim().into(), line });
        } else if trimmed.starts_with('`') && trimmed.ends_with('`') && trimmed.len() >= 2 {
            out.push(MdBlock::Code { text: trimmed[1..trimmed.len() - 1].into(), line });
        } else {
            out.push(MdBlock::Text { text: trimmed.into(), line });
        }
    }
    out
}

/// Toggle a Markdown checkbox (`- [ ]` ↔ `- [x]`) on line `idx`, returning the updated body.
pub fn toggle_checkbox(body: &str, idx: usize) -> Option<String> {
    let mut lines: Vec<String> = body.lines().map(str::to_string).collect();
    let target = lines.get_mut(idx)?;
    if target.contains("[ ] ") {
        *target = target.replacen("[ ] ", "[x] ", 1);
    } else if target.contains("[x] ") {
        *target = target.replacen("[x] ", "[ ] ", 1);
    } else if target.contains("[X] ") {
        *target = target.replacen("[X] ", "[ ] ", 1);
    } else {
        return None;
    }
    Some(lines.join("\n"))
}

/// Append a new line to a note body cleanly.
pub fn append_line(body: &str, line: &str) -> String {
    let line = line.trim_end();
    if line.is_empty() {
        return body.to_string();
    }
    if body.trim().is_empty() {
        line.to_string()
    } else {
        format!("{}\n{}", body.trim_end_matches('\n'), line)
    }
}

/// Delete a line by 0-based line index.
pub fn delete_line(body: &str, idx: usize) -> String {
    let mut lines: Vec<&str> = body.lines().collect();
    if idx < lines.len() {
        lines.remove(idx);
    }
    lines.join("\n")
}

/// Update the first heading/title line of a note's Markdown body.
pub fn set_title(body: &str, new_title: &str) -> String {
    let clean = new_title.trim();
    if clean.is_empty() {
        return body.to_string();
    }
    let heading = format!("# {clean}");
    let mut lines: Vec<String> = body.lines().map(str::to_string).collect();
    if let Some(first) = lines.iter_mut().find(|l| !l.trim().is_empty() && l.trim() != PIN_TAG) {
        if first.trim_start().starts_with('#') {
            *first = heading;
        } else {
            lines.insert(0, heading);
        }
    } else {
        return heading;
    }
    lines.join("\n")
}

fn slug(s: &str) -> String {
    let mut out = String::new();
    let mut prev_dash = false;
    for ch in s.chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
            prev_dash = false;
        } else if !prev_dash && !out.is_empty() {
            out.push('-');
            prev_dash = true;
        }
        if out.len() >= 36 {
            break;
        }
    }
    let trimmed = out.trim_matches('-').to_string();
    if trimmed.is_empty() { "note".into() } else { trimmed }
}

fn serialize(body: &str, pinned: bool) -> String {
    let clean = body.trim_end_matches('\n');
    if pinned {
        if clean.is_empty() {
            format!("{PIN_TAG}\n")
        } else {
            format!("{PIN_TAG}\n{clean}\n")
        }
    } else if clean.is_empty() {
        String::new()
    } else {
        format!("{clean}\n")
    }
}

fn deserialize(raw: &str) -> (String, bool) {
    let normalized = raw.replace("\r\n", "\n");
    if let Some(rest) = normalized.strip_prefix(PIN_TAG) {
        (rest.trim_start_matches('\n').trim_end_matches('\n').to_string(), true)
    } else {
        (normalized.trim_end_matches('\n').to_string(), false)
    }
}

/// Load all `.md` and `.txt` notes from `dir`, pinned first, then most recently modified.
pub fn load_all(dir: &Path) -> Vec<QuickNote> {
    let Ok(rd) = std::fs::read_dir(dir) else { return vec![] };
    let mut out = Vec::new();
    for entry in rd.flatten() {
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
        if ext != "md" && ext != "txt" {
            continue;
        }
        let Ok(raw) = std::fs::read_to_string(&path) else { continue };
        let id = path.file_stem().and_then(|s| s.to_str()).unwrap_or("note").to_string();
        let (body, pinned) = deserialize(&raw);
        let title = derive_title(&body, &id);
        let updated = entry
            .metadata()
            .ok()
            .and_then(|m| m.modified().ok())
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map_or(0, |d| d.as_secs() as i64);
        out.push(QuickNote { id, path, title, body, pinned, updated });
    }
    sort_notes(&mut out);
    out
}

pub fn sort_notes(notes: &mut [QuickNote]) {
    notes.sort_by(|a, b| b.pinned.cmp(&a.pinned).then_with(|| b.updated.cmp(&a.updated)).then_with(|| a.id.cmp(&b.id)));
}

/// Create a fresh `.md` note in `dir` without overwriting any existing file.
pub fn create(dir: &Path, title: &str, body: &str, now: i64) -> QuickNote {
    let _ = std::fs::create_dir_all(dir);
    let base = slug(if title.trim().is_empty() { "note" } else { title });
    let mut id = format!("{now}-{base}");
    let mut path = dir.join(format!("{id}.md"));
    let mut n = 1u32;
    while path.exists() {
        id = format!("{now}-{base}-{n}");
        path = dir.join(format!("{id}.md"));
        n += 1;
    }
    let full_body = if body.trim().is_empty() {
        if title.trim().is_empty() {
            String::new()
        } else {
            format!("# {}", title.trim())
        }
    } else if title.trim().is_empty() {
        body.trim().to_string()
    } else {
        format!("# {}\n{}", title.trim(), body.trim())
    };
    let derived = derive_title(&full_body, &id);
    let mut note = QuickNote { id, path, title: derived, body: full_body, pinned: false, updated: now };
    let _ = save(&mut note, now);
    note
}

/// Atomically persist a note to disk as plain Markdown.
pub fn save(note: &mut QuickNote, now: i64) -> std::io::Result<()> {
    if let Some(parent) = note.path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    note.title = derive_title(&note.body, &note.id);
    note.updated = now;
    let text = serialize(&note.body, note.pinned);
    write_atomic(&note.path, text.as_bytes())
}

pub fn delete(note: &QuickNote) -> std::io::Result<()> {
    if note.path.exists() {
        std::fs::remove_file(&note.path)?;
    }
    Ok(())
}

/// Filter notes by search query (matches title or body, preserving pinned/recency order or ranking).
pub fn filter<'a>(notes: &'a [QuickNote], query: &str) -> Vec<&'a QuickNote> {
    let q = query.trim();
    if q.is_empty() {
        return notes.iter().collect();
    }
    let q_low = q.to_lowercase();
    let mut hits: Vec<(i32, &QuickNote)> = notes
        .iter()
        .filter_map(|n| {
            let t_score = search::score(q, &n.title).map(|s| s + 100);
            let b_score = n.body.to_lowercase().contains(&q_low).then_some(50);
            let best = t_score.max(b_score)?;
            Some((best + if n.pinned { 20 } else { 0 }, n))
        })
        .collect();
    hits.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| b.1.updated.cmp(&a.1.updated)));
    hits.into_iter().map(|(_, n)| n).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_markdown_and_toggles_checkboxes() {
        let md = "# Release checklist\n## Before shipping\n- [ ] Run cargo test\n- [x] Build release\n- Polish animations\n> Ready for Zorin OS\n`cargo build --release`";
        let blocks = parse_blocks(md);
        assert_eq!(blocks.len(), 7);
        assert_eq!(blocks[0], MdBlock::Heading { level: 1, text: "Release checklist".into(), line: 0 });
        assert_eq!(blocks[1], MdBlock::Heading { level: 2, text: "Before shipping".into(), line: 1 });
        assert_eq!(blocks[2], MdBlock::Check { done: false, text: "Run cargo test".into(), line: 2 });
        assert_eq!(blocks[3], MdBlock::Check { done: true, text: "Build release".into(), line: 3 });
        assert_eq!(blocks[4], MdBlock::Bullet { text: "Polish animations".into(), line: 4 });
        assert_eq!(blocks[5], MdBlock::Quote { text: "Ready for Zorin OS".into(), line: 5 });
        assert_eq!(blocks[6], MdBlock::Code { text: "cargo build --release".into(), line: 6 });

        let toggled = toggle_checkbox(md, 2).unwrap();
        assert!(toggled.contains("- [x] Run cargo test"));
        let back = toggle_checkbox(&toggled, 2).unwrap();
        assert!(back.contains("- [ ] Run cargo test"));
    }

    #[test]
    fn crud_roundtrip_as_plain_md_files() {
        let dir = std::env::temp_dir().join(format!("smooth-notes-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut a = create(&dir, "Meeting notes", "- [ ] Call Anna\n- Ship v0.7", 1_700_000_001);
        let b = create(&dir, "Ideas", "Try GPU backend", 1_700_000_002);
        a.pinned = true;
        save(&mut a, 1_700_000_003).unwrap();

        let loaded = load_all(&dir);
        assert_eq!(loaded.len(), 2);
        assert_eq!(loaded[0].title, "Meeting notes");
        assert!(loaded[0].pinned);
        assert_eq!(loaded[1].title, "Ideas");
        assert_eq!(filter(&loaded, "gpu").len(), 1);
        assert_eq!(filter(&loaded, "gpu")[0].id, b.id);

        delete(&a).unwrap();
        delete(&b).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
    }
}
