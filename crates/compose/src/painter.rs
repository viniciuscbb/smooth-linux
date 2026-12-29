//! A small vocabulary for drawing interface: rounded boxes, text, icons, rings, charts.
//! All coordinates are device-independent pixels, rasterised with `tiny-skia` + `cosmic-text`.
use crate::gfx::Gfx;
use crate::icons;
use crate::reading::{reads_rtl, shown};
use cosmic_text::{fontdb, Attrs, Buffer, Family, FontSystem, Metrics, Shaping, SwashCache, Weight, Wrap};
use smooth_shapes::color::Color;
use smooth_shapes::{rect, Rect};
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};
use tiny_skia::{
    FillRule, FilterQuality, GradientStop, LineCap, LineJoin, LinearGradient, Mask, Paint,
    PathBuilder, Pixmap, PixmapPaint, Point, SpreadMode, Stroke, Transform,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub enum Align {
    #[default]
    Left,
    Center,
    Right,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TextStyle {
    pub size: f32,
    pub weight: u16,
    pub align: Align,
    pub color: Color,
    /// Break into lines instead of ending with an ellipsis.
    pub wrap: bool,
}

/// The size of a line of text, by its text, size, weight and digits.
type Widths = HashMap<(String, u32, u16, char), (f32, f32)>;

/// The sign that points the other way, for those that mean "back" and "further".
fn turned(glyph: char) -> char {
    match glyph {
        '\u{e76b}' => '\u{e76c}',
        '\u{e76c}' => '\u{e76b}',
        '\u{e72b}' => '\u{e72a}',
        g => g,
    }
}

/// Fonts; shared across the whole process.
pub struct Shared {
    pub(crate) fonts: RefCell<FontSystem>,
    pub(crate) swash: RefCell<SwashCache>,
    family: RefCell<Option<String>>,
    locale: RefCell<String>,
    zero: Cell<char>,
    widths: RefCell<Widths>,
    /// Texts that did not fit; only kept once `cut()` has been asked for.
    cut: RefCell<Option<std::collections::BTreeSet<String>>>,
    /// Whether the full system font database has been scanned (lazy fallback for custom fonts).
    full_db: Cell<bool>,
}

fn load_font_file(db: &mut fontdb::Database, seen: &mut HashSet<PathBuf>, p: &Path) {
    if p.is_file() && seen.insert(p.to_path_buf()) {
        let _ = db.load_font_file(p);
    }
}

fn load_font_dir_shallow(db: &mut fontdb::Database, seen: &mut HashSet<PathBuf>, dir: &Path) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    for e in entries.flatten() {
        let p = e.path();
        if p.is_file() {
            if let Some(ext) = p.extension().and_then(|s| s.to_str()) {
                if matches!(ext.to_ascii_lowercase().as_str(), "ttf" | "otf" | "ttc" | "otc") {
                    load_font_file(db, seen, &p);
                }
            }
        }
    }
}

fn fc_match_files(pattern: &str, max: usize) -> Vec<PathBuf> {
    let out = Command::new("fc-match")
        .args(["-s", "-f", "%{file}\n", pattern])
        .stderr(Stdio::null())
        .output();
    let Ok(out) = out else { return vec![] };
    if !out.status.success() {
        return vec![];
    }
    let mut files = Vec::new();
    for line in String::from_utf8_lossy(&out.stdout).lines() {
        let p = PathBuf::from(line.trim());
        if p.is_file() && !files.contains(&p) {
            files.push(p);
            if files.len() >= max {
                break;
            }
        }
    }
    files
}

/// Build a fast startup `FontSystem` loading only essential UI, fallback, CJK, and emoji font
/// files directly from disk (zero subprocesses, ~15 files) instead of scanning thousands of system
/// font files on cold boot.
fn fast_font_system() -> (FontSystem, bool) {
    let mut db = fontdb::Database::new();
    let mut seen = HashSet::new();

    // Load Inter (regular/medium/semibold/bold/italic) directly with zero subprocesses.
    for dir in [
        "/usr/share/fonts/truetype/inter-zorin-os",
        "/usr/share/fonts/truetype/inter",
        "/usr/share/fonts/opentype/inter",
    ] {
        for file in [
            "Inter-Regular.ttf",
            "Inter-Medium.ttf",
            "Inter-SemiBold.ttf",
            "Inter-Bold.ttf",
            "Inter-Italic.ttf",
            "Inter-SemiBoldItalic.ttf",
            "Inter-BoldItalic.ttf",
            "Inter-Regular.otf",
            "Inter-Medium.otf",
            "Inter-SemiBold.otf",
            "Inter-Bold.otf",
        ] {
            load_font_file(&mut db, &mut seen, &Path::new(dir).join(file));
        }
    }
    // Load crisp sans, mono, emoji, CJK, and international script fallbacks directly from standard Linux paths.
    for path in [
        "/usr/share/fonts/truetype/noto/NotoSans-Regular.ttf",
        "/usr/share/fonts/truetype/noto/NotoSans-Bold.ttf",
        "/usr/share/fonts/truetype/noto/NotoSansArabic-Regular.ttf",
        "/usr/share/fonts/truetype/noto/NotoSansDevanagari-Regular.ttf",
        "/usr/share/fonts/truetype/noto/NotoSansBengali-Regular.ttf",
        "/usr/share/fonts/truetype/noto/NotoSansThai-Regular.ttf",
        "/usr/share/fonts/truetype/noto/NotoSansHebrew-Regular.ttf",
        "/usr/share/fonts/truetype/ubuntu/Ubuntu-R.ttf",
        "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
        "/usr/share/fonts/truetype/dejavu/DejaVuSans-Bold.ttf",
        "/usr/share/fonts/truetype/dejavu/DejaVuSansMono.ttf",
        "/usr/share/fonts/truetype/noto/NotoColorEmoji.ttf",
        "/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc",
    ] {
        load_font_file(&mut db, &mut seen, Path::new(path));
    }
    // Non-Debian/Ubuntu fallback: single `fc-match` call only if standard paths were absent.
    if db.is_empty() {
        for p in fc_match_files("Inter,sans-serif", 8) {
            load_font_file(&mut db, &mut seen, &p);
        }
    }
    if db.is_empty() {
        return (FontSystem::new(), true);
    }
    if db.faces().any(|f| f.families.iter().any(|(n, _)| n.eq_ignore_ascii_case("Inter"))) {
        db.set_sans_serif_family("Inter");
    } else {
        let first = db.faces().next().and_then(|f| f.families.first().map(|(n, _)| n.clone()));
        if let Some(first) = first {
            db.set_sans_serif_family(first);
        }
    }
    let locale = std::env::var("LC_ALL")
        .or_else(|_| std::env::var("LANG"))
        .unwrap_or_else(|_| "en-US".into());
    (FontSystem::new_with_locale_and_db(locale, db), false)
}

impl Shared {
    pub(crate) fn new() -> crate::Result<Self> {
        let (fonts, full_db) = fast_font_system();
        let has_inter = fonts.db().faces().any(|f| f.families.iter().any(|(n, _)| n.eq_ignore_ascii_case("Inter")));
        let default_fam = if has_inter { Some("Inter".to_string()) } else { None };
        Ok(Self {
            fonts: RefCell::new(fonts),
            swash: RefCell::new(SwashCache::new()),
            family: RefCell::new(default_fam),
            locale: RefCell::new(String::new()),
            zero: Cell::new('0'),
            widths: RefCell::new(HashMap::new()),
            cut: RefCell::new(None),
            full_db: Cell::new(full_db),
        })
    }
    /// Load a user-chosen font family on demand (first via fast `fc-match`, then full system scan).
    fn ensure_family_loaded(&self, name: &str) {
        if name.is_empty() || self.has_family(name) {
            return;
        }
        let mut seen = HashSet::new();
        {
            let mut fs = self.fonts.borrow_mut();
            for pat in [name.to_string(), format!("{name}:weight=semibold"), format!("{name}:weight=bold")] {
                for p in fc_match_files(&pat, 2) {
                    if let Some(dir) = p.parent() {
                        load_font_dir_shallow(fs.db_mut(), &mut seen, dir);
                    } else {
                        load_font_file(fs.db_mut(), &mut seen, &p);
                    }
                }
            }
        }
        if !self.has_family(name) && !self.full_db.replace(true) {
            self.fonts.borrow_mut().db_mut().load_system_fonts();
        }
    }
    /// Language tag (such as `zh-TW` or `ja`) and the first digit of the locale. Returns whether that is news.
    pub fn set_locale(&self, tag: &str, zero: char) -> bool {
        let mut loc = self.locale.borrow_mut();
        let news = self.zero.replace(zero) != zero || *loc != tag;
        if news {
            *loc = tag.into();
            self.widths.borrow_mut().clear();
        }
        news
    }
    /// Texts that had to end with `…` since the last call, and starts recording them.
    pub fn cut(&self) -> Vec<String> {
        self.cut.replace(Some(Default::default())).into_iter().flatten().collect()
    }
    /// The typefaces installed on the system, sorted alphabetically.
    pub fn families(&self) -> Vec<String> {
        let mut all: Vec<String> = if let Ok(out) = Command::new("fc-list").args([":", "family"]).stderr(Stdio::null()).output() {
            if out.status.success() {
                String::from_utf8_lossy(&out.stdout)
                    .lines()
                    .flat_map(|l| l.split(','))
                    .map(str::trim)
                    .filter(|n| !n.is_empty() && !n.to_ascii_lowercase().contains("emoji") && !n.to_ascii_lowercase().contains("symbol") && !n.to_ascii_lowercase().contains("dingbat"))
                    .map(String::from)
                    .collect()
            } else {
                vec![]
            }
        } else {
            vec![]
        };
        if all.is_empty() {
            all = self
                .fonts
                .borrow()
                .db()
                .faces()
                .flat_map(|f| f.families.iter().map(|(n, _)| n.clone()))
                .collect();
        }
        all.sort_by_cached_key(|n| n.to_lowercase());
        all.dedup();
        all
    }
    /// Empty name: use the system default sans-serif typeface (`Inter` if installed).
    pub fn set_family(&self, name: &str) {
        if !name.is_empty() {
            self.ensure_family_loaded(name);
        }
        let resolved = if name.is_empty() || !self.has_family(name) {
            if self.has_family("Inter") { Some("Inter".to_string()) } else { None }
        } else {
            Some(name.to_string())
        };
        *self.family.borrow_mut() = resolved;
        self.widths.borrow_mut().clear();
    }
    pub fn has_family(&self, name: &str) -> bool {
        self.fonts.borrow().db().faces().any(|f| f.families.iter().any(|(n, _)| n.eq_ignore_ascii_case(name)))
    }
    fn make_attrs<'a>(family: &'a Option<String>, weight: u16) -> Attrs<'a> {
        let fam = match family.as_deref() {
            Some(n) => Family::Name(n),
            None => Family::SansSerif,
        };
        Attrs::new().family(fam).weight(Weight(weight.clamp(100, 900)))
    }
    fn layout_buffer(&self, text: &str, size: f32, weight: u16, wrap_w: Option<f32>) -> (Buffer, f32, f32) {
        let size = size.max(1.0);
        let line_h = (size * 1.32).max(1.0);
        let mut fonts = self.fonts.borrow_mut();
        let fam = self.family.borrow().clone();
        let mut buf = Buffer::new(&mut fonts, Metrics::new(size, line_h));
        buf.set_wrap(&mut fonts, if wrap_w.is_some() { Wrap::Word } else { Wrap::None });
        buf.set_size(&mut fonts, Some(wrap_w.unwrap_or(1e5)), Some(1e5));
        buf.set_text(&mut fonts, text, Self::make_attrs(&fam, weight), Shaping::Advanced);
        buf.shape_until_scroll(&mut fonts, false);
        let mut max_w = 0.0f32;
        let mut lines = 0usize;
        for run in buf.layout_runs() {
            max_w = max_w.max(run.line_w);
            lines += 1;
        }
        let total_h = (lines.max(1) as f32) * line_h;
        (buf, max_w, total_h)
    }
    /// Width and height of one line, or of a wrapped paragraph.
    pub fn measure(&self, text: &str, size: f32, weight: u16, wrap: Option<f32>) -> (f32, f32) {
        self.measured(text, size, weight, wrap, self.zero.get())
    }
    fn measured(&self, text: &str, size: f32, weight: u16, wrap: Option<f32>, zero: char) -> (f32, f32) {
        if text.is_empty() {
            return (0.0, size * 1.32);
        }
        if icons::is_weather_glyph(text) {
            return (size * 1.15, size * 1.15);
        }
        let key = (text.to_string(), (size * 100.0) as u32, weight, zero);
        if wrap.is_none() {
            if let Some(m) = self.widths.borrow().get(&key) {
                return *m;
            }
        }
        let s = shown(text, zero, false);
        let (_, w, h) = self.layout_buffer(&s, size, weight, wrap);
        let out = (w, h);
        if wrap.is_none() {
            let mut cache = self.widths.borrow_mut();
            if cache.len() > 2000 {
                cache.clear();
            }
            cache.insert(key, out);
        }
        out
    }
    /// How far below the middle of the line its letters stand.
    pub fn baseline(&self, text: &str, size: f32, weight: u16) -> f32 {
        let (buf, _, _) = self.layout_buffer(if text.is_empty() { "A" } else { text }, size, weight, None);
        if let Some(run) = buf.layout_runs().next() {
            let lh = (size * 1.32).max(1.0);
            (run.line_y - run.line_top) - lh * 0.5
        } else {
            size * 0.34
        }
    }
    /// How wide a typed line is (verbatim digits).
    pub fn typed(&self, text: &str, size: f32, weight: u16, _rtl: bool) -> f32 {
        if text.is_empty() {
            return 0.0;
        }
        self.layout_buffer(text, size, weight, None).1
    }
    /// How far from the left edge of a typed line the caret stands behind `at` characters.
    pub fn caret_at(&self, text: &str, size: f32, weight: u16, at: usize, rtl: bool) -> f32 {
        if text.is_empty() {
            return 0.0;
        }
        let (buf, w, _) = self.layout_buffer(text, size, weight, None);
        let total = text.chars().count();
        if at == 0 || at >= total {
            return if (at == 0) == rtl { w } else { 0.0 };
        }
        let byte_idx = text.char_indices().nth(at).map_or(text.len(), |(i, _)| i);
        if let Some(run) = buf.layout_runs().next() {
            let run_left = run.glyphs.iter().map(|g| g.x).fold(f32::INFINITY, f32::min);
            let run_left = if run_left.is_finite() { run_left } else { 0.0 };
            for g in run.glyphs.iter() {
                if byte_idx >= g.start && byte_idx < g.end {
                    let c0 = text[..g.start.min(text.len())].chars().count();
                    let c1 = text[..g.end.min(text.len())].chars().count();
                    let span = (c1 - c0).max(1) as f32;
                    let frac = (at.saturating_sub(c0) as f32 / span).clamp(0.0, 1.0);
                    let gx = g.x - run_left;
                    return if g.level.is_rtl() { gx + g.w * (1.0 - frac) } else { gx + g.w * frac };
                }
            }
            // Fallback: find glyph immediately preceding byte_idx
            let mut best = None;
            for g in run.glyphs.iter() {
                if g.end <= byte_idx {
                    let gx = g.x - run_left;
                    let edge = if g.level.is_rtl() { gx } else { gx + g.w };
                    best = Some((g.end, edge));
                }
            }
            if let Some((_, edge)) = best {
                return edge;
            }
        }
        if rtl { 0.0 } else { w }
    }
    /// Where the characters from `from` to `to` are: left and right edges from the left edge of a typed line.
    pub fn pieces(&self, text: &str, size: f32, weight: u16, (from, to): (usize, usize), _rtl: bool) -> Vec<(f32, f32)> {
        if from >= to || text.is_empty() {
            return vec![];
        }
        let b0 = text.char_indices().nth(from).map_or(text.len(), |(i, _)| i);
        let b1 = text.char_indices().nth(to).map_or(text.len(), |(i, _)| i);
        let (buf, _, _) = self.layout_buffer(text, size, weight, None);
        let mut all: Vec<(f32, f32)> = vec![];
        if let Some(run) = buf.layout_runs().next() {
            let run_left = run.glyphs.iter().map(|g| g.x).fold(f32::INFINITY, f32::min);
            let run_left = if run_left.is_finite() { run_left } else { 0.0 };
            for g in run.glyphs.iter() {
                if g.end > b0 && g.start < b1 {
                    let gx = g.x - run_left;
                    let (mut left, mut right) = (gx, gx + g.w);
                    all.retain(|p| {
                        let touch = p.0 <= right + 0.5 && left <= p.1 + 0.5;
                        if touch {
                            (left, right) = (left.min(p.0), right.max(p.1));
                        }
                        !touch
                    });
                    all.push((left, right));
                }
            }
        }
        all
    }
    /// Which character index of a typed line is at `x`, counted from its left edge.
    pub fn char_at(&self, text: &str, size: f32, weight: u16, x: f32, rtl: bool) -> usize {
        if text.is_empty() {
            return 0;
        }
        let (buf, w, _) = self.layout_buffer(text, size, weight, None);
        if rtl && (x <= 0.0 || x >= w) {
            return if x <= 0.0 { text.chars().count() } else { 0 };
        }
        if !rtl && x <= 0.0 {
            return 0;
        }
        if let Some(run) = buf.layout_runs().next() {
            let run_left = run.glyphs.iter().map(|g| g.x).fold(f32::INFINITY, f32::min);
            let run_left = if run_left.is_finite() { run_left } else { 0.0 };
            for g in run.glyphs.iter() {
                let gx = g.x - run_left;
                if x >= gx - 0.01 && x <= gx + g.w + 0.01 {
                    let c0 = text[..g.start.min(text.len())].chars().count();
                    let c1 = text[..g.end.min(text.len())].chars().count();
                    let span = (c1 - c0).max(1) as f32;
                    let frac = if g.w > 0.0 {
                        if g.level.is_rtl() { (gx + g.w - x) / g.w } else { (x - gx) / g.w }
                    } else {
                        0.0
                    };
                    return (c0 + (frac.clamp(0.0, 1.0) * span).round() as usize).min(c1);
                }
            }
            for g in run.glyphs.iter() {
                let gx = g.x - run_left;
                if x < gx + g.w * 0.5 {
                    return text[..g.start.min(text.len())].chars().count();
                }
            }
        }
        if rtl { 0 } else { text.chars().count() }
    }
}

static NEXT_BITMAP_ID: AtomicU64 = AtomicU64::new(1);

/// An image in main memory, premultiplied BGRA (matching upstream contract).
pub struct Bitmap {
    pub id: u64,
    pub w: u32,
    pub h: u32,
    /// Premultiplied BGRA.
    pub bgra: Vec<u8>,
    rgba: RefCell<Option<Rc<Pixmap>>>,
}

impl Bitmap {
    pub fn new(w: u32, h: u32, bgra: Vec<u8>) -> Rc<Bitmap> {
        assert_eq!(bgra.len(), (w * h * 4) as usize);
        let id = NEXT_BITMAP_ID.fetch_add(1, Ordering::Relaxed);
        Rc::new(Bitmap { id, w, h, bgra, rgba: RefCell::new(None) })
    }
    pub(crate) fn pixmap(&self) -> Option<Rc<Pixmap>> {
        let mut slot = self.rgba.borrow_mut();
        if let Some(pm) = slot.as_ref() {
            return Some(Rc::clone(pm));
        }
        if self.w == 0 || self.h == 0 {
            return None;
        }
        let mut rgba = self.bgra.clone();
        crate::effect::swap_rb(&mut rgba);
        let size = tiny_skia::IntSize::from_wh(self.w, self.h)?;
        let pm = Rc::new(Pixmap::from_vec(rgba, size)?);
        *slot = Some(Rc::clone(&pm));
        Some(pm)
    }
}

pub struct Painter<'a> {
    pub(crate) pm: RefCell<&'a mut Pixmap>,
    pub(crate) shared: &'a Shared,
    origin: (f32, f32),
    pub scale: f32,
    pub size: (f32, f32),
    seen: Rect,
    clips: Vec<Rect>,
    clip_mask: Option<Mask>,
    mirrored: bool,
    verbatim: Cell<bool>,
}

fn sk_col(v: Color) -> tiny_skia::Color {
    tiny_skia::Color::from_rgba(v.r.clamp(0.0, 1.0), v.g.clamp(0.0, 1.0), v.b.clamp(0.0, 1.0), v.a.clamp(0.0, 1.0))
        .unwrap_or(tiny_skia::Color::TRANSPARENT)
}

fn solid_paint(col: Color) -> Paint<'static> {
    let mut p = Paint::default();
    p.set_color(sk_col(col));
    p.anti_alias = true;
    p
}

impl<'a> Painter<'a> {
    pub(crate) fn new(pm: &'a mut Pixmap, _gfx: &'a Gfx, scale: f32, size: (f32, f32)) -> Self {
        Self::with_shared(pm, &_gfx.shared, scale, size)
    }
    pub(crate) fn with_shared(pm: &'a mut Pixmap, shared: &'a Shared, scale: f32, size: (f32, f32)) -> Self {
        Self {
            pm: RefCell::new(pm),
            shared,
            origin: (0.0, 0.0),
            scale,
            size,
            seen: rect(0.0, 0.0, size.0, size.1),
            clips: vec![],
            clip_mask: None,
            mirrored: false,
            verbatim: Cell::new(false),
        }
    }
    pub fn mirror(&mut self, on: bool) {
        self.mirrored = on;
    }
    pub fn mirrored(&self) -> bool {
        self.mirrored
    }
    pub fn verbatim(&self, draw: impl FnOnce()) {
        let before = self.verbatim.replace(true);
        draw();
        self.verbatim.set(before);
    }
    fn zero(&self) -> char {
        if self.verbatim.get() { '0' } else { self.shared.zero.get() }
    }
    fn at(&self, a: Rect) -> Rect {
        if self.mirrored { a.mirror(self.size.0) } else { a }
    }
    fn at_x(&self, x: f32) -> f32 {
        if self.mirrored { self.size.0 - x } else { x }
    }
    pub fn shared(&self) -> &'a Shared {
        self.shared
    }
    pub fn area(&self) -> Rect {
        rect(0.0, 0.0, self.size.0, self.size.1)
    }
    pub fn sees(&self, a: Rect) -> bool {
        let a = self.at(a);
        a.x < self.seen.right() && a.right() > self.seen.x && a.y < self.seen.bottom() && a.bottom() > self.seen.y
    }
    fn tf(&self) -> Transform {
        Transform::from_scale(self.scale, self.scale).pre_translate(self.origin.0, self.origin.1)
    }
    fn rebuild_mask(&mut self) {
        if self.clips.is_empty() {
            self.clip_mask = None;
            return;
        }
        let mut inter = self.clips[0];
        for r in &self.clips[1..] {
            let x0 = inter.x.max(r.x);
            let y0 = inter.y.max(r.y);
            let x1 = inter.right().min(r.right());
            let y1 = inter.bottom().min(r.bottom());
            inter = rect(x0, y0, (x1 - x0).max(0.0), (y1 - y0).max(0.0));
        }
        let (pw, ph) = {
            let pm = self.pm.borrow();
            (pm.width(), pm.height())
        };
        let Some(mut mask) = Mask::new(pw, ph) else {
            self.clip_mask = None;
            return;
        };
        if inter.w > 0.0 && inter.h > 0.0 {
            if let Some(p) = tiny_skia::Rect::from_xywh(
                inter.x * self.scale,
                inter.y * self.scale,
                inter.w * self.scale,
                inter.h * self.scale,
            )
            .map(PathBuilder::from_rect)
            {
                mask.fill_path(&p, FillRule::Winding, false, Transform::identity());
            }
        }
        self.clip_mask = Some(mask);
    }
    pub fn fill(&self, a: Rect, radius: f32, col: Color) {
        if col.a <= 0.0 || a.w <= 0.0 || a.h <= 0.0 || !self.sees(a) {
            return;
        }
        let a = self.at(a);
        if let Some(path) = icons::rounded_rect(a.x, a.y, a.w, a.h, radius) {
            self.pm.borrow_mut().fill_path(&path, &solid_paint(col), FillRule::Winding, self.tf(), self.clip_mask.as_ref());
        }
    }
    pub fn fill_gradient(&self, a: Rect, radius: f32, stops: &[(f32, Color)], horizontal: bool) {
        if a.w <= 0.0 || a.h <= 0.0 || stops.is_empty() || !self.sees(a) {
            return;
        }
        let start = Point::from_xy(self.at_x(a.x), a.y);
        let end = if horizontal { Point::from_xy(self.at_x(a.right()), a.y) } else { Point::from_xy(start.x, a.bottom()) };
        let a = self.at(a);
        let gstops: Vec<_> = stops.iter().map(|(pos, col)| GradientStop::new(pos.clamp(0.0, 1.0), sk_col(*col))).collect();
        let Some(shader) = LinearGradient::new(start, end, gstops, SpreadMode::Pad, Transform::identity()) else {
            return;
        };
        if let Some(path) = icons::rounded_rect(a.x, a.y, a.w, a.h, radius) {
            let mut paint = Paint::default();
            paint.shader = shader;
            paint.anti_alias = true;
            self.pm.borrow_mut().fill_path(&path, &paint, FillRule::Winding, self.tf(), self.clip_mask.as_ref());
        }
    }
    pub fn stroke(&self, a: Rect, radius: f32, width: f32, col: Color) {
        if col.a <= 0.0 || width <= 0.0 || a.w <= 0.0 || a.h <= 0.0 || !self.sees(a) {
            return;
        }
        let a = self.at(a).inset(width * 0.5, width * 0.5);
        let q = (radius - width * 0.5).max(0.0);
        if let Some(path) = icons::rounded_rect(a.x, a.y, a.w, a.h, q) {
            let st = Stroke { width, line_cap: LineCap::Round, line_join: LineJoin::Round, ..Default::default() };
            self.pm.borrow_mut().stroke_path(&path, &solid_paint(col), &st, self.tf(), self.clip_mask.as_ref());
        }
    }
    pub fn circle(&self, x: f32, y: f32, radius: f32, col: Color) {
        if col.a <= 0.0 || radius <= 0.0 {
            return;
        }
        if let Some(path) = PathBuilder::from_circle(self.at_x(x), y, radius) {
            self.pm.borrow_mut().fill_path(&path, &solid_paint(col), FillRule::Winding, self.tf(), self.clip_mask.as_ref());
        }
    }
    pub fn arc(&self, x: f32, y: f32, radius: f32, width: f32, from: f32, to: f32, col: Color) {
        if col.a <= 0.0 || radius <= 0.0 || width <= 0.0 || (to - from).abs() < 1e-4 {
            return;
        }
        let x = self.at_x(x);
        let steps = (((to - from).abs() * 32.0).ceil() as usize).max(8);
        let mut pb = PathBuilder::new();
        for i in 0..=steps {
            let a = from + (to - from) * (i as f32 / steps as f32);
            let px = x + radius * a.cos();
            let py = y + radius * a.sin();
            if i == 0 {
                pb.move_to(px, py);
            } else {
                pb.line_to(px, py);
            }
        }
        if let Some(path) = pb.finish() {
            let st = Stroke { width, line_cap: LineCap::Round, line_join: LineJoin::Round, ..Default::default() };
            self.pm.borrow_mut().stroke_path(&path, &solid_paint(col), &st, self.tf(), self.clip_mask.as_ref());
        }
    }
    /// Closed outlines filled with a colour, counted from the corner of `a`. One inside of another is a hole.
    pub fn contours(&self, all: &[Vec<(f32, f32)>], a: Rect, col: Color) {
        if col.a <= 0.0 || all.is_empty() || !self.sees(a) {
            return;
        }
        let a = self.at(a);
        let mut pb = PathBuilder::new();
        for o in all {
            let Some((first, rest)) = o.split_first() else { continue };
            pb.move_to(a.x + first.0, a.y + first.1);
            for p in rest {
                pb.line_to(a.x + p.0, a.y + p.1);
            }
            pb.close();
        }
        if let Some(path) = pb.finish() {
            self.pm.borrow_mut().fill_path(&path, &solid_paint(col), FillRule::EvenOdd, self.tf(), self.clip_mask.as_ref());
        }
    }
    pub fn ring(&self, x: f32, y: f32, radius: f32, width: f32, value: f32, col: Color, track: Color) {
        let start = -std::f32::consts::FRAC_PI_2;
        if let Some(path) = PathBuilder::from_circle(self.at_x(x), y, radius) {
            let st = Stroke { width, line_cap: LineCap::Round, ..Default::default() };
            self.pm.borrow_mut().stroke_path(&path, &solid_paint(track), &st, self.tf(), self.clip_mask.as_ref());
        }
        let v = value.clamp(0.0, 1.0);
        if v > 0.005 {
            self.arc(x, y, radius, width, start, start + v * std::f32::consts::TAU, col);
        }
    }
    pub fn chart(&self, a: Rect, values: &[f32], width: f32, col: Color, fill: bool) {
        if values.len() < 2 || a.w <= 0.0 || a.h <= 0.0 || !self.sees(a) {
            return;
        }
        let dx = a.w / (values.len() - 1) as f32;
        let pt = |i: usize, v: f32| (self.at_x(a.x + i as f32 * dx), a.bottom() - v.clamp(0.0, 1.0) * a.h);
        if fill {
            let mut pb = PathBuilder::new();
            let first_x = pt(0, values[0]).0;
            let last_x = pt(values.len() - 1, values[values.len() - 1]).0;
            pb.move_to(first_x, a.bottom());
            for (i, &v) in values.iter().enumerate() {
                let (px, py) = pt(i, v);
                pb.line_to(px, py);
            }
            pb.line_to(last_x, a.bottom());
            pb.close();
            if let Some(path) = pb.finish() {
                let gstops = vec![
                    GradientStop::new(0.0, sk_col(col.alpha(col.a * 0.28))),
                    GradientStop::new(1.0, sk_col(col.alpha(0.0))),
                ];
                if let Some(shader) = LinearGradient::new(Point::from_xy(a.x, a.y), Point::from_xy(a.x, a.bottom()), gstops, SpreadMode::Pad, Transform::identity()) {
                    let mut p = Paint::default();
                    p.shader = shader;
                    p.anti_alias = true;
                    self.pm.borrow_mut().fill_path(&path, &p, FillRule::Winding, self.tf(), self.clip_mask.as_ref());
                }
            }
        }
        let mut pb = PathBuilder::new();
        for (i, &v) in values.iter().enumerate() {
            let (px, py) = pt(i, v);
            if i == 0 {
                pb.move_to(px, py);
            } else {
                pb.line_to(px, py);
            }
        }
        if let Some(path) = pb.finish() {
            let st = Stroke { width, line_cap: LineCap::Round, line_join: LineJoin::Round, ..Default::default() };
            self.pm.borrow_mut().stroke_path(&path, &solid_paint(col), &st, self.tf(), self.clip_mask.as_ref());
        }
    }
    pub fn text(&self, s: &str, a: Rect, t: TextStyle) {
        if s.is_empty() || t.color.a <= 0.0 || a.w <= 0.5 || a.h <= 0.5 || !self.sees(a) {
            return;
        }
        // Custom vector weather symbols (sharp, no emoji font needed)
        if icons::is_weather_glyph(s) {
            let ma = self.at(a);
            let shifted = rect(ma.x + self.origin.0, ma.y + self.origin.1, ma.w, ma.h);
            let align = match t.align {
                Align::Left if self.mirrored => Align::Right,
                Align::Right if self.mirrored => Align::Left,
                other => other,
            };
            let icon_rect = match align {
                Align::Left => rect(shifted.x, shifted.y, t.size.min(shifted.w), shifted.h),
                Align::Center => shifted,
                Align::Right => rect(shifted.right() - t.size.min(shifted.w), shifted.y, t.size.min(shifted.w), shifted.h),
            };
            icons::draw_weather(*self.pm.borrow_mut(), s, icon_rect, t.size * 1.05, t.color, self.scale);
            return;
        }
        // Single PUA glyph passed through text()
        if s.chars().count() == 1 {
            if let Some(ch) = s.chars().next() {
                if ('\u{E000}'..='\u{F8FF}').contains(&ch) {
                    self.icon(ch, a, t.size, t.color);
                    return;
                }
            }
        }
        let rtl = self.mirrored && reads_rtl(s);
        let disp = shown(s, self.zero(), rtl);
        let align = match t.align {
            Align::Left if self.mirrored => Align::Right,
            Align::Right if self.mirrored => Align::Left,
            other => other,
        };
        let a = self.at(a);
        let k = self.scale;
        let px_size = (t.size * k).max(1.0);
        let line_h = (t.size * 1.32 * k).max(1.0);
        let mut fonts = self.shared.fonts.borrow_mut();
        let mut swash = self.shared.swash.borrow_mut();
        let fam = self.shared.family.borrow().clone();
        let attrs = Shared::make_attrs(&fam, t.weight);
        let draw_str: String = if !t.wrap && a.w > 8.0 {
            let e = ellipsize(&mut fonts, &disp, attrs, px_size, line_h, a.w * k);
            if e != disp.as_ref() {
                if let Some(cut) = self.shared.cut.borrow_mut().as_mut() {
                    cut.insert(s.to_string());
                }
            }
            e
        } else {
            disp.into_owned()
        };
        let mut buf = Buffer::new(&mut fonts, Metrics::new(px_size, line_h));
        buf.set_wrap(&mut fonts, if t.wrap { Wrap::Word } else { Wrap::None });
        buf.set_size(&mut fonts, Some(a.w * k), Some(if t.wrap { a.h * k } else { 1e5 }));
        buf.set_text(&mut fonts, &draw_str, attrs, Shaping::Advanced);
        buf.shape_until_scroll(&mut fonts, false);

        let lines_count = buf.layout_runs().count().max(1);
        let base_y = if t.wrap {
            (a.y + self.origin.1) * k
        } else {
            (a.y + self.origin.1) * k + (a.h * k - lines_count as f32 * line_h) * 0.5
        };
        let base_x = (a.x + self.origin.0) * k;
        let mut pm = self.pm.borrow_mut();
        let pm_w = pm.width();
        let pm_h = pm.height();
        let clip_x0 = ((a.x + self.origin.0) * k).floor().max(0.0) as i32;
        let clip_y0 = ((a.y + self.origin.1) * k).floor().max(0.0) as i32;
        let clip_x1 = ((a.right() + self.origin.0) * k).ceil().min(pm_w as f32) as i32;
        let clip_y1 = ((a.bottom() + self.origin.1) * k).ceil().min(pm_h as f32) as i32;

        let cr = (t.color.r.clamp(0.0, 1.0) * 255.0) as f32;
        let cg = (t.color.g.clamp(0.0, 1.0) * 255.0) as f32;
        let cb = (t.color.b.clamp(0.0, 1.0) * 255.0) as f32;
        let ca = t.color.a.clamp(0.0, 1.0);
        let pw = pm_w as i32;
        let ph = pm_h as i32;
        let mask_data = self.clip_mask.as_ref().map(|m| m.data());
        let data = pm.data_mut();

        for run in buf.layout_runs() {
            let run_left = run.glyphs.iter().map(|g| g.x).fold(f32::INFINITY, f32::min);
            let run_left = if run_left.is_finite() { run_left } else { 0.0 };
            let align_dx = match align {
                Align::Left => -run_left,
                Align::Center => (a.w * k - run.line_w) * 0.5 - run_left,
                Align::Right => a.w * k - run.line_w - run_left,
            };
            let line_top = base_y + run.line_top;
            for glyph in run.glyphs.iter() {
                let phys = glyph.physical((base_x + align_dx, line_top + run.line_y - run.line_top), 1.0);
                let Some(img) = swash.get_image(&mut fonts, phys.cache_key) else { continue };
                let gx = phys.x + img.placement.left;
                let gy = phys.y - img.placement.top;
                let iw = img.placement.width as i32;
                let ih = img.placement.height as i32;
                match img.content {
                    cosmic_text::SwashContent::Mask => {
                        for iy in 0..ih {
                            let py = gy + iy;
                            if py < clip_y0 || py >= clip_y1 || py < 0 || py >= ph {
                                continue;
                            }
                            for ix in 0..iw {
                                let px = gx + ix;
                                if px < clip_x0 || px >= clip_x1 || px < 0 || px >= pw {
                                    continue;
                                }
                                let idx = (py * pw + px) as usize;
                                let mut cov = img.data[(iy * iw + ix) as usize] as f32 / 255.0;
                                if let Some(md) = mask_data {
                                    cov *= md[idx] as f32 / 255.0;
                                }
                                let sa = cov * ca;
                                if sa <= 0.001 {
                                    continue;
                                }
                                let o = idx * 4;
                                let inv = 1.0 - sa;
                                data[o] = (cr * sa + data[o] as f32 * inv).round().clamp(0.0, 255.0) as u8;
                                data[o + 1] = (cg * sa + data[o + 1] as f32 * inv).round().clamp(0.0, 255.0) as u8;
                                data[o + 2] = (cb * sa + data[o + 2] as f32 * inv).round().clamp(0.0, 255.0) as u8;
                                data[o + 3] = (255.0 * sa + data[o + 3] as f32 * inv).round().clamp(0.0, 255.0) as u8;
                            }
                        }
                    }
                    cosmic_text::SwashContent::Color => {
                        for iy in 0..ih {
                            let py = gy + iy;
                            if py < clip_y0 || py >= clip_y1 || py < 0 || py >= ph {
                                continue;
                            }
                            for ix in 0..iw {
                                let px = gx + ix;
                                if px < clip_x0 || px >= clip_x1 || px < 0 || px >= pw {
                                    continue;
                                }
                                let sidx = ((iy * iw + ix) * 4) as usize;
                                let sa = (img.data[sidx + 3] as f32 / 255.0) * ca;
                                if sa <= 0.001 {
                                    continue;
                                }
                                let idx = (py * pw + px) as usize;
                                let o = idx * 4;
                                let inv = 1.0 - sa;
                                data[o] = (img.data[sidx] as f32 * sa + data[o] as f32 * inv).round().clamp(0.0, 255.0) as u8;
                                data[o + 1] = (img.data[sidx + 1] as f32 * sa + data[o + 1] as f32 * inv).round().clamp(0.0, 255.0) as u8;
                                data[o + 2] = (img.data[sidx + 2] as f32 * sa + data[o + 2] as f32 * inv).round().clamp(0.0, 255.0) as u8;
                                data[o + 3] = (255.0 * sa + data[o + 3] as f32 * inv).round().clamp(0.0, 255.0) as u8;
                            }
                        }
                    }
                    cosmic_text::SwashContent::SubpixelMask => {}
                }
            }
        }
    }
    /// What somebody has typed or copied: whole, with its own digits, aligned with `caret_at` and `pieces`.
    pub fn typed(&self, s: &str, a: Rect, size: f32, weight: u16, col: Color, rtl: bool) {
        if s.is_empty() || col.a <= 0.0 {
            return;
        }
        let w = self.shared.typed(s, size, weight, rtl).max(1.0);
        let at = rect(a.x, a.y, w + 4.0, a.h);
        self.verbatim(|| {
            let saved = self.mirrored;
            let draw_a = if saved { rect(self.size.0 - a.x - w, a.y, w + 4.0, a.h) } else { at };
            // Render without ellipsis or digit conversion, clipped only by current clip_mask.
            let k = self.scale;
            let px_size = (size * k).max(1.0);
            let line_h = (size * 1.32 * k).max(1.0);
            let mut fonts = self.shared.fonts.borrow_mut();
            let mut swash = self.shared.swash.borrow_mut();
            let fam = self.shared.family.borrow().clone();
            let attrs = Shared::make_attrs(&fam, weight);
            let mut buf = Buffer::new(&mut fonts, Metrics::new(px_size, line_h));
            buf.set_wrap(&mut fonts, Wrap::None);
            buf.set_size(&mut fonts, Some(1e5), Some(1e5));
            buf.set_text(&mut fonts, s, attrs, Shaping::Advanced);
            buf.shape_until_scroll(&mut fonts, false);
            let base_y = (draw_a.y + self.origin.1) * k + (draw_a.h * k - line_h) * 0.5;
            let base_x = (draw_a.x + self.origin.0) * k;
            let mut pm = self.pm.borrow_mut();
            let pw = pm.width() as i32;
            let ph = pm.height() as i32;
            let cr = (col.r.clamp(0.0, 1.0) * 255.0) as f32;
            let cg = (col.g.clamp(0.0, 1.0) * 255.0) as f32;
            let cb = (col.b.clamp(0.0, 1.0) * 255.0) as f32;
            let ca = col.a.clamp(0.0, 1.0);
            let mask_data = self.clip_mask.as_ref().map(|m| m.data());
            let data = pm.data_mut();
            for run in buf.layout_runs() {
                let line_top = base_y + run.line_top;
                for glyph in run.glyphs.iter() {
                    let phys = glyph.physical((base_x, line_top + run.line_y - run.line_top), 1.0);
                    let Some(img) = swash.get_image(&mut fonts, phys.cache_key) else { continue };
                    let gx = phys.x + img.placement.left;
                    let gy = phys.y - img.placement.top;
                    let iw = img.placement.width as i32;
                    let ih = img.placement.height as i32;
                    if matches!(img.content, cosmic_text::SwashContent::Mask) {
                        for iy in 0..ih {
                            let py = gy + iy;
                            if py < 0 || py >= ph { continue; }
                            for ix in 0..iw {
                                let px = gx + ix;
                                if px < 0 || px >= pw { continue; }
                                let idx = (py * pw + px) as usize;
                                let mut cov = img.data[(iy * iw + ix) as usize] as f32 / 255.0;
                                if let Some(md) = mask_data { cov *= md[idx] as f32 / 255.0; }
                                let sa = cov * ca;
                                if sa <= 0.001 { continue; }
                                let o = idx * 4;
                                let inv = 1.0 - sa;
                                data[o] = (cr * sa + data[o] as f32 * inv).round().clamp(0.0, 255.0) as u8;
                                data[o + 1] = (cg * sa + data[o + 1] as f32 * inv).round().clamp(0.0, 255.0) as u8;
                                data[o + 2] = (cb * sa + data[o + 2] as f32 * inv).round().clamp(0.0, 255.0) as u8;
                                data[o + 3] = (255.0 * sa + data[o + 3] as f32 * inv).round().clamp(0.0, 255.0) as u8;
                            }
                        }
                    }
                }
            }
        });
    }
    pub fn measure(&self, s: &str, size: f32, weight: u16) -> f32 {
        self.shared.measured(s, size, weight, None, self.zero()).0
    }
    pub fn height(&self, s: &str, size: f32, weight: u16, w: f32) -> f32 {
        self.shared.measured(s, size, weight, Some(w), self.zero()).1
    }
    pub fn icon(&self, glyph: char, a: Rect, size: f32, col: Color) {
        if col.a <= 0.0 || !self.sees(a) {
            return;
        }
        let glyph = if self.mirrored { turned(glyph) } else { glyph };
        let ma = self.at(a);
        let shifted = rect(ma.x + self.origin.0, ma.y + self.origin.1, ma.w, ma.h);
        if !icons::draw_glyph(*self.pm.borrow_mut(), glyph, shifted, size * 1.08, col, self.scale) {
            self.stroke(a.center(size * 0.65, size * 0.65), size * 0.325, 1.4, col.alpha(col.a * 0.6));
        }
    }
    pub fn image(&self, b: &Bitmap, a: Rect, radius: f32, opacity: f32) {
        if opacity <= 0.0 || a.w <= 0.0 || a.h <= 0.0 || b.w == 0 || b.h == 0 || !self.sees(a) {
            return;
        }
        let Some(src) = b.pixmap() else { return };
        let a = self.at(a);
        let sx = a.w / b.w as f32;
        let sy = a.h / b.h as f32;
        let cover = sx.max(sy);
        let draw_w = b.w as f32 * cover;
        let draw_h = b.h as f32 * cover;
        let ox = a.x + (a.w - draw_w) * 0.5;
        let oy = a.y + (a.h - draw_h) * 0.5;
        let tf = self.tf().pre_translate(ox, oy).pre_scale(cover, cover);
        let paint = PixmapPaint { opacity: opacity.clamp(0.0, 1.0), quality: FilterQuality::Bilinear, ..Default::default() };
        let mut pm = self.pm.borrow_mut();
        if radius > 0.1 {
            if let Some(mut mask) = Mask::new(pm.width(), pm.height()) {
                if let Some(path) = icons::rounded_rect(a.x, a.y, a.w, a.h, radius) {
                    mask.fill_path(&path, FillRule::Winding, true, self.tf());
                }
                if let Some(cm) = self.clip_mask.as_ref() {
                    for (m, c) in mask.data_mut().iter_mut().zip(cm.data().iter()) {
                        *m = ((*m as u16 * *c as u16) / 255) as u8;
                    }
                }
                pm.draw_pixmap(0, 0, src.as_ref().as_ref(), &paint, tf, Some(&mask));
                return;
            }
        }
        pm.draw_pixmap(0, 0, src.as_ref().as_ref(), &paint, tf, self.clip_mask.as_ref());
    }
    pub fn image_fit(&self, b: &Bitmap, a: Rect, opacity: f32) {
        if opacity <= 0.0 || a.w <= 0.0 || a.h <= 0.0 || b.w == 0 || b.h == 0 || !self.sees(a) {
            return;
        }
        let Some(src) = b.pixmap() else { return };
        let a = self.at(a);
        let k = (a.w / b.w as f32).min(a.h / b.h as f32);
        let dw = b.w as f32 * k;
        let dh = b.h as f32 * k;
        let ox = a.x + (a.w - dw) * 0.5;
        let oy = a.y + (a.h - dh) * 0.5;
        let tf = self.tf().pre_translate(ox, oy).pre_scale(k, k);
        let paint = PixmapPaint { opacity: opacity.clamp(0.0, 1.0), quality: FilterQuality::Bilinear, ..Default::default() };
        self.pm.borrow_mut().draw_pixmap(0, 0, src.as_ref().as_ref(), &paint, tf, self.clip_mask.as_ref());
    }
    pub fn inner(&mut self, r: Rect, draw: impl FnOnce(&mut Painter)) {
        let r = self.at(r);
        let old_origin = self.origin;
        let old_size = self.size;
        let old_seen = self.seen;
        self.origin = (old_origin.0 + r.x, old_origin.1 + r.y);
        self.size = (r.w, r.h);
        self.seen = rect(old_seen.x - r.x, old_seen.y - r.y, old_seen.w, old_seen.h);
        draw(self);
        self.origin = old_origin;
        self.size = old_size;
        self.seen = old_seen;
    }
    pub fn clip(&mut self, a: Rect) {
        let a = self.at(a);
        self.clips.push(a.offset(self.origin.0, self.origin.1));
        self.rebuild_mask();
    }
    pub fn unclip(&mut self) {
        self.clips.pop();
        self.rebuild_mask();
    }
}

fn ellipsize(fonts: &mut FontSystem, s: &str, attrs: Attrs, px_size: f32, line_h: f32, max_w: f32) -> String {
    let measure_w = |fonts: &mut FontSystem, text: &str| -> f32 {
        let mut buf = Buffer::new(fonts, Metrics::new(px_size, line_h));
        buf.set_wrap(fonts, Wrap::None);
        buf.set_size(fonts, Some(1e5), Some(1e5));
        buf.set_text(fonts, text, attrs, Shaping::Advanced);
        buf.shape_until_scroll(fonts, false);
        buf.layout_runs().next().map_or(0.0, |r| r.line_w)
    };
    if measure_w(fonts, s) <= max_w + 1.0 {
        return s.to_string();
    }
    let chars: Vec<char> = s.chars().collect();
    let mut lo = 0usize;
    let mut hi = chars.len();
    while lo < hi {
        let mid = (lo + hi + 1) / 2;
        let mut cand: String = chars[..mid].iter().collect();
        cand.push('…');
        if measure_w(fonts, &cand) <= max_w {
            lo = mid;
        } else {
            hi = mid - 1;
        }
    }
    let mut out: String = chars[..lo].iter().collect();
    out.push('…');
    out
}
