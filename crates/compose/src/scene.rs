//! Pure-Rust retained scene graph with exact analytical spring animation and software compositing.
//!
//! Every visual is an `Rc<RefCell<Node>>`. The shell declares target states using `smooth-motion`
//! springs or timed keyframe curves; `composite_into` evaluates all active animations at `now`
//! and rasterises the tree into a `tiny_skia::Pixmap`. When no animations are active,
//! `next_frame(now)` returns `None`, so the shell sleeps at 0% CPU.
use crate::effect;
use crate::icons;
use crate::painter::Bitmap;
use smooth_motion::{Animated, Spring};
use smooth_shapes::color::Color;
use smooth_shapes::Rect;
use std::cell::RefCell;
use std::rc::Rc;
use std::time::{Duration, Instant};
use tiny_skia::{
    FillRule, FilterQuality, GradientStop, Paint, PathBuilder, Pixmap, PixmapMut, PixmapPaint, Point,
    RadialGradient, SpreadMode, Stroke, Transform,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Prop {
    OffsetX,
    OffsetY,
    ScaleX,
    ScaleY,
    Opacity,
    Rotation,
    Width,
    Height,
    Radius,
    RimWidth,
}

#[derive(Clone)]
pub struct KeyframeAnim {
    pub prop: Prop,
    pub start: Instant,
    pub delay: Duration,
    pub duration: Duration,
    /// `(t in 0..=1, value)`
    pub keys: Vec<(f32, f32)>,
    pub ease_out: bool,
    pub repeat: bool,
    pub auto_reverse: bool,
}

impl KeyframeAnim {
    pub fn sample(&self, now: Instant) -> (f32, bool) {
        let begin = self.start + self.delay;
        if now < begin {
            return (self.keys.first().map_or(0.0, |k| k.1), false);
        }
        let dur = self.duration.as_secs_f32().max(1e-4);
        let elapsed = (now - begin).as_secs_f32();
        let (t, done) = if self.repeat {
            let cycle = elapsed / dur;
            let f = cycle.fract();
            if self.auto_reverse && (cycle.floor() as u64) % 2 == 1 {
                (1.0 - f, false)
            } else {
                (f, false)
            }
        } else {
            let f = (elapsed / dur).clamp(0.0, 1.0);
            (f, elapsed >= dur)
        };
        if self.keys.is_empty() {
            return (0.0, done);
        }
        if t <= self.keys[0].0 {
            return (self.keys[0].1, done);
        }
        for w in self.keys.windows(2) {
            let (t0, v0) = w[0];
            let (t1, v1) = w[1];
            if t <= t1 {
                let u = ((t - t0) / (t1 - t0).max(1e-5)).clamp(0.0, 1.0);
                let e = if self.ease_out { 1.0 - (1.0 - u).powi(3) } else { u };
                return (v0 + (v1 - v0) * e, done);
            }
        }
        (self.keys.last().unwrap().1, done)
    }
}

pub enum NodeContent {
    Empty,
    Solid(Color),
    Radial(Color),
    Rounded { fill: Color, stroke: Color, stroke_w: f32, radius: f32 },
    Layer(Rc<RefCell<Option<Pixmap>>>),
    Bitmap(Rc<Bitmap>),
    Glass {
        shadow_alpha: f32,
        shadow_reach: f32,
        tint_top: Color,
        tint_bot: Color,
        rim: (Color, Color),
        rim_width: f32,
        over_blur: bool,
        blur_sigma: f32,
        solid: bool,
        radius: f32,
    },
    Wave {
        color: Color,
        levels: [Animated; 5],
        anims: [Option<KeyframeAnim>; 5],
    },
}

#[derive(Clone, Copy, Debug)]
pub enum ClipMode {
    None,
    Inset,
    Rounded(f32),
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct GlassCacheKey {
    w: u32,
    h: u32,
    rad_10: u32,
    screen_x: i32,
    screen_y: i32,
    solid: bool,
    wall_id: u64,
    tint_top: [u8; 4],
    tint_bot: [u8; 4],
    rim_top: [u8; 4],
    rim_bot: [u8; 4],
    rim_w10: u8,
    shadow_a: u8,
    shadow_r: u16,
}

impl GlassCacheKey {
    /// Same geometry, material, tint, rim, shadow, and backdrop texture (ignoring screen offset).
    fn same_surface(&self, other: &Self) -> bool {
        self.w == other.w
            && self.h == other.h
            && self.rad_10 == other.rad_10
            && self.solid == other.solid
            && self.wall_id == other.wall_id
            && self.tint_top == other.tint_top
            && self.tint_bot == other.tint_bot
            && self.rim_top == other.rim_top
            && self.rim_bot == other.rim_bot
            && self.rim_w10 == other.rim_w10
            && self.shadow_a == other.shadow_a
            && self.shadow_r == other.shadow_r
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct ShadowCacheKey {
    w: u32,
    h: u32,
    rad_10: u32,
    shadow_a: u8,
    shadow_r: u16,
}

struct ShadowCache {
    key: ShadowCacheKey,
    pad: i32,
    pm: Pixmap,
}

struct GlassCache {
    key: GlassCacheKey,
    pad: i32,
    pm: Pixmap,
}

fn q_col(c: Color) -> [u8; 4] {
    [
        (c.r.clamp(0.0, 1.0) * 255.0).round() as u8,
        (c.g.clamp(0.0, 1.0) * 255.0).round() as u8,
        (c.b.clamp(0.0, 1.0) * 255.0).round() as u8,
        (c.a.clamp(0.0, 1.0) * 255.0).round() as u8,
    ]
}

#[derive(Clone, Copy)]
pub struct DelayedSpring {
    pub prop: Prop,
    pub to: f32,
    pub spring: Spring,
    pub speed: Option<f32>,
    pub start_at: Instant,
}

pub struct Node {
    pub x: Animated,
    pub y: Animated,
    pub w: Animated,
    pub h: Animated,
    pub scale_x: Animated,
    pub scale_y: Animated,
    pub opacity: Animated,
    pub rotation: Animated,
    pub radius: Animated,
    pub anchor: (f32, f32),
    pub(crate) pinned: bool,
    pub center: Option<(f32, f32)>,
    pub visible: bool,
    pub clip: ClipMode,
    pub content: NodeContent,
    pub children: Vec<Visual>,
    pub kf: Vec<KeyframeAnim>,
    pub delayed: Vec<DelayedSpring>,
    pub fade_top: f32,
    pub fade_bottom: f32,
    /// Monotonic version bumped whenever a backing `Layer` pixmap is repainted (used by the GPU texture cache).
    pub(crate) layer_ver: std::cell::Cell<u64>,
    /// Optional lens magnification binding: `(lens_state, reach, max_scale, vertical)`.
    pub lens: Option<(Rc<RefCell<LensState>>, f32, f32, bool)>,
    shadow_cache: RefCell<Option<ShadowCache>>,
    glass_cache: RefCell<Option<GlassCache>>,
}

pub struct LensState {
    pub x: Animated,
    pub strength: Animated,
}

impl Default for LensState {
    fn default() -> Self {
        Self { x: Animated::new(0.0), strength: Animated::new(0.0) }
    }
}

#[derive(Clone)]
pub struct Visual(pub Rc<RefCell<Node>>);

impl Visual {
    pub fn new() -> Self {
        Visual(Rc::new(RefCell::new(Node {
            x: Animated::new(0.0),
            y: Animated::new(0.0),
            w: Animated::new(0.0),
            h: Animated::new(0.0),
            scale_x: Animated::new(1.0),
            scale_y: Animated::new(1.0),
            opacity: Animated::new(1.0),
            rotation: Animated::new(0.0),
            radius: Animated::new(0.0),
            anchor: (0.0, 0.0),
            pinned: false,
            center: None,
            visible: true,
            clip: ClipMode::None,
            content: NodeContent::Empty,
            children: vec![],
            kf: vec![],
            delayed: vec![],
            fade_top: 0.0,
            fade_bottom: 0.0,
            layer_ver: std::cell::Cell::new(0),
            lens: None,
            shadow_cache: RefCell::new(None),
            glass_cache: RefCell::new(None),
        })))
    }
    pub fn set_offset(&self, x: f32, y: f32) {
        let mut n = self.0.borrow_mut();
        n.kf.retain(|k| k.prop != Prop::OffsetX && k.prop != Prop::OffsetY);
        n.delayed.retain(|d| d.prop != Prop::OffsetX && d.prop != Prop::OffsetY);
        n.x.set(x);
        n.y.set(y);
    }
    pub fn set_size(&self, w: f32, h: f32) {
        let mut n = self.0.borrow_mut();
        n.delayed.retain(|d| d.prop != Prop::Width && d.prop != Prop::Height);
        n.w.set(w);
        n.h.set(h);
    }
    pub fn set_scale(&self, sx: f32, sy: f32) {
        let mut n = self.0.borrow_mut();
        n.kf.retain(|k| k.prop != Prop::ScaleX && k.prop != Prop::ScaleY);
        n.delayed.retain(|d| d.prop != Prop::ScaleX && d.prop != Prop::ScaleY);
        n.scale_x.set(sx);
        n.scale_y.set(sy);
    }
    pub fn set_opacity(&self, op: f32) {
        let mut n = self.0.borrow_mut();
        n.kf.retain(|k| k.prop != Prop::Opacity);
        n.delayed.retain(|d| d.prop != Prop::Opacity);
        n.opacity.set(op.clamp(0.0, 1.0));
    }
    pub fn set_center(&self, cx: f32, cy: f32) {
        self.0.borrow_mut().center = Some((cx, cy));
    }
    pub fn set_anchor(&self, ax: f32, ay: f32) {
        self.0.borrow_mut().anchor = (ax, ay);
    }
    pub fn set_visible(&self, v: bool) {
        self.0.borrow_mut().visible = v;
    }
    pub fn set_rotation(&self, deg: f32) {
        let mut n = self.0.borrow_mut();
        n.kf.retain(|k| k.prop != Prop::Rotation);
        n.delayed.retain(|d| d.prop != Prop::Rotation);
        n.rotation.set(deg);
    }
    pub fn set_clip(&self, mode: ClipMode) {
        self.0.borrow_mut().clip = mode;
    }
    pub fn set_fade(&self, top: f32, bottom: f32) {
        let mut n = self.0.borrow_mut();
        n.fade_top = top.max(0.0);
        n.fade_bottom = bottom.max(0.0);
    }
    pub(crate) fn bump_layer_version(&self) {
        let n = self.0.borrow();
        n.layer_ver.set(n.layer_ver.get().wrapping_add(1));
    }
    pub fn clear_children(&self) {
        self.0.borrow_mut().children.clear();
    }
    pub fn add_top(&self, child: &Visual) {
        let mut n = self.0.borrow_mut();
        n.children.retain(|c| !Rc::ptr_eq(&c.0, &child.0));
        n.children.push(child.clone());
    }
    pub fn add_bottom(&self, child: &Visual) {
        let mut n = self.0.borrow_mut();
        n.children.retain(|c| !Rc::ptr_eq(&c.0, &child.0));
        n.children.insert(0, child.clone());
    }
    pub fn add_above(&self, child: &Visual, sibling: &Visual) {
        let mut n = self.0.borrow_mut();
        n.children.retain(|c| !Rc::ptr_eq(&c.0, &child.0));
        if let Some(pos) = n.children.iter().position(|c| Rc::ptr_eq(&c.0, &sibling.0)) {
            n.children.insert(pos + 1, child.clone());
        } else {
            n.children.push(child.clone());
        }
    }
    pub fn remove(&self, child: &Visual) {
        self.0.borrow_mut().children.retain(|c| !Rc::ptr_eq(&c.0, &child.0));
    }
    pub fn spring_to(&self, prop: Prop, target: f32, spring: Option<Spring>, now: Instant) {
        self.spring_after(prop, None, target, spring, Duration::ZERO, now);
    }
    pub fn spring_after(&self, prop: Prop, from: Option<f32>, target: f32, spring: Option<Spring>, delay: Duration, now: Instant) {
        self.spring_after_at(prop, from, target, spring, delay, None, now);
    }
    pub fn spring_after_at(&self, prop: Prop, from: Option<f32>, target: f32, spring: Option<Spring>, delay: Duration, speed: Option<f32>, now: Instant) {
        let mut n = self.0.borrow_mut();
        let current = n.kf.iter().position(|k| k.prop == prop).map(|i| n.kf.swap_remove(i).sample(now).0);
        n.delayed.retain(|d| d.prop != prop);
        if let Some(f) = from.or(current) {
            prop_mut(&mut n, prop).set(f);
        }
        match (spring, delay.is_zero()) {
            (Some(sp), false) => {
                n.delayed.push(DelayedSpring { prop, to: target, spring: sp, speed, start_at: now + delay });
            }
            (sp, _) => match speed {
                Some(v) => prop_mut(&mut n, prop).go_with_velocity(now, target, v, sp),
                None => {
                    prop_mut(&mut n, prop).go(now, target, sp);
                }
            },
        }
    }
    pub fn animate_kf(&self, anim: KeyframeAnim) {
        let mut n = self.0.borrow_mut();
        let prop = anim.prop;
        let repeat = anim.repeat;
        n.kf.retain(|k| k.prop != prop);
        n.delayed.retain(|d| d.prop != prop);
        if !repeat && anim.duration.is_zero() && anim.delay.is_zero() {
            if let Some(&(_, end_val)) = anim.keys.last() {
                prop_mut(&mut n, prop).set(end_val);
            }
            return;
        }
        n.kf.push(anim);
    }
    pub fn put_val(&self, prop: Prop, v: f32, _now: Instant) {
        let mut n = self.0.borrow_mut();
        n.kf.retain(|k| k.prop != prop);
        n.delayed.retain(|d| d.prop != prop);
        prop_mut(&mut n, prop).set(v);
    }
    pub fn get_val(&self, prop: Prop, now: Instant) -> f32 {
        let n = self.0.borrow();
        if let Some(kf) = n.kf.iter().find(|k| k.prop == prop) {
            return kf.sample(now).0;
        }
        match prop {
            Prop::OffsetX => n.x.value(now),
            Prop::OffsetY => n.y.value(now),
            Prop::Width => n.w.value(now),
            Prop::Height => n.h.value(now),
            Prop::ScaleX => n.scale_x.value(now),
            Prop::ScaleY => n.scale_y.value(now),
            Prop::Opacity => n.opacity.value(now),
            Prop::Rotation => n.rotation.value(now),
            Prop::Radius => n.radius.value(now),
            Prop::RimWidth => 1.0,
        }
    }
}

impl Default for Visual {
    fn default() -> Self {
        Self::new()
    }
}

fn prop_mut(n: &mut Node, prop: Prop) -> &mut Animated {
    match prop {
        Prop::OffsetX => &mut n.x,
        Prop::OffsetY => &mut n.y,
        Prop::Width => &mut n.w,
        Prop::Height => &mut n.h,
        Prop::ScaleX => &mut n.scale_x,
        Prop::ScaleY => &mut n.scale_y,
        Prop::Opacity => &mut n.opacity,
        Prop::Rotation => &mut n.rotation,
        Prop::Radius => &mut n.radius,
        Prop::RimWidth => &mut n.radius,
    }
}

/// Returns `true` if `root` or any descendant still has an active spring or keyframe animation.
pub fn has_active(root: &Visual, now: Instant) -> bool {
    let n = root.0.borrow();
    if !n.visible {
        return false;
    }
    let any_spring = !n.x.settled(now)
        || !n.y.settled(now)
        || !n.w.settled(now)
        || !n.h.settled(now)
        || !n.scale_x.settled(now)
        || !n.scale_y.settled(now)
        || !n.opacity.settled(now)
        || !n.rotation.settled(now)
        || !n.radius.settled(now);
    if any_spring || !n.kf.is_empty() || !n.delayed.is_empty() {
        return true;
    }
    if n.opacity.target() <= 0.0 {
        return false;
    }
    if let NodeContent::Wave { levels, .. } = &n.content {
        if levels.iter().any(|l| !l.settled(now)) {
            return true;
        }
    }
    if let Some((ls, _, _, _)) = &n.lens {
        let s = ls.borrow();
        if !s.x.settled(now) || !s.strength.settled(now) {
            return true;
        }
    }
    n.children.iter().any(|c| has_active(c, now))
}

/// Settle finished keyframe animations and trigger due delayed springs inside the tree.
pub fn tick_tree(root: &Visual, now: Instant) {
    let mut n = root.0.borrow_mut();
    if !n.delayed.is_empty() {
        let mut due = vec![];
        n.delayed.retain(|d| {
            if now >= d.start_at {
                due.push(*d);
                false
            } else {
                true
            }
        });
        for d in due {
            match d.speed {
                Some(v) => prop_mut(&mut n, d.prop).go_with_velocity(d.start_at, d.to, v, Some(d.spring)),
                None => {
                    prop_mut(&mut n, d.prop).go(d.start_at, d.to, Some(d.spring));
                }
            }
        }
    }
    let finished: Vec<(Prop, f32)> = n
        .kf
        .iter()
        .filter_map(|k| {
            let (v, done) = k.sample(now);
            done.then_some((k.prop, v))
        })
        .collect();
    if !finished.is_empty() {
        n.kf.retain(|k| !k.sample(now).1);
        for (p, v) in finished {
            prop_mut(&mut n, p).set(v);
        }
    }
    for c in &n.children {
        tick_tree(c, now);
    }
}

#[derive(Clone, Copy)]
struct RenderCtx {
    parent_size: (f32, f32),
    screen_w: f32,
    screen_h: f32,
    ox: f32,
    oy: f32,
    wall_id: u64,
}

/// Multiply premultiplied RGBA pixels of `pm` in place by `mask` alpha (same dimensions).
fn apply_mask_inplace(pm: &mut PixmapMut<'_>, mask: &tiny_skia::Mask) {
    debug_assert_eq!(pm.width(), mask.width());
    debug_assert_eq!(pm.height(), mask.height());
    let data = pm.data_mut();
    for (px, &m) in data.chunks_exact_mut(4).zip(mask.data().iter()) {
        if m == 255 {
            continue;
        }
        if m == 0 {
            px[0] = 0;
            px[1] = 0;
            px[2] = 0;
            px[3] = 0;
            continue;
        }
        let mu = m as u16;
        px[0] = ((px[0] as u16 * mu + 127) / 255) as u8;
        px[1] = ((px[1] as u16 * mu + 127) / 255) as u8;
        px[2] = ((px[2] as u16 * mu + 127) / 255) as u8;
        px[3] = ((px[3] as u16 * mu + 127) / 255) as u8;
    }
}

#[inline]
fn mul_premul_px(px: &mut [u8], cov: f32) {
    if cov <= 0.0 {
        px[0] = 0;
        px[1] = 0;
        px[2] = 0;
        px[3] = 0;
    } else if cov < 1.0 && px[3] != 0 {
        let k = (cov * 255.0).round() as u16;
        px[0] = ((px[0] as u16 * k + 127) / 255) as u8;
        px[1] = ((px[1] as u16 * k + 127) / 255) as u8;
        px[2] = ((px[2] as u16 * k + 127) / 255) as u8;
        px[3] = ((px[3] as u16 * k + 127) / 255) as u8;
    }
}

/// Zero-allocation analytical anti-aliased clip to an axis-aligned rounded rectangle
/// `[rx, rx + rw] × [ry, ry + rh]` with corner radius `rad`.
///
/// Only touches pixels outside the bounding box, fractional 1px border strips, and the 4 small
/// `rad × rad` corner regions — skipping >98% of interior pixels with zero heap allocations.
fn clip_rounded_rect_inplace(pm: &mut PixmapMut<'_>, rx: f32, ry: f32, rw: f32, rh: f32, rad: f32) {
    let w = pm.width() as usize;
    let h = pm.height() as usize;
    if w == 0 || h == 0 {
        return;
    }
    let data = pm.data_mut();
    if rw <= 0.0 || rh <= 0.0 {
        data.fill(0);
        return;
    }
    let x_min = rx;
    let y_min = ry;
    let x_max = rx + rw;
    let y_max = ry + rh;
    let stride = w * 4;

    let iy_start = (y_min.floor() as isize).clamp(0, h as isize) as usize;
    let iy_end = (y_max.ceil() as isize).clamp(0, h as isize) as usize;
    let ix_start = (x_min.floor() as isize).clamp(0, w as isize) as usize;
    let ix_end = (x_max.ceil() as isize).clamp(0, w as isize) as usize;

    if iy_start >= iy_end || ix_start >= ix_end {
        data.fill(0);
        return;
    }

    // 1) Zero rows and columns strictly outside the rounded rect's bounding box.
    if iy_start > 0 {
        data[..iy_start * stride].fill(0);
    }
    if iy_end < h {
        data[iy_end * stride..].fill(0);
    }
    if ix_start > 0 || ix_end < w {
        for y in iy_start..iy_end {
            let row = y * stride;
            if ix_start > 0 {
                data[row..row + ix_start * 4].fill(0);
            }
            if ix_end < w {
                data[row + ix_end * 4..row + stride].fill(0);
            }
        }
    }

    let r = rad.clamp(0.0, rw.min(rh) * 0.5);

    // 2) Sharp axis-aligned rectangle (only anti-alias fractional 1px border strips).
    if r <= 0.5 {
        let top_cov = ((iy_start as f32 + 1.0).min(y_max) - (iy_start as f32).max(y_min)).clamp(0.0, 1.0);
        if top_cov < 0.999 {
            let row = iy_start * stride;
            for x in ix_start..ix_end {
                mul_premul_px(&mut data[row + x * 4..row + x * 4 + 4], top_cov);
            }
        }
        if iy_end - 1 > iy_start {
            let y = iy_end - 1;
            let bot_cov = ((y as f32 + 1.0).min(y_max) - (y as f32).max(y_min)).clamp(0.0, 1.0);
            if bot_cov < 0.999 {
                let row = y * stride;
                for x in ix_start..ix_end {
                    mul_premul_px(&mut data[row + x * 4..row + x * 4 + 4], bot_cov);
                }
            }
        }
        let left_cov = ((ix_start as f32 + 1.0).min(x_max) - (ix_start as f32).max(x_min)).clamp(0.0, 1.0);
        if left_cov < 0.999 {
            for y in iy_start..iy_end {
                let off = y * stride + ix_start * 4;
                mul_premul_px(&mut data[off..off + 4], left_cov);
            }
        }
        if ix_end - 1 > ix_start {
            let x = ix_end - 1;
            let right_cov = ((x as f32 + 1.0).min(x_max) - (x as f32).max(x_min)).clamp(0.0, 1.0);
            if right_cov < 0.999 {
                for y in iy_start..iy_end {
                    let off = y * stride + x * 4;
                    mul_premul_px(&mut data[off..off + 4], right_cov);
                }
            }
        }
        return;
    }

    // 3) Rounded rectangle: partition into 4 disjoint corner boxes + fractional straight edges.
    let cx = x_min + rw * 0.5;
    let cy = y_min + rh * 0.5;
    let inner_hx = (rw * 0.5 - r).max(0.0);
    let inner_hy = (rh * 0.5 - r).max(0.0);
    let r_in = (r - 0.5).max(0.0);
    let r_out = r + 0.5;
    let r_in2 = r_in * r_in;
    let r_out2 = r_out * r_out;

    let top_end = ((y_min + r + 1.0).ceil() as isize).clamp(iy_start as isize, iy_end as isize) as usize;
    let bot_start = (((y_max - r - 1.0).floor() as isize).clamp(iy_start as isize, iy_end as isize) as usize).max(top_end);
    let left_end = ((x_min + r + 1.0).ceil() as isize).clamp(ix_start as isize, ix_end as isize) as usize;
    let right_start = (((x_max - r - 1.0).floor() as isize).clamp(ix_start as isize, ix_end as isize) as usize).max(left_end);

    let clip_corner_box = |data: &mut [u8], x0: usize, x1: usize, y0: usize, y1: usize| {
        for y in y0..y1 {
            let py = y as f32 + 0.5;
            let qy = (py - cy).abs() - inner_hy;
            let row = y * stride;
            for x in x0..x1 {
                let px = x as f32 + 0.5;
                let qx = (px - cx).abs() - inner_hx;
                if qx > 0.0 && qy > 0.0 {
                    let d2 = qx * qx + qy * qy;
                    if d2 <= r_in2 {
                        continue;
                    }
                    let off = row + x * 4;
                    if d2 >= r_out2 {
                        data[off] = 0;
                        data[off + 1] = 0;
                        data[off + 2] = 0;
                        data[off + 3] = 0;
                    } else {
                        let cov = (0.5 - (d2.sqrt() - r)).clamp(0.0, 1.0);
                        mul_premul_px(&mut data[off..off + 4], cov);
                    }
                } else {
                    let sdf = qx.max(qy) - r;
                    if sdf > -0.5 {
                        let off = row + x * 4;
                        mul_premul_px(&mut data[off..off + 4], (0.5 - sdf).clamp(0.0, 1.0));
                    }
                }
            }
        }
    };

    // 4 disjoint corner quadrants
    clip_corner_box(data, ix_start, left_end, iy_start, top_end);
    clip_corner_box(data, right_start, ix_end, iy_start, top_end);
    clip_corner_box(data, ix_start, left_end, bot_start, iy_end);
    clip_corner_box(data, right_start, ix_end, bot_start, iy_end);

    // Fractional straight edges between the corner boxes (only 1px strips when sub-pixel positioned).
    if left_end < right_start {
        let top_cov = ((iy_start as f32 + 1.0).min(y_max) - (iy_start as f32).max(y_min)).clamp(0.0, 1.0);
        if top_cov < 0.999 {
            let row = iy_start * stride;
            for x in left_end..right_start {
                mul_premul_px(&mut data[row + x * 4..row + x * 4 + 4], top_cov);
            }
        }
        if iy_end - 1 > iy_start {
            let y = iy_end - 1;
            let bot_cov = ((y as f32 + 1.0).min(y_max) - (y as f32).max(y_min)).clamp(0.0, 1.0);
            if bot_cov < 0.999 {
                let row = y * stride;
                for x in left_end..right_start {
                    mul_premul_px(&mut data[row + x * 4..row + x * 4 + 4], bot_cov);
                }
            }
        }
    }
    if top_end < bot_start {
        let left_cov = ((ix_start as f32 + 1.0).min(x_max) - (ix_start as f32).max(x_min)).clamp(0.0, 1.0);
        if left_cov < 0.999 {
            for y in top_end..bot_start {
                let off = y * stride + ix_start * 4;
                mul_premul_px(&mut data[off..off + 4], left_cov);
            }
        }
        if ix_end - 1 > ix_start {
            let x = ix_end - 1;
            let right_cov = ((x as f32 + 1.0).min(x_max) - (x as f32).max(x_min)).clamp(0.0, 1.0);
            if right_cov < 0.999 {
                for y in top_end..bot_start {
                    let off = y * stride + x * 4;
                    mul_premul_px(&mut data[off..off + 4], right_cov);
                }
            }
        }
    }
}

/// Compute the tight screen-space bounding box `(x, y, w, h)` of all visible non-empty nodes
/// in `root` (including glass drop-shadow reach), clamped to `[0, screen_w] × [0, screen_h]`.
pub fn visible_bounds(root: &Visual, screen_w: u32, screen_h: u32, now: Instant) -> Option<(i32, i32, u32, u32)> {
    let mut acc: Option<(f32, f32, f32, f32)> = None;
    walk_bounds(root, now, Transform::identity(), (0.0, 0.0), 1.0, &mut acc);
    let (mut min_x, mut min_y, mut max_x, mut max_y) = acc?;
    min_x = (min_x - 4.0).floor().max(0.0);
    min_y = (min_y - 4.0).floor().max(0.0);
    max_x = (max_x + 4.0).ceil().min(screen_w as f32);
    max_y = (max_y + 4.0).ceil().min(screen_h as f32);
    if max_x <= min_x || max_y <= min_y {
        return None;
    }
    Some((min_x as i32, min_y as i32, (max_x - min_x) as u32, (max_y - min_y) as u32))
}

fn expand_bounds(acc: &mut Option<(f32, f32, f32, f32)>, tf: Transform, x0: f32, y0: f32, x1: f32, y1: f32) {
    let corners = [
        (x0, y0),
        (x1, y0),
        (x0, y1),
        (x1, y1),
    ];
    for (cx, cy) in corners {
        let tx = tf.sx * cx + tf.kx * cy + tf.tx;
        let ty = tf.ky * cx + tf.sy * cy + tf.ty;
        match acc {
            Some((mnx, mny, mxx, mxy)) => {
                *mnx = mnx.min(tx);
                *mny = mny.min(ty);
                *mxx = mxx.max(tx);
                *mxy = mxy.max(ty);
            }
            None => *acc = Some((tx, ty, tx, ty)),
        }
    }
}

pub(crate) fn node_transform(n: &Node, now: Instant, parent_tf: Transform, parent_size: (f32, f32)) -> (Transform, f32, f32, f32) {
    let mut x = node_val(n, Prop::OffsetX, n.x.value(now), now);
    let mut y = node_val(n, Prop::OffsetY, n.y.value(now), now);
    let w = node_val(n, Prop::Width, n.w.value(now), now);
    let h = node_val(n, Prop::Height, n.h.value(now), now);
    let mut sx = node_val(n, Prop::ScaleX, n.scale_x.value(now), now);
    let mut sy = node_val(n, Prop::ScaleY, n.scale_y.value(now), now);
    let rot = node_val(n, Prop::Rotation, n.rotation.value(now), now);
    let radius = node_val(n, Prop::Radius, n.radius.value(now), now);

    // Each page keeps its own raster size while the glass reveals it from the shared anchor.
    if n.pinned {
        x += (parent_size.0 - w) * n.anchor.0;
        y += (parent_size.1 - h) * n.anchor.1;
    }

    let (cx, cy) = n.center.unwrap_or((n.anchor.0 * w, n.anchor.1 * h));
    // Make room on either side of the pointer and lift each icon away from its resting edge.
    if let Some((ls, reach, max_k, down)) = &n.lens {
        let s = ls.borrow();
        let strength = s.strength.value(now);
        if strength > 0.005 {
            let delta = if *down { y + h * 0.5 - s.x.value(now) } else { x + w * 0.5 - s.x.value(now) };
            if delta.abs() < *reach {
                let u = 1.0 - delta.abs() / *reach;
                let curve = u * u * (3.0 - 2.0 * u);
                let growth = (*max_k - 1.0) * curve * strength;
                if *down {
                    y += delta * growth * 0.5;
                    x += (w * 0.5 - cx) * growth * 0.5;
                } else {
                    x += delta * growth * 0.5;
                    y += (h * 0.5 - cy) * growth * 0.5;
                }
                sx *= 1.0 + growth;
                sy *= 1.0 + growth;
            }
        }
    }

    let mut tf = parent_tf.pre_translate(x, y);
    if (sx - 1.0).abs() > 1e-4 || (sy - 1.0).abs() > 1e-4 || rot.abs() > 1e-4 {
        tf = tf.pre_translate(cx, cy);
        if rot.abs() > 1e-4 {
            tf = tf.pre_rotate(rot.to_degrees());
        }
        tf = tf.pre_scale(sx, sy).pre_translate(-cx, -cy);
    }
    (tf, w, h, radius)
}

fn walk_bounds(v: &Visual, now: Instant, parent_tf: Transform, parent_size: (f32, f32), parent_op: f32, acc: &mut Option<(f32, f32, f32, f32)>) {
    let n = v.0.borrow();
    if !n.visible {
        return;
    }
    let op = (node_val(&n, Prop::Opacity, n.opacity.value(now), now) * parent_op).clamp(0.0, 1.0);
    if op <= 0.002 {
        return;
    }
    let (tf, w, h, _) = node_transform(&n, now, parent_tf, parent_size);
    if w > 0.0 && h > 0.0 {
        match &n.content {
            NodeContent::Empty => {}
            NodeContent::Glass { shadow_alpha, shadow_reach, .. } => {
                let pad = if *shadow_alpha > 0.01 && *shadow_reach > 1.0 { *shadow_reach + 4.0 } else { 2.0 };
                expand_bounds(acc, tf, -pad, -pad, w + pad, h + pad);
            }
            _ => {
                expand_bounds(acc, tf, 0.0, 0.0, w, h);
            }
        }
    }
    if n.children.is_empty() {
        return;
    }
    if !matches!(n.clip, ClipMode::None) {
        expand_bounds(acc, tf, 0.0, 0.0, w, h);
        return;
    }
    for c in &n.children {
        walk_bounds(c, now, tf, (w, h), op, acc);
    }
}

thread_local! {
    static COMPOSITE_BUF: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
    static SCRATCH_POOL: RefCell<Vec<Vec<u8>>> = const { RefCell::new(Vec::new()) };
    static BLIT_XLUT: RefCell<Vec<(usize, usize, u32)>> = const { RefCell::new(Vec::new()) };
}

/// Fast 1:1 premultiplied `SrcOver` blit at integer `(dst_x, dst_y)` with opacity `op_255` (`0..=255`).
/// Uses 32-bit pixel loads and SWAR arithmetic, skipping transparent source pixels and empty destinations.
fn blit_premul_1to1(dst: &mut PixmapMut<'_>, src: tiny_skia::PixmapRef<'_>, dst_x: i32, dst_y: i32, op_255: u32) {
    if op_255 == 0 {
        return;
    }
    let dw = dst.width() as i32;
    let dh = dst.height() as i32;
    let sw = src.width() as i32;
    let sh = src.height() as i32;
    let x0 = dst_x.max(0);
    let y0 = dst_y.max(0);
    let x1 = (dst_x + sw).min(dw);
    let y1 = (dst_y + sh).min(dh);
    if x1 <= x0 || y1 <= y0 {
        return;
    }
    let copy_w = (x1 - x0) as usize;
    let sx0 = (x0 - dst_x) as usize;
    let sy0 = (y0 - dst_y) as usize;
    let dx0 = x0 as usize;
    let dy0 = y0 as usize;
    let rows = (y1 - y0) as usize;
    let sw_u = sw as usize;
    let dw_u = dw as usize;
    let (s_px, _) = src.data().as_chunks::<4>();
    let (d_px, _) = dst.data_mut().as_chunks_mut::<4>();

    if op_255 == 255 {
        for r in 0..rows {
            let s_row = &s_px[(sy0 + r) * sw_u + sx0..(sy0 + r) * sw_u + sx0 + copy_w];
            let d_row = &mut d_px[(dy0 + r) * dw_u + dx0..(dy0 + r) * dw_u + dx0 + copy_w];
            for (&sp, dp) in s_row.iter().zip(d_row.iter_mut()) {
                let spx = u32::from_le_bytes(sp);
                let sa = spx >> 24;
                if sa == 0 {
                    continue;
                }
                let dpx = u32::from_le_bytes(*dp);
                if sa == 255 || dpx == 0 {
                    *dp = sp;
                    continue;
                }
                let inv = 255 - sa;
                let drb = dpx & 0x00FF_00FF;
                let dga = (dpx >> 8) & 0x00FF_00FF;
                let trb = drb * inv + 0x0080_0080;
                let tga = dga * inv + 0x0080_0080;
                let drb_s = ((trb + ((trb >> 8) & 0x00FF_00FF)) >> 8) & 0x00FF_00FF;
                let dga_s = ((tga + ((tga >> 8) & 0x00FF_00FF)) >> 8) & 0x00FF_00FF;
                let srb = spx & 0x00FF_00FF;
                let sga = (spx >> 8) & 0x00FF_00FF;
                let rb = (srb + drb_s).min(0x00FF_00FF);
                let r_c = (srb & 0xFF) + (drb_s & 0xFF);
                let b_c = (srb >> 16) + (drb_s >> 16);
                let g_c = (sga & 0xFF) + (dga_s & 0xFF);
                let a_c = sa + (dga_s >> 16);
                let _ = rb;
                *dp = [r_c.min(255) as u8, g_c.min(255) as u8, b_c.min(255) as u8, a_c.min(255) as u8];
            }
        }
    } else {
        for r in 0..rows {
            let s_row = &s_px[(sy0 + r) * sw_u + sx0..(sy0 + r) * sw_u + sx0 + copy_w];
            let d_row = &mut d_px[(dy0 + r) * dw_u + dx0..(dy0 + r) * dw_u + dx0 + copy_w];
            for (&sp, dp) in s_row.iter().zip(d_row.iter_mut()) {
                let spx = u32::from_le_bytes(sp);
                if (spx >> 24) == 0 {
                    continue;
                }
                let srb = spx & 0x00FF_00FF;
                let sga = (spx >> 8) & 0x00FF_00FF;
                let trb_o = srb * op_255 + 0x0080_0080;
                let tga_o = sga * op_255 + 0x0080_0080;
                let srb_o = ((trb_o + ((trb_o >> 8) & 0x00FF_00FF)) >> 8) & 0x00FF_00FF;
                let sga_o = ((tga_o + ((tga_o >> 8) & 0x00FF_00FF)) >> 8) & 0x00FF_00FF;
                let sa = sga_o >> 16;
                if sa == 0 {
                    continue;
                }
                let dpx = u32::from_le_bytes(*dp);
                if dpx == 0 {
                    *dp = (srb_o | (sga_o << 8)).to_le_bytes();
                    continue;
                }
                let inv = 255 - sa;
                let drb = dpx & 0x00FF_00FF;
                let dga = (dpx >> 8) & 0x00FF_00FF;
                let trb = drb * inv + 0x0080_0080;
                let tga = dga * inv + 0x0080_0080;
                let drb_s = ((trb + ((trb >> 8) & 0x00FF_00FF)) >> 8) & 0x00FF_00FF;
                let dga_s = ((tga + ((tga >> 8) & 0x00FF_00FF)) >> 8) & 0x00FF_00FF;
                let r_c = (srb_o & 0xFF) + (drb_s & 0xFF);
                let b_c = (srb_o >> 16) + (drb_s >> 16);
                let g_c = (sga_o & 0xFF) + (dga_s & 0xFF);
                let a_c = sa + (dga_s >> 16);
                *dp = [r_c.min(255) as u8, g_c.min(255) as u8, b_c.min(255) as u8, a_c.min(255) as u8];
            }
        }
    }
}

/// Fast axis-aligned SWAR 8.8 fixed-point bilinear blitter (with 1:1 fast path and rotated fallback).
/// Uses 32-bit pixel loads, skips transparent quads in one check, and skips `SrcOver` on empty destinations.
fn blit_pixmap_fast(dst: &mut PixmapMut<'_>, src: tiny_skia::PixmapRef<'_>, tf: Transform, opacity: f32) {
    let op_255 = (opacity.clamp(0.0, 1.0) * 255.0).round() as u32;
    if op_255 == 0 {
        return;
    }
    let axis_aligned = tf.kx.abs() <= 1e-4 && tf.ky.abs() <= 1e-4 && tf.sx > 1e-4 && tf.sy > 1e-4;
    if !axis_aligned {
        let paint = PixmapPaint { opacity, quality: FilterQuality::Bilinear, ..Default::default() };
        dst.draw_pixmap(0, 0, src, &paint, tf, None);
        return;
    }
    let unscaled = (tf.sx - 1.0).abs() < 1e-3 && (tf.sy - 1.0).abs() < 1e-3;
    let aligned = (tf.tx - tf.tx.round()).abs() < 0.05 && (tf.ty - tf.ty.round()).abs() < 0.05;
    if unscaled && aligned {
        blit_premul_1to1(dst, src, tf.tx.round() as i32, tf.ty.round() as i32, op_255);
        return;
    }

    let sw = src.width() as usize;
    let sh = src.height() as usize;
    let dw = dst.width() as usize;
    let dh = dst.height() as usize;
    if sw == 0 || sh == 0 || dw == 0 || dh == 0 {
        return;
    }
    let dx0 = (tf.tx.floor() as isize).clamp(0, dw as isize) as usize;
    let dy0 = (tf.ty.floor() as isize).clamp(0, dh as isize) as usize;
    let dx1 = ((tf.tx + sw as f32 * tf.sx).ceil() as isize).clamp(0, dw as isize) as usize;
    let dy1 = ((tf.ty + sh as f32 * tf.sy).ceil() as isize).clamp(0, dh as isize) as usize;
    if dx1 <= dx0 || dy1 <= dy0 {
        return;
    }

    let inv_sx = 1.0 / tf.sx;
    let inv_sy = 1.0 / tf.sy;
    let max_sx = (sw - 1) as f32;
    let max_sy = (sh - 1) as f32;
    let (s_px, _) = src.data().as_chunks::<4>();
    let (d_px, _) = dst.data_mut().as_chunks_mut::<4>();

    BLIT_XLUT.with_borrow_mut(|xlut| {
        xlut.clear();
        xlut.reserve(dx1 - dx0);
        for x in dx0..dx1 {
            let fx = ((x as f32 + 0.5) - tf.tx) * inv_sx - 0.5;
            let ix0 = fx.floor().clamp(0.0, max_sx) as usize;
            let ix1 = (ix0 + 1).min(sw - 1);
            let wx = ((fx - ix0 as f32).clamp(0.0, 1.0) * 256.0).round() as u32;
            xlut.push((ix0, ix1, wx));
        }

        for y in dy0..dy1 {
            let fy = ((y as f32 + 0.5) - tf.ty) * inv_sy - 0.5;
            let iy0 = fy.floor().clamp(0.0, max_sy) as usize;
            let iy1 = (iy0 + 1).min(sh - 1);
            let wy = ((fy - iy0 as f32).clamp(0.0, 1.0) * 256.0).round() as u32;
            let inv_wy = 256 - wy;
            let row0 = &s_px[iy0 * sw..(iy0 + 1) * sw];
            let row1 = &s_px[iy1 * sw..(iy1 + 1) * sw];
            let dst_row = &mut d_px[y * dw + dx0..y * dw + dx1];

            if op_255 == 255 {
                for (&(i0, i1, wx), dp) in xlut.iter().zip(dst_row.iter_mut()) {
                    let p00 = u32::from_le_bytes(row0[i0]);
                    let p10 = u32::from_le_bytes(row0[i1]);
                    let p01 = u32::from_le_bytes(row1[i0]);
                    let p11 = u32::from_le_bytes(row1[i1]);
                    if ((p00 | p10 | p01 | p11) >> 24) == 0 {
                        continue;
                    }
                    let inv_wx = 256 - wx;
                    let rb_t = (((p00 & 0x00FF_00FF) * inv_wx + (p10 & 0x00FF_00FF) * wx + 0x0080_0080) >> 8) & 0x00FF_00FF;
                    let rb_b = (((p01 & 0x00FF_00FF) * inv_wx + (p11 & 0x00FF_00FF) * wx + 0x0080_0080) >> 8) & 0x00FF_00FF;
                    let rb = ((rb_t * inv_wy + rb_b * wy + 0x0080_0080) >> 8) & 0x00FF_00FF;

                    let ga_t = ((((p00 >> 8) & 0x00FF_00FF) * inv_wx + ((p10 >> 8) & 0x00FF_00FF) * wx + 0x0080_0080) >> 8) & 0x00FF_00FF;
                    let ga_b = ((((p01 >> 8) & 0x00FF_00FF) * inv_wx + ((p11 >> 8) & 0x00FF_00FF) * wx + 0x0080_0080) >> 8) & 0x00FF_00FF;
                    let ga = ((ga_t * inv_wy + ga_b * wy + 0x0080_0080) >> 8) & 0x00FF_00FF;

                    let sa = ga >> 16;
                    let dpx = u32::from_le_bytes(*dp);
                    if sa == 255 || dpx == 0 {
                        *dp = (rb | (ga << 8)).to_le_bytes();
                    } else if sa > 0 {
                        let inv = 255 - sa;
                        let drb = dpx & 0x00FF_00FF;
                        let dga = (dpx >> 8) & 0x00FF_00FF;
                        let trb = drb * inv + 0x0080_0080;
                        let tga = dga * inv + 0x0080_0080;
                        let drb_s = ((trb + ((trb >> 8) & 0x00FF_00FF)) >> 8) & 0x00FF_00FF;
                        let dga_s = ((tga + ((tga >> 8) & 0x00FF_00FF)) >> 8) & 0x00FF_00FF;
                        let r_c = (rb & 0xFF) + (drb_s & 0xFF);
                        let b_c = (rb >> 16) + (drb_s >> 16);
                        let g_c = (ga & 0xFF) + (dga_s & 0xFF);
                        let a_c = sa + (dga_s >> 16);
                        *dp = [r_c.min(255) as u8, g_c.min(255) as u8, b_c.min(255) as u8, a_c.min(255) as u8];
                    }
                }
            } else {
                for (&(i0, i1, wx), dp) in xlut.iter().zip(dst_row.iter_mut()) {
                    let p00 = u32::from_le_bytes(row0[i0]);
                    let p10 = u32::from_le_bytes(row0[i1]);
                    let p01 = u32::from_le_bytes(row1[i0]);
                    let p11 = u32::from_le_bytes(row1[i1]);
                    if ((p00 | p10 | p01 | p11) >> 24) == 0 {
                        continue;
                    }
                    let inv_wx = 256 - wx;
                    let rb_t = (((p00 & 0x00FF_00FF) * inv_wx + (p10 & 0x00FF_00FF) * wx + 0x0080_0080) >> 8) & 0x00FF_00FF;
                    let rb_b = (((p01 & 0x00FF_00FF) * inv_wx + (p11 & 0x00FF_00FF) * wx + 0x0080_0080) >> 8) & 0x00FF_00FF;
                    let rb_raw = ((rb_t * inv_wy + rb_b * wy + 0x0080_0080) >> 8) & 0x00FF_00FF;

                    let ga_t = ((((p00 >> 8) & 0x00FF_00FF) * inv_wx + ((p10 >> 8) & 0x00FF_00FF) * wx + 0x0080_0080) >> 8) & 0x00FF_00FF;
                    let ga_b = ((((p01 >> 8) & 0x00FF_00FF) * inv_wx + ((p11 >> 8) & 0x00FF_00FF) * wx + 0x0080_0080) >> 8) & 0x00FF_00FF;
                    let ga_raw = ((ga_t * inv_wy + ga_b * wy + 0x0080_0080) >> 8) & 0x00FF_00FF;

                    let trb_o = rb_raw * op_255 + 0x0080_0080;
                    let tga_o = ga_raw * op_255 + 0x0080_0080;
                    let rb = ((trb_o + ((trb_o >> 8) & 0x00FF_00FF)) >> 8) & 0x00FF_00FF;
                    let ga = ((tga_o + ((tga_o >> 8) & 0x00FF_00FF)) >> 8) & 0x00FF_00FF;

                    let sa = ga >> 16;
                    if sa == 0 {
                        continue;
                    }
                    let dpx = u32::from_le_bytes(*dp);
                    if dpx == 0 {
                        *dp = (rb | (ga << 8)).to_le_bytes();
                        continue;
                    }
                    let inv = 255 - sa;
                    let drb = dpx & 0x00FF_00FF;
                    let dga = (dpx >> 8) & 0x00FF_00FF;
                    let trb = drb * inv + 0x0080_0080;
                    let tga = dga * inv + 0x0080_0080;
                    let drb_s = ((trb + ((trb >> 8) & 0x00FF_00FF)) >> 8) & 0x00FF_00FF;
                    let dga_s = ((tga + ((tga >> 8) & 0x00FF_00FF)) >> 8) & 0x00FF_00FF;
                    let r_c = (rb & 0xFF) + (drb_s & 0xFF);
                    let b_c = (rb >> 16) + (drb_s >> 16);
                    let g_c = (ga & 0xFF) + (dga_s & 0xFF);
                    let a_c = sa + (dga_s >> 16);
                    *dp = [r_c.min(255) as u8, g_c.min(255) as u8, b_c.min(255) as u8, a_c.min(255) as u8];
                }
            }
        }
    });
}

/// Fused single-pass glass material renderer: samples the blurred wallpaper (when present and
/// `!solid`) with 32-bit SWAR 8.8 bilinear interpolation, composites the vertical `tint_top → tint_bot`
/// gradient + top specular sheen in one integer scanline loop, and analytically clips the 4 rounded
/// corners. Replaces 5 separate full-panel passes + 2 `LinearGradient` `fill_path`s.
#[allow(clippy::too_many_arguments)]
fn render_glass_body_fused(
    out: &mut PixmapMut<'_>,
    wall: Option<&Pixmap>,
    screen_w: f32,
    screen_h: f32,
    screen_x: f32,
    screen_y: f32,
    rect_x: f32,
    rect_y: f32,
    rect_w: f32,
    rect_h: f32,
    rad: f32,
    tint_top: Color,
    tint_bot: Color,
    sheen_max: f32,
    solid: bool,
    op: f32,
) {
    let pw = out.width() as usize;
    let ph = out.height() as usize;
    if pw == 0 || ph == 0 || rect_w <= 0.0 || rect_h <= 0.0 {
        return;
    }
    let inv_rh = 1.0 / rect_h.max(1.0);
    let op_255 = (op.clamp(0.0, 1.0) * 255.0).round() as u32;

    if let Some(wall_pm) = wall.filter(|_| !solid && op_255 > 0) {
        let ww = wall_pm.width() as usize;
        let wh = wall_pm.height() as usize;
        let (w_px, _) = wall_pm.data().as_chunks::<4>();
        let (d_px, _) = out.data_mut().as_chunks_mut::<4>();
        let inv_sw = ww as f32 / screen_w.max(1.0);
        let inv_sh = wh as f32 / screen_h.max(1.0);
        let max_wx = (ww.saturating_sub(1)) as f32;
        let max_wy = (wh.saturating_sub(1)) as f32;

        BLIT_XLUT.with_borrow_mut(|xlut| {
            xlut.clear();
            xlut.reserve(pw);
            for x in 0..pw {
                let fx = (screen_x + x as f32 + 0.5) * inv_sw - 0.5;
                let ix0 = fx.floor().clamp(0.0, max_wx) as usize;
                let ix1 = (ix0 + 1).min(ww - 1);
                let wx = ((fx - ix0 as f32).clamp(0.0, 1.0) * 256.0).round() as u32;
                xlut.push((ix0, ix1, wx));
            }
            for y in 0..ph {
                let t = ((y as f32 + 0.5 - rect_y) * inv_rh).clamp(0.0, 1.0);
                let ta = (tint_top.a + (tint_bot.a - tint_top.a) * t) * op;
                let tr = (tint_top.r + (tint_bot.r - tint_top.r) * t) * ta;
                let tg = (tint_top.g + (tint_bot.g - tint_top.g) * t) * ta;
                let tb = (tint_top.b + (tint_bot.b - tint_top.b) * t) * ta;
                let sa = if sheen_max > 0.0 && t < 0.32 { sheen_max * op * (1.0 - t / 0.32) } else { 0.0 };
                let inv_s = 1.0 - sa;
                let or = ((sa + tr * inv_s).clamp(0.0, 1.0) * 255.0).round() as u32;
                let og = ((sa + tg * inv_s).clamp(0.0, 1.0) * 255.0).round() as u32;
                let ob = ((sa + tb * inv_s).clamp(0.0, 1.0) * 255.0).round() as u32;
                let oa = ((sa + ta * inv_s).clamp(0.0, 1.0) * 255.0).round() as u32;
                let inv_oa = 255 - oa;

                let fy = (screen_y + y as f32 + 0.5) * inv_sh - 0.5;
                let iy0 = fy.floor().clamp(0.0, max_wy) as usize;
                let iy1 = (iy0 + 1).min(wh - 1);
                let wy = ((fy - iy0 as f32).clamp(0.0, 1.0) * 256.0).round() as u32;
                let inv_wy = 256 - wy;
                let row0 = &w_px[iy0 * ww..(iy0 + 1) * ww];
                let row1 = &w_px[iy1 * ww..(iy1 + 1) * ww];
                let dst_row = &mut d_px[y * pw..(y + 1) * pw];

                let wall_mul = if op_255 == 255 { inv_oa } else { (inv_oa * op_255 + 127) / 255 };
                for (&(i0, i1, wx), dp) in xlut.iter().zip(dst_row.iter_mut()) {
                    let inv_wx = 256 - wx;
                    let p00 = u32::from_le_bytes(row0[i0]);
                    let p10 = u32::from_le_bytes(row0[i1]);
                    let p01 = u32::from_le_bytes(row1[i0]);
                    let p11 = u32::from_le_bytes(row1[i1]);

                    let rb_t = (((p00 & 0x00FF_00FF) * inv_wx + (p10 & 0x00FF_00FF) * wx + 0x0080_0080) >> 8) & 0x00FF_00FF;
                    let rb_b = (((p01 & 0x00FF_00FF) * inv_wx + (p11 & 0x00FF_00FF) * wx + 0x0080_0080) >> 8) & 0x00FF_00FF;
                    let wrb = ((rb_t * inv_wy + rb_b * wy + 0x0080_0080) >> 8) & 0x00FF_00FF;

                    let ga_t = ((((p00 >> 8) & 0x00FF_00FF) * inv_wx + ((p10 >> 8) & 0x00FF_00FF) * wx + 0x0080_0080) >> 8) & 0x00FF_00FF;
                    let ga_b = ((((p01 >> 8) & 0x00FF_00FF) * inv_wx + ((p11 >> 8) & 0x00FF_00FF) * wx + 0x0080_0080) >> 8) & 0x00FF_00FF;
                    let wga = ((ga_t * inv_wy + ga_b * wy + 0x0080_0080) >> 8) & 0x00FF_00FF;

                    let trb = wrb * wall_mul + 0x0080_0080;
                    let tga = wga * wall_mul + 0x0080_0080;
                    let wrb_s = ((trb + ((trb >> 8) & 0x00FF_00FF)) >> 8) & 0x00FF_00FF;
                    let wga_s = ((tga + ((tga >> 8) & 0x00FF_00FF)) >> 8) & 0x00FF_00FF;

                    *dp = [
                        (or + (wrb_s & 0xFF)).min(255) as u8,
                        (og + (wga_s & 0xFF)).min(255) as u8,
                        (ob + (wrb_s >> 16)).min(255) as u8,
                        (oa + (wga_s >> 16)).min(255) as u8,
                    ];
                }
            }
        });
    } else {
        let (d_px, _) = out.data_mut().as_chunks_mut::<4>();
        for y in 0..ph {
            let t = ((y as f32 + 0.5 - rect_y) * inv_rh).clamp(0.0, 1.0);
            let ta = (tint_top.a + (tint_bot.a - tint_top.a) * t) * op;
            let tr = (tint_top.r + (tint_bot.r - tint_top.r) * t) * ta;
            let tg = (tint_top.g + (tint_bot.g - tint_top.g) * t) * ta;
            let tb = (tint_top.b + (tint_bot.b - tint_top.b) * t) * ta;
            let sa = if !solid && sheen_max > 0.0 && t < 0.32 { sheen_max * op * (1.0 - t / 0.32) } else { 0.0 };
            let inv_s = 1.0 - sa;
            let px = [
                ((sa + tr * inv_s).clamp(0.0, 1.0) * 255.0).round() as u8,
                ((sa + tg * inv_s).clamp(0.0, 1.0) * 255.0).round() as u8,
                ((sa + tb * inv_s).clamp(0.0, 1.0) * 255.0).round() as u8,
                ((sa + ta * inv_s).clamp(0.0, 1.0) * 255.0).round() as u8,
            ];
            d_px[y * pw..(y + 1) * pw].fill(px);
        }
    }

    clip_rounded_rect_inplace(out, rect_x, rect_y, rect_w, rect_h, rad);
}

/// Punch out the interior of an axis-aligned rounded rectangle `[rx, rx+rw] × [ry, ry+rh]` (leaving
/// only the exterior drop shadow). Mirrors real CSS/Compositor drop shadows: prevents black shadow
/// from darkening translucent or fading-in glass AND lets `blit_pixmap_fast` skip ~80% of shadow pixels.
fn punch_rounded_rect_hole_inplace(pm: &mut PixmapMut<'_>, rx: f32, ry: f32, rw: f32, rh: f32, rad: f32) {
    let w = pm.width() as usize;
    let h = pm.height() as usize;
    if w == 0 || h == 0 || rw <= 2.0 || rh <= 2.0 {
        return;
    }
    // Inset by 1px so the glass rim/edge completely seals the cutout with zero hairline gap.
    let x_min = rx + 1.0;
    let y_min = ry + 1.0;
    let x_max = rx + rw - 1.0;
    let y_max = ry + rh - 1.0;
    let irw = x_max - x_min;
    let irh = y_max - y_min;
    if irw <= 0.0 || irh <= 0.0 {
        return;
    }
    let r = (rad - 1.0).clamp(0.0, irw.min(irh) * 0.5);
    let iy_start = (y_min.ceil() as isize).clamp(0, h as isize) as usize;
    let iy_end = (y_max.floor() as isize).clamp(0, h as isize) as usize;
    let ix_start = (x_min.ceil() as isize).clamp(0, w as isize) as usize;
    let ix_end = (x_max.floor() as isize).clamp(0, w as isize) as usize;
    if iy_start >= iy_end || ix_start >= ix_end {
        return;
    }

    let stride = w * 4;
    let data = pm.data_mut();
    let cx = x_min + irw * 0.5;
    let cy = y_min + irh * 0.5;
    let inner_hx = (irw * 0.5 - r).max(0.0);
    let inner_hy = (irh * 0.5 - r).max(0.0);
    let r2 = r * r;

    let top_end = ((y_min + r).ceil() as isize).clamp(iy_start as isize, iy_end as isize) as usize;
    let bot_start = (((y_max - r).floor() as isize).clamp(iy_start as isize, iy_end as isize) as usize).max(top_end);
    let left_end = ((x_min + r).ceil() as isize).clamp(ix_start as isize, ix_end as isize) as usize;
    let right_start = (((x_max - r).floor() as isize).clamp(ix_start as isize, ix_end as isize) as usize).max(left_end);

    // Fast memset zero of the entire middle band between the rounded corners.
    for y in top_end..bot_start {
        let row = y * stride;
        data[row + ix_start * 4..row + ix_end * 4].fill(0);
    }
    // Zero the horizontal core inside top and bottom corner bands.
    if left_end < right_start {
        for y in (iy_start..top_end).chain(bot_start..iy_end) {
            let row = y * stride;
            data[row + left_end * 4..row + right_start * 4].fill(0);
        }
    }
    // Zero strictly interior pixels inside the 4 corner boxes.
    let punch_corner = |data: &mut [u8], x0: usize, x1: usize, y0: usize, y1: usize| {
        for y in y0..y1 {
            let py = y as f32 + 0.5;
            let qy = (py - cy).abs() - inner_hy;
            let row = y * stride;
            for x in x0..x1 {
                let px = x as f32 + 0.5;
                let qx = (px - cx).abs() - inner_hx;
                if qx <= 0.0 || qy <= 0.0 || qx * qx + qy * qy <= r2 {
                    let off = row + x * 4;
                    data[off] = 0;
                    data[off + 1] = 0;
                    data[off + 2] = 0;
                    data[off + 3] = 0;
                }
            }
        }
    };
    punch_corner(data, ix_start, left_end, iy_start, top_end);
    punch_corner(data, right_start, ix_end, iy_start, top_end);
    punch_corner(data, ix_start, left_end, bot_start, iy_end);
    punch_corner(data, right_start, ix_end, bot_start, iy_end);
}

/// Bake the dual-layer studio drop shadow (soft 4× blurred ambient shadow + subtle contact shadow)
/// into a reusable pixmap that does not depend on screen position or backdrop content.
fn bake_studio_shadow(pw: u32, ph: u32, rad: f32, pad: i32, shadow_alpha: f32, shadow_reach: f32) -> Option<Pixmap> {
    let cw = pw + (pad * 2) as u32;
    let ch = ph + (pad * 2) as u32;
    let mut cpm = Pixmap::new(cw, ch)?;
    let pf = pad as f32;
    let dy = shadow_reach * 0.20;
    if let Some(sp) = icons::rounded_rect(pf, pf + dy, pw as f32, ph as f32, rad) {
        let mut paint = Paint::default();
        paint.set_color(sk_col(Color::BLACK.alpha(shadow_alpha * 0.72)));
        paint.anti_alias = true;
        cpm.fill_path(&sp, &paint, FillRule::Winding, Transform::identity(), None);
        let sigma = (shadow_reach * 0.34).clamp(3.0, 13.0);
        effect::blur_shadow_alpha_inplace(cpm.data_mut(), cw as usize, ch as usize, sigma);
    }
    // Tight subtle contact shadow directly below glass edge
    if let Some(cp) = icons::rounded_rect(pf - 0.5, pf + 1.2, pw as f32 + 1.0, ph as f32 + 0.5, rad + 0.5) {
        let mut paint = Paint::default();
        paint.set_color(sk_col(Color::BLACK.alpha(shadow_alpha * 0.22)));
        paint.anti_alias = true;
        cpm.fill_path(&cp, &paint, FillRule::Winding, Transform::identity(), None);
    }
    let mut cpm_mut = cpm.as_mut();
    punch_rounded_rect_hole_inplace(&mut cpm_mut, pf, pf, pw as f32, ph as f32, rad);
    Some(cpm)
}

/// Render a true soft blurred drop shadow during shape morphing (`w`/`h` changing) using a tiny
/// downsampled pooled scratch buffer (~0.15 ms, zero heap allocations, no hard-edged halo).
#[allow(clippy::too_many_arguments)]
fn draw_soft_morph_shadow(
    target: &mut PixmapMut<'_>,
    w: f32,
    h: f32,
    rad: f32,
    shadow_alpha: f32,
    shadow_reach: f32,
    tf: Transform,
    op: f32,
) {
    if tf.kx.abs() > 1e-4 || tf.ky.abs() > 1e-4 || tf.sx <= 1e-4 || tf.sy <= 1e-4 {
        return;
    }
    let scaled_w = w * tf.sx;
    let scaled_h = h * tf.sy;
    let scale_avg = (tf.sx + tf.sy) * 0.5;
    let reach = shadow_reach * scale_avg;
    let pad = (reach * 0.85).ceil().max(4.0);
    let ds = if scaled_w >= 180.0 && scaled_h >= 120.0 { 4.0f32 } else { 2.0f32 };
    let sw = ((scaled_w + pad * 2.0) / ds).ceil().max(4.0) as u32;
    let sh = ((scaled_h + pad * 2.0) / ds).ceil().max(4.0) as u32;
    let bytes = (sw as usize) * (sh as usize) * 4;
    let mut sbuf = take_scratch_buf(bytes);
    if let Some(mut spm) = PixmapMut::from_bytes(&mut sbuf[..bytes], sw, sh) {
        let dy = reach * 0.20;
        let rr = (rad * scale_avg).min(scaled_w.min(scaled_h) * 0.5);
        if let Some(sp) = icons::rounded_rect(pad / ds, (pad + dy) / ds, scaled_w / ds, scaled_h / ds, rr / ds) {
            let mut paint = Paint::default();
            paint.set_color(sk_col(Color::BLACK.alpha(shadow_alpha * 0.72)));
            paint.anti_alias = true;
            spm.fill_path(&sp, &paint, FillRule::Winding, Transform::identity(), None);
            let sigma = ((reach * 0.34).clamp(3.0, 13.0) / ds).max(1.0);
            effect::blur_shadow_alpha_inplace(spm.data_mut(), sw as usize, sh as usize, sigma);
            punch_rounded_rect_hole_inplace(&mut spm, pad / ds, pad / ds, scaled_w / ds, scaled_h / ds, rr / ds);
            let draw_tf = Transform::from_row(ds, 0.0, 0.0, ds, tf.tx - pad, tf.ty - pad);
            blit_pixmap_fast(target, spm.as_ref(), draw_tf, op);
        }
    }
    return_scratch_buf(sbuf);
}

fn take_scratch_buf(bytes: usize) -> Vec<u8> {
    let mut buf = SCRATCH_POOL.with_borrow_mut(|pool| {
        // Prefer the smallest pooled buffer that already fits without reallocating.
        let best = pool
            .iter()
            .enumerate()
            .filter(|(_, b)| b.capacity() >= bytes)
            .min_by_key(|(_, b)| b.capacity())
            .map(|(i, _)| i)
            .or_else(|| pool.iter().enumerate().max_by_key(|(_, b)| b.capacity()).map(|(i, _)| i));
        best.map(|i| pool.swap_remove(i)).unwrap_or_default()
    });
    if buf.len() < bytes {
        buf.resize(bytes, 0);
    }
    buf[..bytes].fill(0);
    buf
}

fn return_scratch_buf(buf: Vec<u8>) {
    // Avoid retaining abnormally huge one-off allocations forever.
    if buf.capacity() > 32 * 1024 * 1024 {
        return;
    }
    SCRATCH_POOL.with_borrow_mut(|pool| {
        if pool.len() < 8 {
            pool.push(buf);
        }
    });
}

/// Apply smoothstep top and bottom alpha fade ramps to a premultiplied RGBA `PixmapMut` in place.
fn apply_edge_fade_inplace(pm: &mut PixmapMut<'_>, fade_top: f32, fade_bottom: f32) {
    let w = pm.width() as usize;
    let h = pm.height() as usize;
    if w == 0 || h == 0 {
        return;
    }
    let ft = (fade_top.round() as usize).min(h / 2);
    let fb = (fade_bottom.round() as usize).min(h / 2);
    let data = pm.data_mut();
    let stride = w * 4;
    if ft > 0 {
        for y in 0..ft {
            let u = (y as f32 + 0.5) / ft as f32;
            let k = (u * u * (3.0 - 2.0 * u) * 255.0).round() as u16;
            for px in data[y * stride..(y + 1) * stride].chunks_exact_mut(4) {
                if px[3] == 0 {
                    continue;
                }
                px[0] = ((px[0] as u16 * k + 127) / 255) as u8;
                px[1] = ((px[1] as u16 * k + 127) / 255) as u8;
                px[2] = ((px[2] as u16 * k + 127) / 255) as u8;
                px[3] = ((px[3] as u16 * k + 127) / 255) as u8;
            }
        }
    }
    if fb > 0 {
        for i in 0..fb {
            let y = h - 1 - i;
            let u = (i as f32 + 0.5) / fb as f32;
            let k = (u * u * (3.0 - 2.0 * u) * 255.0).round() as u16;
            for px in data[y * stride..(y + 1) * stride].chunks_exact_mut(4) {
                if px[3] == 0 {
                    continue;
                }
                px[0] = ((px[0] as u16 * k + 127) / 255) as u8;
                px[1] = ((px[1] as u16 * k + 127) / 255) as u8;
                px[2] = ((px[2] as u16 * k + 127) / 255) as u8;
                px[3] = ((px[3] as u16 * k + 127) / 255) as u8;
            }
        }
    }
}

/// Composite `root` into `target` (premultiplied RGBA). `bg_wall` is the already-blurred
/// wallpaper pixmap at the same resolution as `target`, if available.
pub fn composite_into(root: &Visual, target: &mut Pixmap, bg_wall: Option<&Pixmap>, now: Instant) {
    tick_tree(root, now);
    let ctx = RenderCtx { parent_size: (0.0, 0.0), screen_w: target.width() as f32, screen_h: target.height() as f32, ox: 0.0, oy: 0.0, wall_id: bg_wall.map_or(0, |p| p.data().as_ptr() as u64) };
    let mut pm = target.as_mut();
    render_node(root, &mut pm, bg_wall, now, Transform::identity(), 1.0, ctx, false);
}

/// Composite only `region = (rx, ry, rw, rh)` of the `screen_w × screen_h` canvas into a pooled
/// premultiplied **RGBA** buffer and pass the pixel slice directly to `f` with zero per-frame heap
/// allocations or extra frame copies.
pub fn composite_region_rgba_with<R>(
    root: &Visual,
    screen_w: u32,
    screen_h: u32,
    region: (i32, i32, u32, u32),
    bg_wall: Option<&Bitmap>,
    thumbs: &[(Rect, f32, Rc<Bitmap>)],
    now: Instant,
    f: impl FnOnce(&[u8]) -> R,
) -> R {
    let (rx, ry, rw, rh) = region;
    let rw = rw.max(1);
    let rh = rh.max(1);
    let bytes = (rw as usize) * (rh as usize) * 4;
    let mut buf = COMPOSITE_BUF.with_borrow_mut(std::mem::take);
    if buf.len() < bytes {
        buf.resize(bytes, 0);
    }
    buf[..bytes].fill(0);

    let Some(mut pm) = PixmapMut::from_bytes(&mut buf[..bytes], rw, rh) else {
        COMPOSITE_BUF.with_borrow_mut(|slot| *slot = buf);
        return f(&[]);
    };
    tick_tree(root, now);
    let wall_pm = bg_wall.and_then(|b| b.pixmap());
    let ctx = RenderCtx { parent_size: (0.0, 0.0), screen_w: screen_w.max(1) as f32, screen_h: screen_h.max(1) as f32, ox: rx as f32, oy: ry as f32, wall_id: bg_wall.map_or(0, |b| b.id) };
    let root_tf = Transform::from_translate(-(rx as f32), -(ry as f32));
    render_node(root, &mut pm, wall_pm.as_deref(), now, root_tf, 1.0, ctx, false);

    for (r, radius, bmp) in thumbs {
        if r.w <= 1.0 || r.h <= 1.0 || bmp.w == 0 || bmp.h == 0 {
            continue;
        }
        let lx = r.x - rx as f32;
        let ly = r.y - ry as f32;
        if lx + r.w <= 0.0 || ly + r.h <= 0.0 || lx >= rw as f32 || ly >= rh as f32 {
            continue;
        }
        let Some(src) = bmp.pixmap() else { continue };
        let sx = r.w / bmp.w as f32;
        let sy = r.h / bmp.h as f32;
        let paint = PixmapPaint { opacity: 1.0, quality: FilterQuality::Bilinear, ..Default::default() };
        if *radius > 0.5 {
            let bx0 = lx.floor().max(0.0) as i32;
            let by0 = ly.floor().max(0.0) as i32;
            let bx1 = (lx + r.w).ceil().min(rw as f32) as i32;
            let by1 = (ly + r.h).ceil().min(rh as f32) as i32;
            let cw = (bx1 - bx0).max(0) as u32;
            let ch = (by1 - by0).max(0) as u32;
            if cw > 0 && ch > 0 {
                let cbytes = (cw as usize) * (ch as usize) * 4;
                let mut tbuf = take_scratch_buf(cbytes);
                if let Some(mut tmp) = PixmapMut::from_bytes(&mut tbuf[..cbytes], cw, ch) {
                    let tf = Transform::from_row(sx, 0.0, 0.0, sy, lx - bx0 as f32, ly - by0 as f32);
                    tmp.draw_pixmap(0, 0, src.as_ref().as_ref(), &paint, tf, None);
                    clip_rounded_rect_inplace(&mut tmp, lx - bx0 as f32, ly - by0 as f32, r.w, r.h, *radius);
                    pm.draw_pixmap(bx0, by0, tmp.as_ref(), &PixmapPaint::default(), Transform::identity(), None);
                }
                return_scratch_buf(tbuf);
                continue;
            }
        }
        let tf = Transform::from_row(sx, 0.0, 0.0, sy, lx, ly);
        pm.draw_pixmap(0, 0, src.as_ref().as_ref(), &paint, tf, None);
    }

    let result = f(&buf[..bytes]);
    COMPOSITE_BUF.with_borrow_mut(|slot| *slot = buf);
    result
}

/// Composite only `region = (rx, ry, rw, rh)` of the `screen_w × screen_h` canvas into a compact
/// premultiplied **BGRA** buffer ready for X11 `PutImage` / MIT-SHM.
pub fn composite_region_bgra(
    root: &Visual,
    screen_w: u32,
    screen_h: u32,
    region: (i32, i32, u32, u32),
    bg_wall: Option<&Bitmap>,
    thumbs: &[(Rect, f32, Rc<Bitmap>)],
    now: Instant,
) -> Vec<u8> {
    composite_region_rgba_with(root, screen_w, screen_h, region, bg_wall, thumbs, now, |rgba| {
        let mut out = vec![0u8; rgba.len()];
        effect::copy_rgba_to_bgra(rgba, &mut out);
        out
    })
}

/// Composite `root` into a fresh `w × h` premultiplied **BGRA** buffer ready for X11 `PutImage`,
/// optionally drawing rounded live window thumbnails on top.
pub fn composite_to_bgra(
    root: &Visual,
    w: u32,
    h: u32,
    bg_wall: Option<&Bitmap>,
    thumbs: &[(Rect, f32, Rc<Bitmap>)],
    now: Instant,
) -> Vec<u8> {
    composite_region_bgra(root, w, h, (0, 0, w, h), bg_wall, thumbs, now)
}

fn sk_col(c: Color) -> tiny_skia::Color {
    tiny_skia::Color::from_rgba(c.r.clamp(0.0, 1.0), c.g.clamp(0.0, 1.0), c.b.clamp(0.0, 1.0), c.a.clamp(0.0, 1.0))
        .unwrap_or(tiny_skia::Color::TRANSPARENT)
}

pub(crate) fn node_val(n: &Node, prop: Prop, base: f32, now: Instant) -> f32 {
    for k in &n.kf {
        if k.prop == prop {
            return k.sample(now).0;
        }
    }
    base
}

fn render_node(v: &Visual, target: &mut PixmapMut<'_>, bg_wall: Option<&Pixmap>, now: Instant, parent_tf: Transform, parent_op: f32, ctx: RenderCtx, parent_animating: bool) {
    let n = v.0.borrow();
    if !n.visible {
        return;
    }
    let op = (node_val(&n, Prop::Opacity, n.opacity.value(now), now) * parent_op).clamp(0.0, 1.0);
    if op <= 0.002 {
        return;
    }
    let shape_morphing = !n.w.settled(now)
        || !n.h.settled(now)
        || !n.radius.settled(now)
        || n.kf.iter().any(|k| matches!(k.prop, Prop::Width | Prop::Height | Prop::Radius));
    let node_animating = parent_animating
        || shape_morphing
        || !n.x.settled(now)
        || !n.y.settled(now)
        || !n.scale_x.settled(now)
        || !n.scale_y.settled(now)
        || !n.rotation.settled(now)
        || n.kf.iter().any(|k| matches!(k.prop, Prop::OffsetX | Prop::OffsetY | Prop::ScaleX | Prop::ScaleY | Prop::Rotation));
    let (tf, w, h, radius) = node_transform(&n, now, parent_tf, ctx.parent_size);

    match &n.content {
        NodeContent::Empty => {}
        NodeContent::Solid(col) => {
            if w > 0.0 && h > 0.0 {
                if let Some(p) = tiny_skia::Rect::from_xywh(0.0, 0.0, w, h).map(PathBuilder::from_rect) {
                    let mut paint = Paint::default();
                    paint.set_color(sk_col(col.alpha(col.a * op)));
                    target.fill_path(&p, &paint, FillRule::Winding, tf, None);
                }
            }
        }
        NodeContent::Radial(col) => {
            if w > 0.0 && h > 0.0 {
                let r = (w.min(h)) * 0.5;
                let stops = vec![
                    GradientStop::new(0.0, sk_col(col.alpha(col.a * op))),
                    GradientStop::new(0.55, sk_col(col.alpha(col.a * op * 0.35))),
                    GradientStop::new(1.0, sk_col(col.alpha(0.0))),
                ];
                if let Some(shader) = RadialGradient::new(Point::from_xy(w * 0.5, h * 0.5), Point::from_xy(w * 0.5, h * 0.5), r, stops, SpreadMode::Pad, Transform::identity()) {
                    if let Some(p) = tiny_skia::Rect::from_xywh(0.0, 0.0, w, h).map(PathBuilder::from_rect) {
                        let mut paint = Paint::default();
                        paint.shader = shader;
                        paint.anti_alias = true;
                        target.fill_path(&p, &paint, FillRule::Winding, tf, None);
                    }
                }
            }
        }
        NodeContent::Rounded { fill, stroke, stroke_w, radius: r } => {
            let rr = if radius > 0.0 { radius } else { *r };
            if fill.a > 0.0 && w > 0.0 && h > 0.0 {
                if let Some(p) = icons::rounded_rect(0.0, 0.0, w, h, rr) {
                    let mut paint = Paint::default();
                    paint.set_color(sk_col(fill.alpha(fill.a * op)));
                    paint.anti_alias = true;
                    target.fill_path(&p, &paint, FillRule::Winding, tf, None);
                }
            }
            if stroke.a > 0.0 && *stroke_w > 0.0 && w > 0.0 && h > 0.0 {
                let half = *stroke_w * 0.5;
                if let Some(p) = icons::rounded_rect(half, half, (w - *stroke_w).max(0.0), (h - *stroke_w).max(0.0), (rr - half).max(0.0)) {
                    let mut paint = Paint::default();
                    paint.set_color(sk_col(stroke.alpha(stroke.a * op)));
                    paint.anti_alias = true;
                    let st = Stroke { width: *stroke_w, ..Default::default() };
                    target.stroke_path(&p, &paint, &st, tf, None);
                }
            }
        }
        NodeContent::Layer(pm_cell) => {
            if let Some(pm) = pm_cell.borrow().as_ref() {
                if w > 0.0 && h > 0.0 && ((w - pm.width() as f32).abs() > 1.0 || (h - pm.height() as f32).abs() > 1.0) {
                    let ltf = tf.pre_scale(w / pm.width() as f32, h / pm.height() as f32);
                    blit_pixmap_fast(target, pm.as_ref(), ltf, op);
                } else {
                    blit_pixmap_fast(target, pm.as_ref(), tf, op);
                }
            }
        }
        NodeContent::Bitmap(bmp) => {
            if let Some(pm) = bmp.pixmap() {
                let ltf = if w > 0.0 && h > 0.0 {
                    tf.pre_scale(w / pm.width().max(1) as f32, h / pm.height().max(1) as f32)
                } else {
                    tf
                };
                blit_pixmap_fast(target, pm.as_ref().as_ref(), ltf, op);
            }
        }
        NodeContent::Glass { shadow_alpha, shadow_reach, tint_top, tint_bot, rim, rim_width, over_blur, blur_sigma, solid, radius: rr } => {
            let rad = if radius > 0.0 { radius } else { *rr };
            if w > 1.0 && h > 1.0 {
                if !*over_blur {
                    let pw = w.round().max(1.0) as u32;
                    let ph = h.round().max(1.0) as u32;
                    let has_shadow = *shadow_alpha > 0.01 && *shadow_reach > 1.0;
                    let pad = if has_shadow { (*shadow_reach * 0.85).ceil() as i32 } else { 1 };
                    let sx_px = (ctx.ox + tf.tx).round() as i32;
                    let sy_px = (ctx.oy + tf.ty).round() as i32;
                    let sample_wall = !*solid && bg_wall.is_some();
                    let key = GlassCacheKey {
                        w: pw,
                        h: ph,
                        rad_10: (rad.max(0.0) * 10.0).round() as u32,
                        screen_x: if sample_wall { sx_px } else { 0 },
                        screen_y: if sample_wall { sy_px } else { 0 },
                        solid: *solid,
                        wall_id: if sample_wall { ctx.wall_id } else { 0 },
                        tint_top: q_col(*tint_top),
                        tint_bot: q_col(*tint_bot),
                        rim_top: q_col(rim.0),
                        rim_bot: q_col(rim.1),
                        rim_w10: (*rim_width * 10.0).round().clamp(0.0, 255.0) as u8,
                        shadow_a: (shadow_alpha.clamp(0.0, 1.0) * 255.0).round() as u8,
                        shadow_r: shadow_reach.max(0.0).round() as u16,
                    };
                    let shadow_key = ShadowCacheKey {
                        w: pw,
                        h: ph,
                        rad_10: key.rad_10,
                        shadow_a: key.shadow_a,
                        shadow_r: key.shadow_r,
                    };
                    let unscaled = (tf.sx - 1.0).abs() < 1e-3
                        && (tf.sy - 1.0).abs() < 1e-3
                        && tf.kx.abs() < 1e-4
                        && tf.ky.abs() < 1e-4;
                    let mut cache_slot = n.glass_cache.borrow_mut();
                    let exact_hit = unscaled && cache_slot.as_ref().is_some_and(|c| c.key == key);
                    // Only reuse cached glass across motion/scale when no screen-locked backdrop is
                    // sampled (Solid mode). For Live/Wallpaper glass, sample at exact screen coords
                    // while moving or scaling so the backdrop stays fixed behind the glass and never
                    // jumps when the animation settles.
                    let motion_hit = !exact_hit
                        && !sample_wall
                        && node_animating
                        && !shape_morphing
                        && cache_slot.as_ref().is_some_and(|c| c.key.same_surface(&key));
                    let needs_bake = !exact_hit && !motion_hit;
                    let use_dynamic = needs_bake && (shape_morphing || (sample_wall && (node_animating || !unscaled)));
                    if use_dynamic {
                        // Fast zero-alloc single-pass screen-locked glass path during motion/scale/morph,
                        // always backed by a true blurred soft studio shadow (never a hard grey halo).
                        drop(cache_slot);
                        if has_shadow {
                            if !shape_morphing {
                                let mut s_slot = n.shadow_cache.borrow_mut();
                                if s_slot.as_ref().is_none_or(|s| s.key != shadow_key) {
                                    if let Some(spm) = bake_studio_shadow(pw, ph, rad, pad, *shadow_alpha, *shadow_reach) {
                                        *s_slot = Some(ShadowCache { key: shadow_key, pad, pm: spm });
                                    }
                                }
                                if let Some(sc) = s_slot.as_ref() {
                                    let stf = tf.pre_translate(-(sc.pad as f32), -(sc.pad as f32));
                                    blit_pixmap_fast(target, sc.pm.as_ref(), stf, op);
                                }
                            } else {
                                draw_soft_morph_shadow(target, w, h, rad, *shadow_alpha, *shadow_reach, tf, op);
                            }
                        }
                        if tf.kx.abs() <= 1e-4 && tf.ky.abs() <= 1e-4 && tf.sx > 1e-4 && tf.sy > 1e-4 {
                            let bx0 = tf.tx.floor().max(0.0) as i32;
                            let by0 = tf.ty.floor().max(0.0) as i32;
                            let bx1 = (tf.tx + w * tf.sx).ceil().min(target.width() as f32) as i32;
                            let by1 = (tf.ty + h * tf.sy).ceil().min(target.height() as f32) as i32;
                            let cw = (bx1 - bx0).max(0) as u32;
                            let ch = (by1 - by0).max(0) as u32;
                            if cw > 0 && ch > 0 {
                                let cbytes = (cw as usize) * (ch as usize) * 4;
                                let mut wbuf = take_scratch_buf(cbytes);
                                if let Some(mut wtmp) = PixmapMut::from_bytes(&mut wbuf[..cbytes], cw, ch) {
                                    let rr = rad * (tf.sx.abs() + tf.sy.abs()) * 0.5;
                                    render_glass_body_fused(
                                        &mut wtmp,
                                        bg_wall,
                                        ctx.screen_w,
                                        ctx.screen_h,
                                        ctx.ox + bx0 as f32,
                                        ctx.oy + by0 as f32,
                                        tf.tx - bx0 as f32,
                                        tf.ty - by0 as f32,
                                        w * tf.sx,
                                        h * tf.sy,
                                        rr,
                                        *tint_top,
                                        *tint_bot,
                                        0.12,
                                        *solid,
                                        op,
                                    );
                                    blit_premul_1to1(target, wtmp.as_ref(), bx0, by0, 255);
                                }
                                return_scratch_buf(wbuf);
                            }
                        } else if let Some(path) = icons::rounded_rect(0.0, 0.0, w, h, rad) {
                            let mut paint = Paint::default();
                            paint.set_color(sk_col(tint_top.alpha(tint_top.a * op)));
                            paint.anti_alias = true;
                            target.fill_path(&path, &paint, FillRule::Winding, tf, None);
                        }
                        if rim.0.a > 0.005 || rim.1.a > 0.005 {
                            let rw = (*rim_width).max(1.0);
                            let ins = rw * 0.5;
                            if let Some(rp) = icons::rounded_rect(ins, ins, (w - rw).max(0.0), (h - rw).max(0.0), (rad - ins).max(0.0)) {
                                let mut rpaint = Paint::default();
                                rpaint.set_color(sk_col(rim.0.alpha(rim.0.a * op)));
                                rpaint.anti_alias = true;
                                target.stroke_path(&rp, &rpaint, &Stroke { width: rw, ..Default::default() }, tf, None);
                            }
                        }
                    } else {
                        if needs_bake {
                            let cw = pw + (pad * 2) as u32;
                            let ch = ph + (pad * 2) as u32;
                            let base_pm = if has_shadow {
                                let mut s_slot = n.shadow_cache.borrow_mut();
                                if s_slot.as_ref().is_none_or(|s| s.key != shadow_key) {
                                    if let Some(spm) = bake_studio_shadow(pw, ph, rad, pad, *shadow_alpha, *shadow_reach) {
                                        *s_slot = Some(ShadowCache { key: shadow_key, pad, pm: spm });
                                    }
                                }
                                s_slot.as_ref().map(|s| s.pm.clone())
                            } else {
                                Pixmap::new(cw, ch)
                            };
                            if let Some(mut cpm) = base_pm {
                                let pf = pad as f32;
                                // 2–4) Fused single-pass blurred wallpaper + tint gradient + top specular sheen + analytical corners
                                {
                                    let wbytes = (pw as usize) * (ph as usize) * 4;
                                    let mut wbuf = take_scratch_buf(wbytes);
                                    if let Some(mut wtmp) = PixmapMut::from_bytes(&mut wbuf[..wbytes], pw, ph) {
                                        render_glass_body_fused(
                                            &mut wtmp,
                                            bg_wall,
                                            ctx.screen_w,
                                            ctx.screen_h,
                                            sx_px as f32,
                                            sy_px as f32,
                                            0.0,
                                            0.0,
                                            pw as f32,
                                            ph as f32,
                                            rad,
                                            *tint_top,
                                            *tint_bot,
                                            0.12,
                                            *solid,
                                            1.0,
                                        );
                                        let mut cpm_mut = cpm.as_mut();
                                        blit_premul_1to1(&mut cpm_mut, wtmp.as_ref(), pad, pad, 255);
                                    }
                                    return_scratch_buf(wbuf);
                                }
                                // 5) Crisp rim border gradient (top rim.0 -> bottom rim.1)
                                if rim.0.a > 0.005 || rim.1.a > 0.005 {
                                    let body_tf = Transform::from_translate(pf, pf);
                                    let rw = (*rim_width).max(1.0);
                                    let ins = rw * 0.5;
                                    if let Some(rp) = icons::rounded_rect(ins, ins, (pw as f32 - rw).max(0.0), (ph as f32 - rw).max(0.0), (rad - ins).max(0.0)) {
                                        let mut rpaint = Paint::default();
                                        let rim_stops = vec![
                                            GradientStop::new(0.0, sk_col(rim.0)),
                                            GradientStop::new(1.0, sk_col(rim.1)),
                                        ];
                                        if let Some(shader) = tiny_skia::LinearGradient::new(
                                            Point::from_xy(0.0, 0.0),
                                            Point::from_xy(0.0, ph as f32),
                                            rim_stops,
                                            SpreadMode::Pad,
                                            Transform::identity(),
                                        ) {
                                            rpaint.shader = shader;
                                        } else {
                                            rpaint.set_color(sk_col(rim.0));
                                        }
                                        rpaint.anti_alias = true;
                                        cpm.stroke_path(&rp, &rpaint, &Stroke { width: rw, ..Default::default() }, body_tf, None);
                                    }
                                }
                                *cache_slot = Some(GlassCache { key, pad, pm: cpm });
                            }
                        }
                        if let Some(cached) = cache_slot.as_ref() {
                            let draw_tf = tf.pre_translate(-(cached.pad as f32), -(cached.pad as f32));
                            blit_pixmap_fast(target, cached.pm.as_ref(), draw_tf, op);
                        }
                    }
                } else {
                    // Live `over_blur` branch for menus/popovers above existing panels
                    if *shadow_alpha > 0.01 && *shadow_reach > 1.0 {
                        let layers = 2;
                        for i in 0..layers {
                            let t = (i + 1) as f32 / layers as f32;
                            let spread = *shadow_reach * t * 0.55;
                            let dy = *shadow_reach * t * 0.24;
                            let a = *shadow_alpha * op * (1.0 - t * 0.62) * 0.62;
                            if let Some(sp) = icons::rounded_rect(-spread, -spread + dy, w + spread * 2.0, h + spread * 2.0, rad + spread * 0.72) {
                                let mut paint = Paint::default();
                                paint.set_color(sk_col(Color::BLACK.alpha(a)));
                                paint.anti_alias = true;
                                target.fill_path(&sp, &paint, FillRule::Winding, tf, None);
                            }
                        }
                    }
                    if let Some(path) = icons::rounded_rect(0.0, 0.0, w, h, rad) {
                        if !*solid {
                            let bx0 = tf.tx.floor().max(0.0) as i32;
                            let by0 = tf.ty.floor().max(0.0) as i32;
                            let bx1 = (tf.tx + w * tf.sx).ceil().min(target.width() as f32) as i32;
                            let by1 = (tf.ty + h * tf.sy).ceil().min(target.height() as f32) as i32;
                            let cw = (bx1 - bx0).max(0) as u32;
                            let ch = (by1 - by0).max(0) as u32;
                            if cw > 0 && ch > 0 {
                                let local_tf = tf.post_translate(-bx0 as f32, -by0 as f32);
                                let sigma = (*blur_sigma).max(8.0);
                                let margin = (sigma * 2.0).ceil() as usize;
                                let tw = target.width() as usize;
                                let th = target.height() as usize;
                                let ux0 = bx0 as usize;
                                let uy0 = by0 as usize;
                                let ux1 = bx1 as usize;
                                let uy1 = by1 as usize;
                                let px0 = ux0.saturating_sub(margin);
                                let py0 = uy0.saturating_sub(margin);
                                let px1 = (ux1 + margin).min(tw);
                                let py1 = (uy1 + margin).min(th);
                                let rw = px1 - px0;
                                let rh = py1 - py0;
                                if rw > 0 && rh > 0 {
                                    let sbytes = rw * rh * 4;
                                    let mut snap = take_scratch_buf(sbytes);
                                    {
                                        let src = target.as_ref().data();
                                        for yy in 0..rh {
                                            let s_off = ((py0 + yy) * tw + px0) * 4;
                                            let d_off = yy * rw * 4;
                                            snap[d_off..d_off + rw * 4].copy_from_slice(&src[s_off..s_off + rw * 4]);
                                        }
                                    }
                                    effect::blur_region_inplace(
                                        &mut snap[..sbytes],
                                        rw,
                                        rh,
                                        ux0 - px0,
                                        uy0 - py0,
                                        ux1 - px0,
                                        uy1 - py0,
                                        sigma,
                                    );
                                    let cw_u = cw as usize;
                                    let ch_u = ch as usize;
                                    let cbytes = cw_u * ch_u * 4;
                                    let mut wbuf = take_scratch_buf(cbytes);
                                    let off_x = ux0 - px0;
                                    let off_y = uy0 - py0;
                                    for yy in 0..ch_u {
                                        let s_off = ((off_y + yy) * rw + off_x) * 4;
                                        let d_off = yy * cw_u * 4;
                                        wbuf[d_off..d_off + cw_u * 4].copy_from_slice(&snap[s_off..s_off + cw_u * 4]);
                                    }
                                    return_scratch_buf(snap);
                                    if let Some(mut wtmp) = PixmapMut::from_bytes(&mut wbuf[..cbytes], cw, ch) {
                                        if local_tf.kx.abs() <= 1e-4 && local_tf.ky.abs() <= 1e-4 {
                                            let rr = rad * (local_tf.sx.abs() + local_tf.sy.abs()) * 0.5;
                                            clip_rounded_rect_inplace(&mut wtmp, local_tf.tx, local_tf.ty, w * local_tf.sx, h * local_tf.sy, rr);
                                        } else if let Some(mut mask) = tiny_skia::Mask::new(cw, ch) {
                                            mask.fill_path(&path, FillRule::Winding, true, local_tf);
                                            apply_mask_inplace(&mut wtmp, &mask);
                                        }
                                        let bpaint = PixmapPaint { opacity: op, quality: FilterQuality::Nearest, ..Default::default() };
                                        target.draw_pixmap(bx0, by0, wtmp.as_ref(), &bpaint, Transform::identity(), None);
                                    }
                                    return_scratch_buf(wbuf);
                                }
                            }
                        }
                        let mut paint = Paint::default();
                        paint.anti_alias = true;
                        let gstops = vec![
                            GradientStop::new(0.0, sk_col(tint_top.alpha(tint_top.a * op))),
                            GradientStop::new(1.0, sk_col(tint_bot.alpha(tint_bot.a * op))),
                        ];
                        if let Some(shader) = tiny_skia::LinearGradient::new(
                            Point::from_xy(0.0, 0.0),
                            Point::from_xy(0.0, h),
                            gstops,
                            SpreadMode::Pad,
                            Transform::identity(),
                        ) {
                            paint.shader = shader;
                        } else {
                            paint.set_color(sk_col(tint_top.alpha(tint_top.a * op)));
                        }
                        target.fill_path(&path, &paint, FillRule::Winding, tf, None);
                        if !*solid {
                            let sheen_stops = vec![
                                GradientStop::new(0.0, sk_col(Color::WHITE.alpha(0.09 * op))),
                                GradientStop::new(0.35, sk_col(Color::WHITE.alpha(0.0))),
                            ];
                            if let Some(shader) = tiny_skia::LinearGradient::new(
                                Point::from_xy(0.0, 0.0),
                                Point::from_xy(0.0, h),
                                sheen_stops,
                                SpreadMode::Pad,
                                Transform::identity(),
                            ) {
                                let mut sp = Paint::default();
                                sp.shader = shader;
                                sp.anti_alias = true;
                                target.fill_path(&path, &sp, FillRule::Winding, tf, None);
                            }
                        }
                        if rim.0.a > 0.005 || rim.1.a > 0.005 {
                            let rw = (*rim_width).max(1.0);
                            let ins = rw * 0.5;
                            if let Some(rp) = icons::rounded_rect(ins, ins, (w - rw).max(0.0), (h - rw).max(0.0), (rad - ins).max(0.0)) {
                                let mut rpaint = Paint::default();
                                rpaint.set_color(sk_col(rim.0.alpha(rim.0.a * op)));
                                rpaint.anti_alias = true;
                                target.stroke_path(&rp, &rpaint, &Stroke { width: rw, ..Default::default() }, tf, None);
                            }
                        }
                    }
                }
            }
        }
        NodeContent::Wave { color, levels, .. } => {
            if w > 0.0 && h > 0.0 {
                let nbars = 5usize;
                let gap = (w * 0.12).max(1.5);
                let bw = ((w - gap * (nbars - 1) as f32) / nbars as f32).max(1.5);
                let mut paint = Paint::default();
                paint.set_color(sk_col(color.alpha(color.a * op)));
                paint.anti_alias = true;
                for i in 0..nbars {
                    let lvl = levels[i].value(now).clamp(0.16, 1.0);
                    let bh = (h * lvl).max(bw);
                    let bx = i as f32 * (bw + gap);
                    let by = (h - bh) * 0.5;
                    if let Some(bp) = icons::rounded_rect(bx, by, bw, bh, bw * 0.5) {
                        target.fill_path(&bp, &paint, FillRule::Winding, tf, None);
                    }
                }
            }
        }
    }

    if n.children.is_empty() {
        return;
    }
    let ctx = RenderCtx { parent_size: (w, h), ..ctx };
    let clip = n.clip;

    match clip {
        ClipMode::None => {
            for c in &n.children {
                render_node(c, target, bg_wall, now, tf, op, ctx, node_animating);
            }
        }
        ClipMode::Inset | ClipMode::Rounded(_) => {
            let rad = match clip {
                ClipMode::Rounded(r) => if r > 0.0 { r } else { radius },
                _ => 0.0,
            };
            if w <= 0.5 || h <= 0.5 {
                return;
            }
            // Render clipped children into a pooled scratch buffer.
            let bx0 = tf.tx.floor().max(0.0) as i32;
            let by0 = tf.ty.floor().max(0.0) as i32;
            let bx1 = (tf.tx + w * tf.sx).ceil().min(target.width() as f32) as i32;
            let by1 = (tf.ty + h * tf.sy).ceil().min(target.height() as f32) as i32;
            let cw = (bx1 - bx0).max(0) as u32;
            let ch = (by1 - by0).max(0) as u32;
            if cw == 0 || ch == 0 {
                return;
            }
            let cbytes = (cw as usize) * (ch as usize) * 4;
            let mut tbuf = take_scratch_buf(cbytes);
            if let Some(mut tmp) = PixmapMut::from_bytes(&mut tbuf[..cbytes], cw, ch) {
                let local_tf = tf.post_translate(-bx0 as f32, -by0 as f32);
                let child_ctx = RenderCtx { ox: ctx.ox + bx0 as f32, oy: ctx.oy + by0 as f32, ..ctx };
                for c in &n.children {
                    render_node(c, &mut tmp, bg_wall, now, local_tf, op, child_ctx, node_animating);
                }
                // Soften the moving edge of a reveal until the whole page fits.
                let reveal = (n.h.target() - h).abs().min(rad) * 2.0;
                let fade_top = n.fade_top.max(reveal * n.anchor.1);
                let fade_bottom = n.fade_bottom.max(reveal * (1.0 - n.anchor.1));
                if fade_top > 0.5 || fade_bottom > 0.5 {
                    apply_edge_fade_inplace(&mut tmp, fade_top, fade_bottom);
                }
                let axis_aligned = local_tf.kx.abs() <= 1e-4 && local_tf.ky.abs() <= 1e-4;
                if axis_aligned {
                    let rx = local_tf.tx;
                    let ry = local_tf.ty;
                    let rw = w * local_tf.sx;
                    let rh = h * local_tf.sy;
                    let rr = rad * (local_tf.sx.abs() + local_tf.sy.abs()) * 0.5;
                    let needs_clip = rr > 0.5
                        || rx > 0.01
                        || ry > 0.01
                        || rx + rw < (cw as f32) - 0.01
                        || ry + rh < (ch as f32) - 0.01;
                    if needs_clip {
                        clip_rounded_rect_inplace(&mut tmp, rx, ry, rw, rh, rr);
                    }
                } else if let Some(mut mask) = tiny_skia::Mask::new(cw, ch) {
                    if let Some(path) = icons::rounded_rect(0.0, 0.0, w, h, rad) {
                        mask.fill_path(&path, FillRule::Winding, true, local_tf);
                    }
                    apply_mask_inplace(&mut tmp, &mask);
                }
                blit_premul_1to1(target, tmp.as_ref(), bx0, by0, 255);
            }
            return_scratch_buf(tbuf);
        }
    }
}

/// Convenience helper for converting a `Rect` to `(x, y, w, h)`.
pub fn bounds_of(r: Rect) -> (f32, f32, f32, f32) {
    (r.x, r.y, r.w, r.h)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gfx::Gfx;
    use crate::glass::{Backdrop, Glass, GlassStyle, Shape};
    use smooth_shapes::color::Palette;
    use smooth_shapes::rect;

    #[test]
    fn lens_spreads_neighbours_and_lifts_away_from_either_edge() {
        let lens = crate::parts::Lens::new(&Gfx::new().unwrap()).unwrap();
        lens.follow(100.0).unwrap();
        lens.strength(1.0, Duration::ZERO).unwrap();
        let icon = Visual::new();
        icon.set_size(32.0, 32.0);
        lens.attach(&icon, 92.0, 1.4, false).unwrap();
        for (dx, edge) in [(-40.0, 0.0), (40.0, 32.0)] {
            icon.set_offset(84.0 + dx, 0.0);
            icon.set_center(16.0, edge);
            let (tf, ..) = node_transform(&icon.0.borrow(), Instant::now(), Transform::identity(), (0.0, 0.0));
            let mut center = Point::from_xy(16.0, 16.0);
            tf.map_point(&mut center);
            assert!((center.x - 100.0) * dx.signum() > dx.abs());
            assert!((center.y - edge).abs() > 16.0);
        }
    }

    #[test]
    fn pages_stay_on_the_glass_edge_during_a_morph() {
        let gfx = Gfx::new().unwrap();
        for edge in [0.0, 1.0] {
            let glass = Glass::new(&gfx, (800.0, 700.0)).unwrap();
            glass.set_anchor(0.5, edge).unwrap();
            let shape = |w, h| Shape { rect: rect(400.0 - w / 2.0, 50.0 + (600.0 - h) * edge, w, h), radius: 20.0 };
            glass.move_to(shape(160.0, 48.0), None).unwrap();
            glass.show().unwrap();
            let page = Visual::new();
            glass.pin(&page, 440.0, 480.0).unwrap();
            let mark = Visual::new();
            mark.set_size(8.0, 8.0);
            mark.set_offset(216.0, 12.0 + 448.0 * edge);
            mark.0.borrow_mut().content = NodeContent::Solid(Color::WHITE);
            page.add_top(&mark);
            glass.content.add_top(&page);
            glass.move_to(shape(440.0, 480.0), smooth_motion::Motion::default().panel()).unwrap();
            for ms in [0, 55, 100, 500] {
                let mut pm = Pixmap::new(800, 700).unwrap();
                composite_into(&glass.root, &mut pm, None, Instant::now() + Duration::from_millis(ms));
                assert_eq!(pm.pixel(400, if edge == 0.0 { 66 } else { 634 }).unwrap().red(), 255, "edge={edge} ms={ms}");
            }
        }
    }

    #[test]
    fn a_hidden_carrier_does_not_keep_its_children_awake() {
        let root = Visual::new();
        root.set_opacity(0.0);
        let child = Visual::new();
        root.add_top(&child);
        let now = Instant::now();
        child.spring_to(Prop::OffsetX, 100.0, smooth_motion::Motion::default().follow(), now);
        assert!(!has_active(&root, now));
        crate::glass::fade(&root, None, 1.0, Duration::from_millis(120), Duration::ZERO).unwrap();
        assert!(has_active(&root, now));
    }

    #[test]
    fn clipped_glass_content_is_visible() {
        let gfx = Gfx::new().expect("gfx");
        let pal = Palette::new(true, smooth_shapes::color::rgb(0x3584e4), 1.0);
        let style = GlassStyle::new(&gfx, Backdrop::Wallpaper, 1.0, (1.0, 1.0), (0.0, 1.0)).expect("style");
        let root = Visual::new();
        let glass = Glass::new(&gfx, (1920.0, 1080.0)).expect("glass");
        glass.style(&style, &pal).expect("apply style");
        glass.show().expect("show");
        glass.move_to(Shape { rect: rect(800.0, 1010.0, 260.0, 48.0), radius: 22.0 }, None).expect("move");

        let layer = gfx.layer().expect("layer");
        layer
            .paint(260.0, 48.0, 1.0, |p| {
                p.fill(rect(24.0, 10.0, 212.0, 28.0), 8.0, smooth_shapes::color::rgb(0xff1a33));
                p.text(
                    "Smooth Glass 12:45",
                    rect(24.0, 10.0, 212.0, 28.0),
                    crate::painter::TextStyle {
                        size: 14.0,
                        weight: 600,
                        align: crate::painter::Align::Center,
                        color: Color::WHITE,
                        wrap: false,
                    },
                );
            })
            .expect("paint");
        glass.content.add_top(&layer.visual);
        root.add_top(&glass.root);

        let now = Instant::now();
        let bounds = visible_bounds(&root, 1920, 1080, now).expect("bounds");
        assert!(bounds.2 < 400 && bounds.3 < 160, "expected compact bounds, got {bounds:?}");

        let wall_px = vec![30u8; 64 * 64 * 4];
        let wall = Bitmap::new(64, 64, wall_px);
        let bgra = composite_region_bgra(&root, 1920, 1080, bounds, Some(&wall), &[], now);
        assert_eq!(bgra.len(), (bounds.2 * bounds.3 * 4) as usize);

        // Save RGBA snapshot for visual verification.
        let mut rgba = bgra.clone();
        effect::swap_rb(&mut rgba);
        if let Some(size) = tiny_skia::IntSize::from_wh(bounds.2, bounds.3) {
            if let Some(pm) = Pixmap::from_vec(rgba, size) {
                let _ = pm.save_png("/tmp/smooth_scene_test.png");
            }
        }

        // Inside the painted red bar (away from centered text), R channel (index 2 in BGRA) must dominate.
        let lx = (840 - bounds.0) as usize;
        let ly = (1034 - bounds.1) as usize;
        let i = (ly * bounds.2 as usize + lx) * 4;
        let (b, g, r, a) = (bgra[i], bgra[i + 1], bgra[i + 2], bgra[i + 3]);
        assert!(a > 200 && r > 180 && r > g + 80 && r > b + 80, "clipped content missing! pixel=({b},{g},{r},{a})");
    }

    #[test]
    fn dirty_region_perf_is_fast() {
        let gfx = Gfx::new().expect("gfx");
        let pal = Palette::new(true, smooth_shapes::color::rgb(0x3584e4), 1.0);
        let style = GlassStyle::new(&gfx, Backdrop::Wallpaper, 1.0, (1.0, 1.0), (0.0, 1.0)).expect("style");
        let root = Visual::new();
        let mut x = 360.0f32;
        for i in 0..8 {
            let w = if i == 4 { 260.0 } else { 110.0 };
            let glass = Glass::new(&gfx, (1920.0, 1080.0)).expect("glass");
            glass.style(&style, &pal).expect("style");
            glass.show().expect("show");
            glass.move_to(Shape { rect: rect(x, 1010.0, w, 48.0), radius: 22.0 }, None).expect("move");
            let layer = gfx.layer().expect("layer");
            layer
                .paint(w, 48.0, 1.0, |p| {
                    p.fill(rect(12.0, 12.0, w - 24.0, 24.0), 6.0, Color::WHITE.alpha(0.3));
                })
                .expect("paint");
            glass.content.add_top(&layer.visual);
            root.add_top(&glass.root);
            x += w + 10.0;
        }
        let mut wall_px = vec![0u8; 320 * 180 * 4];
        for px in wall_px.chunks_exact_mut(4) {
            px.copy_from_slice(&[80, 50, 30, 255]);
        }
        let wall = Bitmap::new(320, 180, wall_px);
        let now = Instant::now();
        let bounds = visible_bounds(&root, 1920, 1080, now).expect("bounds");
        let t_cold = Instant::now();
        let cold_out = composite_region_bgra(&root, 1920, 1080, bounds, Some(&wall), &[], now);
        assert!(!cold_out.is_empty());
        let cold_ms = t_cold.elapsed().as_secs_f64() * 1000.0;

        let t0 = Instant::now();
        for _ in 0..20 {
            let out = composite_region_bgra(&root, 1920, 1080, bounds, Some(&wall), &[], now);
            assert!(!out.is_empty());
        }
        let warm_ms = t0.elapsed().as_secs_f64() * 1000.0 / 20.0;
        eprintln!("8-island bar bounds={bounds:?} cold={cold_ms:.2} ms warm_avg={warm_ms:.2} ms");
        #[cfg(not(debug_assertions))]
        assert!(warm_ms < 5.0, "expected warm avg < 5.0 ms in release, got {warm_ms:.2} ms");
    }

    #[test]
    fn delayed_spring_waits_then_springs_smoothly() {
        let v = Visual::new();
        let t0 = Instant::now();
        let delay = Duration::from_millis(60);
        v.spring_after(Prop::OffsetY, Some(40.0), 0.0, Some(Spring::new(28.0, 0.72)), delay, t0);
        // Still waiting before delay elapses.
        tick_tree(&v, t0 + Duration::from_millis(30));
        assert!(has_active(&v, t0 + Duration::from_millis(30)));
        assert!((v.get_val(Prop::OffsetY, t0 + Duration::from_millis(30)) - 40.0).abs() < 0.01);
        // After delay elapses, analytical spring starts moving toward 0.0.
        tick_tree(&v, t0 + Duration::from_millis(100));
        assert!(has_active(&v, t0 + Duration::from_millis(100)));
        let mid = v.get_val(Prop::OffsetY, t0 + Duration::from_millis(140));
        assert!(mid < 35.0, "expected spring to move from 40.0, got {mid}");
        // Settles cleanly at target.
        let end = v.get_val(Prop::OffsetY, t0 + Duration::from_secs(2));
        assert!(end.abs() < 0.1, "expected settled near 0, got {end}");
    }

    #[test]
    fn soft_edge_fade_attenuates_top_and_bottom() {
        let mut pm = Pixmap::new(10, 40).unwrap();
        pm.fill(tiny_skia::Color::WHITE);
        let mut mut_pm = pm.as_mut();
        apply_edge_fade_inplace(&mut mut_pm, 10.0, 10.0);
        let d = pm.data();
        let alpha_at = |y: usize| d[(y * 10 + 5) * 4 + 3];
        assert!(alpha_at(0) < 40, "top edge should be faded, got {}", alpha_at(0));
        assert_eq!(alpha_at(20), 255, "middle should stay opaque");
        assert!(alpha_at(39) < 40, "bottom edge should be faded, got {}", alpha_at(39));
    }

    #[test]
    fn hover_lift_keeps_soft_blurred_shadow_without_hard_border() {
        let gfx = Gfx::new().expect("gfx");
        let pal = Palette::new(false, smooth_shapes::color::rgb(0x3584e4), 0.5);
        let style = GlassStyle::new(&gfx, Backdrop::Live, 1.0, (0.55, 1.0), (0.0, 1.0)).expect("style");
        let root = Visual::new();
        let pill = Glass::new(&gfx, (1920.0, 1080.0)).expect("pill");
        pill.style(&style, &pal).expect("style");
        pill.show().expect("show");
        pill.move_to(Shape { rect: rect(400.0, 1000.0, 160.0, 48.0), radius: 22.0 }, None).expect("move");
        root.add_top(&pill.root);

        let wall = Bitmap::new(64, 64, vec![240u8; 64 * 64 * 4]);
        pill.lift((0.0, -3.0), Some(Spring::new(28.0, 0.85))).expect("lift");
        let t_mid = Instant::now() + Duration::from_millis(25);
        let region = (370, 970, 220, 108);
        let bgra = composite_region_bgra(&root, 1920, 1080, region, Some(&wall), &[], t_mid);
        // Sample alpha moving outward above the top center of the pill: a soft Gaussian shadow
        // decays monotonically rather than having a sharp flat step to 0 at 10px.
        let lx = (480 - region.0) as usize;
        let a_near = bgra[((996 - region.1) as usize * region.2 as usize + lx) * 4 + 3];
        let a_mid = bgra[((990 - region.1) as usize * region.2 as usize + lx) * 4 + 3];
        let a_far = bgra[((984 - region.1) as usize * region.2 as usize + lx) * 4 + 3];
        assert!(a_near >= a_mid && a_mid >= a_far, "expected smooth shadow falloff, got near={a_near} mid={a_mid} far={a_far}");
        assert!(a_mid < 26, "outer hover shadow must stay soft, got alpha={a_mid}");
    }

    #[test]
    fn pop_in_backdrop_stays_screen_locked_without_jumping() {
        let gfx = Gfx::new().expect("gfx");
        let pal = Palette::new(false, smooth_shapes::color::rgb(0x3584e4), 0.5);
        let style = GlassStyle::new(&gfx, Backdrop::Live, 1.0, (1.0, 1.0), (0.0, 1.0)).expect("style");
        let root = Visual::new();
        let panel = Glass::new(&gfx, (1920.0, 1080.0)).expect("panel");
        panel.style(&style, &pal).expect("style");
        panel.set_anchor(0.5, 1.0).expect("anchor");
        panel.show().expect("show");
        panel.move_to(Shape { rect: rect(520.0, 320.0, 640.0, 620.0), radius: 22.0 }, None).expect("move");
        root.add_top(&panel.root);

        // Backdrop with a bright pink horizontal stripe strictly at screen Y = 720..760 (quarter-res Y = 180..190).
        let (ww, wh) = (480u32, 270u32);
        let mut wall_px = vec![0u8; (ww * wh * 4) as usize];
        for y in 0..wh {
            let px = if (180..190).contains(&y) {
                [220u8, 80, 255, 255] // BGRA pink
            } else {
                [40u8, 40, 40, 255] // BGRA dark gray
            };
            for x in 0..ww {
                let i = ((y * ww + x) * 4) as usize;
                wall_px[i..i + 4].copy_from_slice(&px);
            }
        }
        let wall = Bitmap::new(ww, wh, wall_px);

        panel.pop_in((0.5, 1.0), Duration::from_millis(200)).expect("pop_in");
        let t0 = Instant::now();
        let region = (500, 300, 680, 660);
        let mid_bgra = composite_region_bgra(&root, 1920, 1080, region, Some(&wall), &[], t0 + Duration::from_millis(40));
        let end_bgra = composite_region_bgra(&root, 1920, 1080, region, Some(&wall), &[], t0 + Duration::from_secs(2));

        // Find the screen Y with maximum pinkness (R + B - 2*G) along column x = 840 in both frames.
        let peak_y = |buf: &[u8]| -> i32 {
            let lx = (840 - region.0) as usize;
            let mut best_y = 0i32;
            let mut best_score = i32::MIN;
            for ly in 100..600usize {
                let i = (ly * region.2 as usize + lx) * 4;
                let score = buf[i] as i32 + buf[i + 2] as i32 - 2 * buf[i + 1] as i32;
                if score > best_score {
                    best_score = score;
                    best_y = region.1 + ly as i32;
                }
            }
            best_y
        };
        let y_mid = peak_y(&mid_bgra);
        let y_end = peak_y(&end_bgra);
        assert!(
            (y_mid - y_end).abs() <= 3,
            "backdrop jumped vertically between pop_in (y={y_mid}) and settled (y={y_end})!"
        );
    }

    #[test]
    fn clip_rounded_rect_clips_corners_and_preserves_interior() {
        let mut pm = Pixmap::new(120, 48).unwrap();
        pm.fill(tiny_skia::Color::WHITE);
        let mut mut_pm = pm.as_mut();
        clip_rounded_rect_inplace(&mut mut_pm, 0.0, 0.0, 120.0, 48.0, 22.0);
        let d = pm.data();
        let a = |x: usize, y: usize| d[(y * 120 + x) * 4 + 3];
        // Extreme outer corners must be fully transparent.
        assert_eq!(a(0, 0), 0);
        assert_eq!(a(119, 0), 0);
        assert_eq!(a(0, 47), 0);
        assert_eq!(a(119, 47), 0);
        // Interior and straight edges must stay opaque.
        assert_eq!(a(60, 24), 255);
        assert_eq!(a(60, 0), 255);
        assert_eq!(a(0, 24), 255);
        // Corner arc boundary (~22px from (22, 22)) must be smoothly anti-aliased.
        let arc_a = a(6, 6);
        assert!(arc_a > 0 && arc_a < 255, "expected AA corner alpha at (6,6), got {arc_a}");
    }

    #[test]
    fn animated_dock_and_panel_perf_is_fast() {
        let gfx = Gfx::new().expect("gfx");
        let pal = Palette::new(true, smooth_shapes::color::rgb(0x3584e4), 1.0);
        let style = GlassStyle::new(&gfx, Backdrop::Wallpaper, 1.0, (1.0, 1.0), (0.0, 1.0)).expect("style");
        let mut wall_px = vec![0u8; 480 * 270 * 4];
        for px in wall_px.chunks_exact_mut(4) {
            px.copy_from_slice(&[90, 60, 40, 255]);
        }
        let wall = Bitmap::new(480, 270, wall_px);

        // 1) 8-island dock reveal (Carrier::enter) mid-flight benchmark
        let dock_root = Visual::new();
        let mut carriers = vec![];
        let mut x = 360.0f32;
        for i in 0..8 {
            let w = if i == 4 { 260.0 } else { 110.0 };
            let glass = Glass::new(&gfx, (1920.0, 1080.0)).expect("glass");
            glass.style(&style, &pal).expect("style");
            glass.set_anchor(0.5, 1.0).expect("anchor");
            glass.show().expect("show");
            glass.move_to(Shape { rect: rect(x, 1010.0, w, 48.0), radius: 22.0 }, None).expect("move");
            let layer = gfx.layer().expect("layer");
            layer
                .paint(w, 48.0, 1.0, |p| {
                    p.fill(rect(12.0, 12.0, w - 24.0, 24.0), 6.0, Color::WHITE.alpha(0.3));
                })
                .expect("paint");
            glass.content.add_top(&layer.visual);
            let carrier = crate::play::Carrier::new(&gfx, &glass).expect("carrier");
            dock_root.add_top(&carrier.visual);
            carriers.push(carrier);
            x += w + 10.0;
        }
        // Warm cache at rest
        let t_rest = Instant::now();
        let rest_bounds = visible_bounds(&dock_root, 1920, 1080, t_rest).expect("bounds");
        composite_region_rgba_with(&dock_root, 1920, 1080, rest_bounds, Some(&wall), &[], t_rest, |rgba| {
            assert!(!rgba.is_empty());
        });
        // Trigger Carrier::enter reveal wave from bottom
        for c in &carriers {
            c.stow().expect("stow");
            c.enter(
                crate::play::Away { x: 0.0, y: 76.0, scale: 0.66 },
                Some(Spring::new(22.0, 0.72)),
                Duration::ZERO,
                Duration::from_millis(120),
            )
            .expect("enter");
        }
        let t_anim_start = Instant::now();
        let mut frames = 0usize;
        let t_bench = Instant::now();
        for f in 1..=20 {
            let sample_t = t_anim_start + Duration::from_millis(f * 12);
            if let Some(b) = visible_bounds(&dock_root, 1920, 1080, sample_t) {
                composite_region_rgba_with(&dock_root, 1920, 1080, b, Some(&wall), &[], sample_t, |rgba| {
                    assert!(!rgba.is_empty());
                });
                frames += 1;
            }
        }
        let dock_anim_ms = t_bench.elapsed().as_secs_f64() * 1000.0 / frames.max(1) as f64;

        // 2) Large Settings-sized panel (874 × 644): cold first bake + pop_in frames + shape morph frames
        let panel_root = Visual::new();
        let panel = Glass::new(&gfx, (1920.0, 1080.0)).expect("panel");
        panel.style(&style, &pal).expect("style");
        panel.show().expect("show");
        panel.move_to(Shape { rect: rect(520.0, 210.0, 874.0, 644.0), radius: 20.0 }, None).expect("move");
        let player = gfx.layer().expect("layer");
        // Simulate realistic Settings/Home panel UI layer (sidebar + card rows, ~35% filled)
        player
            .paint(874.0, 644.0, 1.0, |p| {
                p.fill(rect(16.0, 16.0, 200.0, 612.0), 12.0, Color::WHITE.alpha(0.06));
                for row in 0..7 {
                    p.fill(rect(236.0, 60.0 + row as f32 * 76.0, 614.0, 56.0), 12.0, Color::WHITE.alpha(0.08));
                }
            })
            .expect("paint");
        panel.content.add_top(&player.visual);
        panel_root.add_top(&panel.root);

        panel.pop_in((0.5, 0.5), Duration::from_millis(180)).expect("pop_in");
        let t_pop = Instant::now();
        let b0 = visible_bounds(&panel_root, 1920, 1080, t_pop + Duration::from_millis(16)).expect("b0");
        let t_cold = Instant::now();
        composite_region_rgba_with(&panel_root, 1920, 1080, b0, Some(&wall), &[], t_pop + Duration::from_millis(16), |rgba| {
            assert!(!rgba.is_empty());
        });
        let panel_cold_ms = t_cold.elapsed().as_secs_f64() * 1000.0;

        let t_pop_bench = Instant::now();
        for f in 2..=16 {
            let st = t_pop + Duration::from_millis(f * 16);
            let b = visible_bounds(&panel_root, 1920, 1080, st).expect("b");
            composite_region_rgba_with(&panel_root, 1920, 1080, b, Some(&wall), &[], st, |rgba| {
                assert!(!rgba.is_empty());
            });
        }
        let panel_pop_ms = t_pop_bench.elapsed().as_secs_f64() * 1000.0 / 15.0;

        // Shape morph (Pill -> Home 874 × 644)
        panel.move_to(Shape { rect: rect(780.0, 1010.0, 260.0, 48.0), radius: 22.0 }, None).expect("pill");
        panel
            .move_to(Shape { rect: rect(520.0, 380.0, 874.0, 620.0), radius: 22.0 }, Some(Spring::new(22.0, 0.76)))
            .expect("morph");
        let t_morph = Instant::now();
        let t_morph_bench = Instant::now();
        for f in 1..=15 {
            let st = t_morph + Duration::from_millis(f * 16);
            let b = visible_bounds(&panel_root, 1920, 1080, st).expect("bm");
            composite_region_rgba_with(&panel_root, 1920, 1080, b, Some(&wall), &[], st, |rgba| {
                assert!(!rgba.is_empty());
            });
        }
        let panel_morph_ms = t_morph_bench.elapsed().as_secs_f64() * 1000.0 / 15.0;

        eprintln!(
            "perf: dock_reveal={dock_anim_ms:.2} ms | panel_cold={panel_cold_ms:.2} ms | panel_pop_in={panel_pop_ms:.2} ms | panel_morph={panel_morph_ms:.2} ms"
        );
        #[cfg(not(debug_assertions))]
        {
            assert!(dock_anim_ms < 4.0, "expected dock reveal < 4.0 ms, got {dock_anim_ms:.2} ms");
            assert!(panel_pop_ms < 8.0, "expected 874x644 pop_in < 8.0 ms, got {panel_pop_ms:.2} ms");
            assert!(panel_morph_ms < 8.0, "expected 874x644 morph < 8.0 ms, got {panel_morph_ms:.2} ms");
        }
    }

    #[test]
    fn lens_springs_smoothly_when_active() {
        let gfx = Gfx::new().expect("gfx");
        let lens = crate::parts::Lens::new(&gfx).expect("lens");
        lens.follow(100.0).expect("follow");
        lens.strength(1.0, Duration::from_millis(120)).expect("strength");
        let t_later = Instant::now() + Duration::from_millis(80);
        {
            let s = lens.state.borrow();
            assert!(s.strength.value(t_later) > 0.4);
        }
        lens.follow(300.0).expect("follow2");
        let now = Instant::now();
        let s = lens.state.borrow();
        // Because strength is active, x smoothly springs rather than jumping instantly to 300.
        assert!(s.x.value(now) < 280.0 || !s.x.settled(now));
    }
}
