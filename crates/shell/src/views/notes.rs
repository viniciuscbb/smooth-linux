//! Quick Markdown / TXT notes workspace (`~/.local/share/smooth/notes/*.md`).
//! Split-pane editorial layout: searchable note list on the left, live Markdown + interactive
//! checklist workspace on the right with instant auto-save.
use super::home::ago;
use crate::state::*;
use crate::ui::*;
use smooth_compose::Align;
use smooth_core::i18n::tr;
use smooth_core::notes::{self, MdBlock};
use smooth_core::rect;

const W: f32 = 696.0;
const H: f32 = 524.0;
const SIDE: f32 = 232.0;
const PAD: f32 = 16.0;

pub fn size(ctx: Ctx) -> (f32, f32) {
    (W.min(ctx.w - 24.0), H.min(ctx.h - 90.0))
}

pub fn draw(ui: &mut Ui) {
    let (st, c) = (ui.st, ui.c);
    let mut a = ui.p.area();

    // Left sidebar: search, new note, note cards, open folder
    let mut side = a.cut_left(SIDE).inset(12.0, 14.0);
    let mut top = side.cut_top(36.0);
    ui.button(top.cut_right(36.0), Some(g::ADD), "", Kind::Primary, Act::QuickNoteNew).label = tr("New note").into();
    top.cut_right(6.0);
    ui.field(top, Field::NoteSearch, tr("Search notes"), Some(g::SEARCH), 12.5);
    side.cut_top(10.0);

    let foot = side.cut_bottom(32.0);
    ui.button(foot, Some(g::FOLDER), tr("Open folder"), Kind::Quiet, Act::QuickNotesFolder);
    side.cut_bottom(6.0);

    let filtered = notes::filter(&st.quick_notes, st.draft(Field::NoteSearch));
    let active = st.current_note().map(|n| n.id.as_str());
    if filtered.is_empty() {
        ui.empty(side, g::NOTE, tr("No notes yet"), "");
    } else {
        let max_cards = (side.h / 60.0).floor().max(1.0) as usize;
        for n in filtered.iter().take(max_cards) {
            let r = side.cut_top(58.0).inset(0.0, 2.0);
            let on = active == Some(n.id.as_str());
            if on {
                ui.p.fill(r, 12.0, c.raised);
                ui.out.ring = Some((r, 12.0));
            } else {
                ui.p.fill(r, 12.0, c.card);
            }
            ui.spot(r, &n.title, 12.0, Act::QuickNoteSelect(n.id.clone())).role = Role::Radio(on);
            let mut q = r.inset(11.0, 7.0);
            let mut head = q.cut_top(19.0);
            let stamp = ago(st, n.updated);
            let sw = ui.p.measure(&stamp, 10.8, 400) + 4.0;
            ui.right(&stamp, head.cut_right(sw), 10.8, 400, c.faint);
            if n.pinned {
                ui.p.icon(g::PIN, head.cut_right(16.0), 10.5, c.accent);
            }
            ui.text(&n.title, head, 12.8, 600, c.text);
            let snip = notes::snippet(&n.body);
            let sub = if snip.is_empty() { tr("Note").to_string() } else { snip };
            ui.text(&sub, q, 11.5, 400, c.dim);
        }
    }

    // Subtle vertical divider
    ui.p.fill(rect(a.x, a.y + 14.0, 1.0, a.h - 28.0), 0.0, c.line);

    // Right workspace: title bar + rendered interactive Markdown body + bottom composer
    let mut main = a.inset(PAD + 4.0, PAD);
    let Some(note) = st.current_note() else {
        ui.empty(
            main,
            g::NOTE,
            tr("No notes yet"),
            tr("Saved as plain Markdown files in your notes folder"),
        );
        let btn = rect(main.cx() - 78.0, main.cy() + 54.0, 156.0, 36.0);
        ui.button(btn, Some(g::ADD), tr("New note"), Kind::Primary, Act::QuickNoteNew);
        return;
    };

    // Toolbar + editable title
    let mut bar = main.cut_top(38.0);
    ui.icon_button(bar.cut_right(32.0).center(30.0, 30.0), g::CLOSE, tr("Close"), Act::Close);
    ui.icon_button(bar.cut_right(32.0).center(30.0, 30.0), g::DELETE, tr("Delete"), Act::QuickNoteDelete(note.id.clone()));
    ui.icon_button(bar.cut_right(32.0).center(30.0, 30.0), g::EDIT, tr("Open in editor"), Act::QuickNoteOpenExt(note.id.clone()));
    ui.icon_button(bar.cut_right(32.0).center(30.0, 30.0), g::COPY, tr("Copy"), Act::QuickNoteCopy(note.id.clone()));
    let pin_spot = ui.icon_button(
        bar.cut_right(32.0).center(30.0, 30.0),
        if note.pinned { g::UNPIN } else { g::PIN },
        if note.pinned { tr("Unpin") } else { tr("Keep") },
        Act::QuickNotePin(note.id.clone()),
    );
    pin_spot.role = Role::Toggle(note.pinned);
    bar.cut_right(8.0);
    ui.field(bar, Field::NoteTitle, tr("Note title"), None, 15.0);
    main.cut_top(10.0);

    // Bottom Markdown composer + formatting chips
    let mut compose_row = main.cut_bottom(38.0);
    ui.button(compose_row.cut_right(38.0), Some(g::ADD), "", Kind::Primary, Act::Submit(Field::NoteLine)).label = tr("Send").into();
    compose_row.cut_right(6.0);
    ui.field(compose_row, Field::NoteLine, tr("Add line, # heading, or - [ ] task…"), None, 12.8);
    main.cut_bottom(6.0);

    let mut chips = main.cut_bottom(26.0);
    for (label, prefix) in [("#", "# "), ("##", "## "), ("☐", "- [ ] "), ("•", "- "), ("❝", "> ")] {
        let cw = 34.0;
        let r = chips.cut_left(cw);
        ui.p.fill(r, 8.0, c.card);
        ui.center(label, r, 12.0, 600, c.dim);
        ui.spot(r, label, 8.0, Act::QuickNoteInsertPrefix(prefix.into()));
        chips.cut_left(6.0);
    }
    let meta = note.path.file_name().and_then(|s| s.to_str()).unwrap_or("note.md");
    ui.right(meta, chips, 11.0, 400, c.faint);
    main.cut_bottom(8.0);

    // Scrollable interactive Markdown body
    let blocks = notes::parse_blocks(&note.body);
    if blocks.is_empty() {
        ui.empty(main, g::NOTE, tr("Quick notes"), tr("Add line, # heading, or - [ ] task…"));
    } else {
        let total = measure_blocks(ui, &blocks, main.w);
        ui.out.body = Some((main, total + 12.0));
    }
}

fn block_height(ui: &Ui, b: &MdBlock, w: f32) -> f32 {
    let sh = ui.p.shared();
    match b {
        MdBlock::Heading { level: 1, text, .. } => sh.measure(text, 16.5, 600, Some(w - 36.0)).1 + 14.0,
        MdBlock::Heading { level: 2, text, .. } => sh.measure(text, 14.5, 600, Some(w - 36.0)).1 + 12.0,
        MdBlock::Heading { text, .. } => sh.measure(text, 13.5, 600, Some(w - 36.0)).1 + 10.0,
        MdBlock::Check { text, .. } => (sh.measure(text, 13.0, 400, Some(w - 64.0)).1 + 12.0).max(34.0),
        MdBlock::Bullet { text, .. } => (sh.measure(text, 13.0, 400, Some(w - 52.0)).1 + 10.0).max(28.0),
        MdBlock::Quote { text, .. } => (sh.measure(text, 12.5, 400, Some(w - 52.0)).1 + 18.0).max(34.0),
        MdBlock::Code { text, .. } => (sh.measure(text, 12.0, 500, Some(w - 52.0)).1 + 16.0).max(30.0),
        MdBlock::Text { text, .. } => (sh.measure(text, 13.0, 400, Some(w - 36.0)).1 + 10.0).max(26.0),
    }
}

fn measure_blocks(ui: &Ui, blocks: &[MdBlock], w: f32) -> f32 {
    blocks.iter().map(|b| block_height(ui, b, w)).sum()
}

pub fn body(ui: &mut Ui) {
    let (st, c) = (ui.st, ui.c);
    let Some(note) = st.current_note() else { return };
    let mut a = ui.p.area();
    let blocks = notes::parse_blocks(&note.body);
    let id = note.id.clone();

    for b in &blocks {
        let h = block_height(ui, b, a.w);
        let mut r = a.cut_top(h);
        let line_idx = b.line();
        match b {
            MdBlock::Heading { level, text, .. } => {
                let del = r.cut_right(26.0).center(22.0, 22.0);
                ui.icon_button(del, g::CLOSE, tr("Delete"), Act::QuickNoteDelLine(id.clone(), line_idx));
                let sz = match level {
                    1 => 16.5,
                    2 => 14.5,
                    _ => 13.5,
                };
                if *level == 1 {
                    ui.p.fill(rect(r.x, r.y + 6.0, 3.0, (r.h - 14.0).max(12.0)), 1.5, c.accent);
                    r.cut_left(10.0);
                }
                ui.p.text(text, r.inset(0.0, 4.0), smooth_compose::TextStyle { size: sz, weight: 600, align: Align::Left, color: c.text, wrap: true });
            }
            MdBlock::Check { done, text, .. } => {
                let hit = rect(r.x, r.y + 1.0, r.w - 28.0, r.h - 2.0);
                let s = ui.spot(hit, text, 9.0, Act::QuickNoteCheck(id.clone(), line_idx));
                s.role = Role::Toggle(*done);
                let del = r.cut_right(26.0).center(22.0, 22.0);
                ui.icon_button(del, g::CLOSE, tr("Delete"), Act::QuickNoteDelLine(id.clone(), line_idx));
                let box_r = r.cut_left(24.0).center(18.0, 18.0);
                if *done {
                    ui.p.fill(box_r, 6.0, c.accent);
                    ui.p.icon(g::CHECK, box_r, 11.0, c.on_accent);
                } else {
                    ui.p.stroke(box_r, 6.0, 1.6, c.faint);
                }
                r.cut_left(8.0);
                ui.p.text(
                    text,
                    r.inset(0.0, 5.0),
                    smooth_compose::TextStyle { size: 13.0, weight: 400, align: Align::Left, color: if *done { c.faint } else { c.text }, wrap: true },
                );
            }
            MdBlock::Bullet { text, .. } => {
                let del = r.cut_right(26.0).center(22.0, 22.0);
                ui.icon_button(del, g::CLOSE, tr("Delete"), Act::QuickNoteDelLine(id.clone(), line_idx));
                let dot = r.cut_left(16.0);
                ui.p.circle(dot.cx(), dot.y + 13.0, 2.6, c.accent);
                r.cut_left(4.0);
                ui.p.text(text, r.inset(0.0, 4.0), smooth_compose::TextStyle { size: 13.0, weight: 400, align: Align::Left, color: c.text, wrap: true });
            }
            MdBlock::Quote { text, .. } => {
                let del = r.cut_right(26.0).center(22.0, 22.0);
                ui.icon_button(del, g::CLOSE, tr("Delete"), Act::QuickNoteDelLine(id.clone(), line_idx));
                r.cut_right(4.0);
                let card = r.inset(0.0, 3.0);
                ui.p.fill(card, 10.0, c.card);
                ui.p.fill(rect(card.x + 6.0, card.y + 6.0, 3.0, (card.h - 12.0).max(8.0)), 1.5, c.accent.alpha(0.75));
                let inner = card.inset(16.0, 6.0);
                ui.p.text(text, inner, smooth_compose::TextStyle { size: 12.5, weight: 400, align: Align::Left, color: c.dim, wrap: true });
            }
            MdBlock::Code { text, .. } => {
                let del = r.cut_right(26.0).center(22.0, 22.0);
                ui.icon_button(del, g::CLOSE, tr("Delete"), Act::QuickNoteDelLine(id.clone(), line_idx));
                r.cut_right(4.0);
                let card = r.inset(0.0, 2.0);
                ui.p.fill(card, 9.0, c.well);
                let inner = card.inset(12.0, 5.0);
                ui.p.text(text, inner, smooth_compose::TextStyle { size: 12.0, weight: 500, align: Align::Left, color: c.accent.mix(c.text, 0.55), wrap: true });
            }
            MdBlock::Text { text, .. } => {
                let del = r.cut_right(26.0).center(22.0, 22.0);
                ui.icon_button(del, g::CLOSE, tr("Delete"), Act::QuickNoteDelLine(id.clone(), line_idx));
                ui.p.text(text, r.inset(0.0, 4.0), smooth_compose::TextStyle { size: 13.0, weight: 400, align: Align::Left, color: c.text, wrap: true });
            }
        }
    }
}
