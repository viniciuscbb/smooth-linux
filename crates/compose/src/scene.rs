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
    FillRule, FilterQuality, GradientStop, Paint, PathBuilder, Pixmap, PixmapPaint, Point,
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
        rim: Color,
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
    rim: [u8; 4],
    shadow_a: u8,
    shadow_r: u16,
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

thread_local! {
    static MASK_CACHE: RefCell<Vec<((u32, u32, u32), Rc<tiny_skia::Mask>)>> = const { RefCell::new(Vec::new()) };
}

fn cached_rounded_mask(w: u32, h: u32, rad: f32) -> Option<Rc<tiny_skia::Mask>> {
    if w == 0 || h == 0 {
        return None;
    }
    let key = (w, h, (rad.max(0.0) * 10.0).round() as u32);
    if let Some(hit) = MASK_CACHE.with_borrow(|cache| cache.iter().find(|(k, _)| *k == key).map(|(_, m)| Rc::clone(m))) {
        return Some(hit);
    }
    let mut mask = tiny_skia::Mask::new(w, h)?;
    if let Some(path) = icons::rounded_rect(0.0, 0.0, w as f32, h as f32, rad.max(0.0)) {
        mask.fill_path(&path, FillRule::Winding, true, Transform::identity());
    }
    let rc = Rc::new(mask);
    MASK_CACHE.with_borrow_mut(|cache| {
        if cache.len() >= 32 {
            cache.remove(0);
        }
        cache.push((key, Rc::clone(&rc)));
    });
    Some(rc)
}

#[derive(Clone, Copy)]
pub struct DelayedSpring {
    pub prop: Prop,
    pub to: f32,
    pub spring: Spring,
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
    pub center: Option<(f32, f32)>,
    pub visible: bool,
    pub clip: ClipMode,
    pub content: NodeContent,
    pub children: Vec<Visual>,
    pub kf: Vec<KeyframeAnim>,
    pub delayed: Vec<DelayedSpring>,
    pub fade_top: f32,
    pub fade_bottom: f32,
    /// Optional lens magnification binding: `(lens_state, reach, max_scale)`.
    pub lens: Option<(Rc<RefCell<LensState>>, f32, f32)>,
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
            center: None,
            visible: true,
            clip: ClipMode::None,
            content: NodeContent::Empty,
            children: vec![],
            kf: vec![],
            delayed: vec![],
            fade_top: 0.0,
            fade_bottom: 0.0,
            lens: None,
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
    pub fn remove(&self, child: &Visual) {
        self.0.borrow_mut().children.retain(|c| !Rc::ptr_eq(&c.0, &child.0));
    }
    pub fn spring_to(&self, prop: Prop, target: f32, spring: Option<Spring>, now: Instant) {
        let mut n = self.0.borrow_mut();
        n.kf.retain(|k| k.prop != prop);
        n.delayed.retain(|d| d.prop != prop);
        let a = prop_mut(&mut n, prop);
        a.go(now, target, spring);
    }
    pub fn spring_after(&self, prop: Prop, from: Option<f32>, target: f32, spring: Option<Spring>, delay: Duration, now: Instant) {
        let mut n = self.0.borrow_mut();
        n.kf.retain(|k| k.prop != prop);
        n.delayed.retain(|d| d.prop != prop);
        if let Some(f) = from {
            prop_mut(&mut n, prop).set(f);
        }
        match (spring, delay.is_zero()) {
            (Some(sp), false) => {
                n.delayed.push(DelayedSpring { prop, to: target, spring: sp, start_at: now + delay });
            }
            (sp, _) => {
                prop_mut(&mut n, prop).go(now, target, sp);
            }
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
    if let NodeContent::Wave { levels, .. } = &n.content {
        if levels.iter().any(|l| !l.settled(now)) {
            return true;
        }
    }
    if let Some((ls, _, _)) = &n.lens {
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
            prop_mut(&mut n, d.prop).go(d.start_at, d.to, Some(d.spring));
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
    let kids = n.children.clone();
    drop(n);
    for c in kids {
        tick_tree(&c, now);
    }
}

#[derive(Clone, Copy)]
struct RenderCtx {
    screen_w: f32,
    screen_h: f32,
    ox: f32,
    oy: f32,
    wall_id: u64,
}

/// Multiply premultiplied RGBA pixels of `pm` in place by `mask` alpha (same dimensions).
fn apply_mask_inplace(pm: &mut Pixmap, mask: &tiny_skia::Mask) {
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

/// Compute the tight screen-space bounding box `(x, y, w, h)` of all visible non-empty nodes
/// in `root` (including glass drop-shadow reach), clamped to `[0, screen_w] × [0, screen_h]`.
pub fn visible_bounds(root: &Visual, screen_w: u32, screen_h: u32, now: Instant) -> Option<(i32, i32, u32, u32)> {
    let mut acc: Option<(f32, f32, f32, f32)> = None;
    walk_bounds(root, now, Transform::identity(), 1.0, &mut acc);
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

fn node_transform(n: &Node, now: Instant, parent_tf: Transform) -> (Transform, f32, f32, f32) {
    let x = node_val(n, Prop::OffsetX, n.x.value(now), now);
    let y = node_val(n, Prop::OffsetY, n.y.value(now), now);
    let w = node_val(n, Prop::Width, n.w.value(now), now);
    let h = node_val(n, Prop::Height, n.h.value(now), now);
    let mut sx = node_val(n, Prop::ScaleX, n.scale_x.value(now), now);
    let mut sy = node_val(n, Prop::ScaleY, n.scale_y.value(now), now);
    let rot = node_val(n, Prop::Rotation, n.rotation.value(now), now);
    let radius = node_val(n, Prop::Radius, n.radius.value(now), now);

    // Dock pointer lens magnification (smooth spring-tracked X & strength)
    if let Some((ls, reach, max_k)) = &n.lens {
        let s = ls.borrow();
        let strength = s.strength.value(now);
        if strength > 0.005 {
            let cx = x + w * 0.5;
            let d = (s.x.value(now) - cx).abs();
            if d < *reach {
                let u = (1.0 - d / *reach).clamp(0.0, 1.0);
                let curve = u * u * (3.0 - 2.0 * u);
                let k = 1.0 + (*max_k - 1.0) * curve * strength;
                sx *= k;
                sy *= k;
            }
        }
    }

    let (cx, cy) = n.center.unwrap_or((n.anchor.0 * w, n.anchor.1 * h));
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

fn walk_bounds(v: &Visual, now: Instant, parent_tf: Transform, parent_op: f32, acc: &mut Option<(f32, f32, f32, f32)>) {
    let n = v.0.borrow();
    if !n.visible {
        return;
    }
    let op = (node_val(&n, Prop::Opacity, n.opacity.value(now), now) * parent_op).clamp(0.0, 1.0);
    if op <= 0.002 {
        return;
    }
    let (tf, w, h, _) = node_transform(&n, now, parent_tf);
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
    let kids = n.children.clone();
    drop(n);
    for c in &kids {
        walk_bounds(c, now, tf, op, acc);
    }
}

thread_local! {
    static COMPOSITE_BUF: RefCell<Option<Pixmap>> = const { RefCell::new(None) };
    static SCRATCH_POOL: RefCell<Vec<Pixmap>> = const { RefCell::new(Vec::new()) };
}

fn take_scratch(w: u32, h: u32) -> Option<Pixmap> {
    let hit = SCRATCH_POOL.with_borrow_mut(|pool| {
        pool.iter().position(|p| p.width() == w && p.height() == h).map(|i| pool.swap_remove(i))
    });
    if let Some(mut pm) = hit {
        pm.fill(tiny_skia::Color::TRANSPARENT);
        return Some(pm);
    }
    Pixmap::new(w, h)
}

fn return_scratch(pm: Pixmap) {
    SCRATCH_POOL.with_borrow_mut(|pool| {
        if pool.len() < 8 {
            pool.push(pm);
        }
    });
}

/// Apply smoothstep top and bottom alpha fade ramps to a premultiplied RGBA `Pixmap` in place.
fn apply_edge_fade_inplace(pm: &mut Pixmap, fade_top: f32, fade_bottom: f32) {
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
    let ctx = RenderCtx {
        screen_w: target.width() as f32,
        screen_h: target.height() as f32,
        ox: 0.0,
        oy: 0.0,
        wall_id: bg_wall.map_or(0, |p| p.data().as_ptr() as u64),
    };
    render_node(root, target, bg_wall, now, Transform::identity(), 1.0, ctx, false);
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
    let (rx, ry, rw, rh) = region;
    let rw = rw.max(1);
    let rh = rh.max(1);
    let mut pm = COMPOSITE_BUF
        .with_borrow_mut(|slot| {
            if slot.as_ref().is_some_and(|p| p.width() == rw && p.height() == rh) {
                slot.take()
            } else {
                None
            }
        })
        .unwrap_or_else(|| Pixmap::new(rw, rh).unwrap_or_else(|| Pixmap::new(1, 1).unwrap()));
    if pm.width() != rw || pm.height() != rh {
        return vec![];
    }
    pm.fill(tiny_skia::Color::TRANSPARENT);
    tick_tree(root, now);
    let wall_pm = bg_wall.and_then(|b| b.pixmap());
    let ctx = RenderCtx {
        screen_w: screen_w.max(1) as f32,
        screen_h: screen_h.max(1) as f32,
        ox: rx as f32,
        oy: ry as f32,
        wall_id: bg_wall.map_or(0, |b| b.id),
    };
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
                if let Some(mut tmp) = take_scratch(cw, ch) {
                    let tf = Transform::from_row(sx, 0.0, 0.0, sy, lx - bx0 as f32, ly - by0 as f32);
                    tmp.draw_pixmap(0, 0, src.as_ref().as_ref(), &paint, tf, None);
                    if let Some(mask) = cached_rounded_mask(cw, ch, *radius) {
                        apply_mask_inplace(&mut tmp, &mask);
                    }
                    pm.draw_pixmap(bx0, by0, tmp.as_ref(), &PixmapPaint::default(), Transform::identity(), None);
                    return_scratch(tmp);
                    continue;
                }
            }
        }
        let tf = Transform::from_row(sx, 0.0, 0.0, sy, lx, ly);
        pm.draw_pixmap(0, 0, src.as_ref().as_ref(), &paint, tf, None);
    }
    let mut out = pm.data().to_vec();
    effect::swap_rb(&mut out);
    COMPOSITE_BUF.with_borrow_mut(|slot| *slot = Some(pm));
    out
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

fn node_val(n: &Node, prop: Prop, base: f32, now: Instant) -> f32 {
    for k in &n.kf {
        if k.prop == prop {
            return k.sample(now).0;
        }
    }
    base
}

fn render_node(v: &Visual, target: &mut Pixmap, bg_wall: Option<&Pixmap>, now: Instant, parent_tf: Transform, parent_op: f32, ctx: RenderCtx, parent_animating: bool) {
    let n = v.0.borrow();
    if !n.visible {
        return;
    }
    let op = (node_val(&n, Prop::Opacity, n.opacity.value(now), now) * parent_op).clamp(0.0, 1.0);
    if op <= 0.002 {
        return;
    }
    let node_animating = parent_animating
        || !n.x.settled(now)
        || !n.y.settled(now)
        || !n.w.settled(now)
        || !n.h.settled(now)
        || !n.scale_x.settled(now)
        || !n.scale_y.settled(now)
        || !n.radius.settled(now);
    let (tf, w, h, radius) = node_transform(&n, now, parent_tf);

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
                let mut paint = PixmapPaint { opacity: op, quality: FilterQuality::Bilinear, ..Default::default() };
                if w > 0.0 && h > 0.0 && ((w - pm.width() as f32).abs() > 1.0 || (h - pm.height() as f32).abs() > 1.0) {
                    let ltf = tf.pre_scale(w / pm.width() as f32, h / pm.height() as f32);
                    paint.quality = FilterQuality::Bilinear;
                    target.draw_pixmap(0, 0, pm.as_ref(), &paint, ltf, None);
                } else {
                    target.draw_pixmap(0, 0, pm.as_ref(), &paint, tf, None);
                }
            }
        }
        NodeContent::Bitmap(bmp) => {
            if let Some(pm) = bmp.pixmap() {
                let paint = PixmapPaint { opacity: op, quality: FilterQuality::Bilinear, ..Default::default() };
                let ltf = if w > 0.0 && h > 0.0 {
                    tf.pre_scale(w / pm.width().max(1) as f32, h / pm.height().max(1) as f32)
                } else {
                    tf
                };
                target.draw_pixmap(0, 0, pm.as_ref().as_ref(), &paint, ltf, None);
            }
        }
        NodeContent::Glass { shadow_alpha, shadow_reach, tint_top, tint_bot, rim, over_blur, blur_sigma, solid, radius: rr } => {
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
                        rim: q_col(*rim),
                        shadow_a: (shadow_alpha.clamp(0.0, 1.0) * 255.0).round() as u8,
                        shadow_r: shadow_reach.max(0.0).round() as u16,
                    };
                    let mut cache_slot = n.glass_cache.borrow_mut();
                    let needs_bake = cache_slot.as_ref().is_none_or(|c| c.key != key);
                    if needs_bake && node_animating {
                        // Fast 60 FPS morph path: soft 3-pass shadow + nearest wallpaper + tint + sheen + rim,
                        // avoiding expensive per-frame Gaussian shadow blur while sliding/resizing.
                        drop(cache_slot);
                        if has_shadow {
                            for i in 0..3 {
                                let t = (i + 1) as f32 / 3.0;
                                let spread = *shadow_reach * t * 0.45;
                                let dy = *shadow_reach * t * 0.22;
                                let a = *shadow_alpha * op * (1.0 - t * 0.65) * 0.40;
                                if let Some(sp) = icons::rounded_rect(-spread, -spread + dy, w + spread * 2.0, h + spread * 2.0, rad + spread * 0.7) {
                                    let mut paint = Paint::default();
                                    paint.set_color(sk_col(Color::BLACK.alpha(a)));
                                    paint.anti_alias = true;
                                    target.fill_path(&sp, &paint, FillRule::Winding, tf, None);
                                }
                            }
                        }
                        if let Some(path) = icons::rounded_rect(0.0, 0.0, w, h, rad) {
                            if let Some(wall) = bg_wall.filter(|_| !*solid) {
                                let bx0 = tf.tx.floor().max(0.0) as i32;
                                let by0 = tf.ty.floor().max(0.0) as i32;
                                let bx1 = (tf.tx + w * tf.sx).ceil().min(target.width() as f32) as i32;
                                let by1 = (tf.ty + h * tf.sy).ceil().min(target.height() as f32) as i32;
                                let cw = (bx1 - bx0).max(0) as u32;
                                let ch = (by1 - by0).max(0) as u32;
                                if cw > 0 && ch > 0 {
                                    if let Some(mut wtmp) = take_scratch(cw, ch) {
                                        let paint = PixmapPaint { opacity: op, quality: FilterQuality::Bilinear, ..Default::default() };
                                        let sx = ctx.screen_w / wall.width().max(1) as f32;
                                        let sy = ctx.screen_h / wall.height().max(1) as f32;
                                        let wtf = Transform::from_row(sx, 0.0, 0.0, sy, -(ctx.ox + bx0 as f32), -(ctx.oy + by0 as f32));
                                        wtmp.draw_pixmap(0, 0, wall.as_ref(), &paint, wtf, None);
                                        if let Some(mut mask) = tiny_skia::Mask::new(cw, ch) {
                                            mask.fill_path(&path, FillRule::Winding, true, tf.post_translate(-bx0 as f32, -by0 as f32));
                                            apply_mask_inplace(&mut wtmp, &mask);
                                        }
                                        target.draw_pixmap(bx0, by0, wtmp.as_ref(), &PixmapPaint::default(), Transform::identity(), None);
                                        return_scratch(wtmp);
                                    }
                                }
                            }
                            let mut paint = Paint::default();
                            paint.anti_alias = true;
                            let gstops = vec![
                                GradientStop::new(0.0, sk_col(tint_top.alpha(tint_top.a * op))),
                                GradientStop::new(1.0, sk_col(tint_bot.alpha(tint_bot.a * op))),
                            ];
                            if let Some(shader) = tiny_skia::LinearGradient::new(Point::from_xy(0.0, 0.0), Point::from_xy(0.0, h), gstops, SpreadMode::Pad, Transform::identity()) {
                                paint.shader = shader;
                            } else {
                                paint.set_color(sk_col(tint_top.alpha(tint_top.a * op)));
                            }
                            target.fill_path(&path, &paint, FillRule::Winding, tf, None);
                            if !*solid {
                                let sheen_stops = vec![
                                    GradientStop::new(0.0, sk_col(Color::WHITE.alpha(0.11 * op))),
                                    GradientStop::new(0.32, sk_col(Color::WHITE.alpha(0.0))),
                                ];
                                if let Some(shader) = tiny_skia::LinearGradient::new(Point::from_xy(0.0, 0.0), Point::from_xy(0.0, h), sheen_stops, SpreadMode::Pad, Transform::identity()) {
                                    let mut sp = Paint::default();
                                    sp.shader = shader;
                                    sp.anti_alias = true;
                                    target.fill_path(&path, &sp, FillRule::Winding, tf, None);
                                }
                            }
                            if rim.a > 0.005 {
                                if let Some(rp) = icons::rounded_rect(0.5, 0.5, (w - 1.0).max(0.0), (h - 1.0).max(0.0), (rad - 0.5).max(0.0)) {
                                    let mut rpaint = Paint::default();
                                    rpaint.set_color(sk_col(rim.alpha(rim.a * op)));
                                    rpaint.anti_alias = true;
                                    target.stroke_path(&rp, &rpaint, &Stroke { width: 1.0, ..Default::default() }, tf, None);
                                }
                            }
                        }
                    } else {
                        if needs_bake {
                            let cw = pw + (pad * 2) as u32;
                            let ch = ph + (pad * 2) as u32;
                            if let Some(mut cpm) = Pixmap::new(cw, ch) {
                                let pf = pad as f32;
                                // 1) Dual-layer studio drop shadow (wide ambient blur + tight contact shadow)
                                if has_shadow {
                                    let dy = *shadow_reach * 0.20;
                                    if let Some(sp) = icons::rounded_rect(pf, pf + dy, pw as f32, ph as f32, rad) {
                                        let mut paint = Paint::default();
                                        paint.set_color(sk_col(Color::BLACK.alpha(*shadow_alpha * 0.72)));
                                        paint.anti_alias = true;
                                        cpm.fill_path(&sp, &paint, FillRule::Winding, Transform::identity(), None);
                                        let sigma = (*shadow_reach * 0.34).clamp(3.0, 13.0);
                                        let cwu = cw as usize;
                                        let chu = ch as usize;
                                        effect::blur_region_inplace(cpm.data_mut(), cwu, chu, 0, 0, cwu, chu, sigma);
                                    }
                                    // Tight subtle contact shadow directly below glass edge
                                    if let Some(cp) = icons::rounded_rect(pf - 0.5, pf + 1.2, pw as f32 + 1.0, ph as f32 + 0.5, rad + 0.5) {
                                        let mut paint = Paint::default();
                                        paint.set_color(sk_col(Color::BLACK.alpha(*shadow_alpha * 0.22)));
                                        paint.anti_alias = true;
                                        cpm.fill_path(&cp, &paint, FillRule::Winding, Transform::identity(), None);
                                    }
                                }
                                if let Some(path) = icons::rounded_rect(0.0, 0.0, pw as f32, ph as f32, rad) {
                                    let body_tf = Transform::from_translate(pf, pf);
                                    // 2) Wallpaper backdrop (nearest sample — wall is already blurred)
                                    if let Some(wall) = bg_wall.filter(|_| !*solid) {
                                        if let Some(mut wtmp) = take_scratch(pw, ph) {
                                            let paint = PixmapPaint { opacity: 1.0, quality: FilterQuality::Bilinear, ..Default::default() };
                                            let sx = ctx.screen_w / wall.width().max(1) as f32;
                                            let sy = ctx.screen_h / wall.height().max(1) as f32;
                                            let wtf = Transform::from_row(sx, 0.0, 0.0, sy, -(sx_px as f32), -(sy_px as f32));
                                            wtmp.draw_pixmap(0, 0, wall.as_ref(), &paint, wtf, None);
                                            if let Some(mask) = cached_rounded_mask(pw, ph, rad) {
                                                apply_mask_inplace(&mut wtmp, &mask);
                                            }
                                            cpm.draw_pixmap(pad, pad, wtmp.as_ref(), &PixmapPaint::default(), Transform::identity(), None);
                                            return_scratch(wtmp);
                                        }
                                    }
                                    // 3) Tint vertical gradient fill (top → bottom)
                                    let mut paint = Paint::default();
                                    paint.anti_alias = true;
                                    let gstops = vec![
                                        GradientStop::new(0.0, sk_col(*tint_top)),
                                        GradientStop::new(1.0, sk_col(*tint_bot)),
                                    ];
                                    if let Some(shader) = tiny_skia::LinearGradient::new(
                                        Point::from_xy(0.0, 0.0),
                                        Point::from_xy(0.0, ph as f32),
                                        gstops,
                                        SpreadMode::Pad,
                                        Transform::identity(),
                                    ) {
                                        paint.shader = shader;
                                    } else {
                                        paint.set_color(sk_col(*tint_top));
                                    }
                                    cpm.fill_path(&path, &paint, FillRule::Winding, body_tf, None);
                                    // 4) Luminous specular top glass sheen
                                    if !*solid {
                                        let sheen_stops = vec![
                                            GradientStop::new(0.0, sk_col(Color::WHITE.alpha(0.12))),
                                            GradientStop::new(0.32, sk_col(Color::WHITE.alpha(0.0))),
                                        ];
                                        if let Some(shader) = tiny_skia::LinearGradient::new(
                                            Point::from_xy(0.0, 0.0),
                                            Point::from_xy(0.0, ph as f32),
                                            sheen_stops,
                                            SpreadMode::Pad,
                                            Transform::identity(),
                                        ) {
                                            let mut sp = Paint::default();
                                            sp.shader = shader;
                                            sp.anti_alias = true;
                                            cpm.fill_path(&path, &sp, FillRule::Winding, body_tf, None);
                                        }
                                    }
                                    // 5) 1px crisp rim border with subtle brighter top edge
                                    if rim.a > 0.005 {
                                        if let Some(rp) = icons::rounded_rect(0.5, 0.5, (pw as f32 - 1.0).max(0.0), (ph as f32 - 1.0).max(0.0), (rad - 0.5).max(0.0)) {
                                            let mut rpaint = Paint::default();
                                            let rim_stops = vec![
                                                GradientStop::new(0.0, sk_col(rim.alpha((rim.a * 1.45).min(0.65)))),
                                                GradientStop::new(0.35, sk_col(*rim)),
                                                GradientStop::new(1.0, sk_col(rim.alpha(rim.a * 0.8))),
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
                                                rpaint.set_color(sk_col(*rim));
                                            }
                                            rpaint.anti_alias = true;
                                            cpm.stroke_path(&rp, &rpaint, &Stroke { width: 1.0, ..Default::default() }, body_tf, None);
                                        }
                                    }
                                }
                                *cache_slot = Some(GlassCache { key, pad, pm: cpm });
                            }
                        }
                        if let Some(cached) = cache_slot.as_ref() {
                            let unscaled = (tf.sx - 1.0).abs() < 1e-3
                                && (tf.sy - 1.0).abs() < 1e-3
                                && tf.kx.abs() < 1e-4
                                && tf.ky.abs() < 1e-4;
                            if unscaled {
                                let paint = PixmapPaint { opacity: op, quality: FilterQuality::Nearest, ..Default::default() };
                                target.draw_pixmap(
                                    tf.tx.round() as i32 - cached.pad,
                                    tf.ty.round() as i32 - cached.pad,
                                    cached.pm.as_ref(),
                                    &paint,
                                    Transform::identity(),
                                    None,
                                );
                            } else {
                                let paint = PixmapPaint { opacity: op, quality: FilterQuality::Bilinear, ..Default::default() };
                                target.draw_pixmap(
                                    0,
                                    0,
                                    cached.pm.as_ref(),
                                    &paint,
                                    tf.pre_translate(-(cached.pad as f32), -(cached.pad as f32)),
                                    None,
                                );
                            }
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
                                    let mut snap = vec![0u8; rw * rh * 4];
                                    {
                                        let src = target.data();
                                        for yy in 0..rh {
                                            let s_off = ((py0 + yy) * tw + px0) * 4;
                                            let d_off = yy * rw * 4;
                                            snap[d_off..d_off + rw * 4].copy_from_slice(&src[s_off..s_off + rw * 4]);
                                        }
                                    }
                                    effect::blur_region_inplace(
                                        &mut snap,
                                        rw,
                                        rh,
                                        ux0 - px0,
                                        uy0 - py0,
                                        ux1 - px0,
                                        uy1 - py0,
                                        sigma,
                                    );
                                    if let Some(mut mask) = tiny_skia::Mask::new(cw, ch) {
                                        mask.fill_path(&path, FillRule::Winding, true, local_tf);
                                        let md = mask.data();
                                        let dst = target.data_mut();
                                        let cw_u = cw as usize;
                                        let off_x = ux0 - px0;
                                        let off_y = uy0 - py0;
                                        for yy in 0..(ch as usize) {
                                            for xx in 0..cw_u {
                                                let m = (md[yy * cw_u + xx] as f32 / 255.0) * op;
                                                if m <= 0.001 {
                                                    continue;
                                                }
                                                let s_idx = ((off_y + yy) * rw + (off_x + xx)) * 4;
                                                let d_idx = ((uy0 + yy) * tw + (ux0 + xx)) * 4;
                                                let inv = 1.0 - m;
                                                for c in 0..4 {
                                                    dst[d_idx + c] = (snap[s_idx + c] as f32 * m + dst[d_idx + c] as f32 * inv)
                                                        .round()
                                                        .clamp(0.0, 255.0) as u8;
                                                }
                                            }
                                        }
                                    }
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
                        if rim.a > 0.005 {
                            if let Some(rp) = icons::rounded_rect(0.5, 0.5, (w - 1.0).max(0.0), (h - 1.0).max(0.0), (rad - 0.5).max(0.0)) {
                                let mut rpaint = Paint::default();
                                rpaint.set_color(sk_col(rim.alpha(rim.a * op)));
                                rpaint.anti_alias = true;
                                target.stroke_path(&rp, &rpaint, &Stroke { width: 1.0, ..Default::default() }, tf, None);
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
    let kids = n.children.clone();
    let clip = n.clip;
    let fade_top = n.fade_top;
    let fade_bottom = n.fade_bottom;
    drop(n);

    match clip {
        ClipMode::None => {
            for c in &kids {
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
            let Some(mut tmp) = take_scratch(cw, ch) else { return };
            let local_tf = tf.post_translate(-bx0 as f32, -by0 as f32);
            let child_ctx = RenderCtx { ox: ctx.ox + bx0 as f32, oy: ctx.oy + by0 as f32, ..ctx };
            for c in &kids {
                render_node(c, &mut tmp, bg_wall, now, local_tf, op, child_ctx, node_animating);
            }
            if fade_top > 0.5 || fade_bottom > 0.5 {
                apply_edge_fade_inplace(&mut tmp, fade_top, fade_bottom);
            }
            if rad > 0.5 || tf.kx.abs() > 1e-4 || tf.ky.abs() > 1e-4 {
                let simple = (local_tf.sx - 1.0).abs() < 1e-3
                    && (local_tf.sy - 1.0).abs() < 1e-3
                    && local_tf.kx.abs() < 1e-4
                    && local_tf.ky.abs() < 1e-4
                    && local_tf.tx.abs() < 0.5
                    && local_tf.ty.abs() < 0.5
                    && (w - cw as f32).abs() < 1.0
                    && (h - ch as f32).abs() < 1.0;
                if simple {
                    if let Some(mask) = cached_rounded_mask(cw, ch, rad) {
                        apply_mask_inplace(&mut tmp, &mask);
                    }
                } else if let Some(mut mask) = tiny_skia::Mask::new(cw, ch) {
                    if let Some(path) = icons::rounded_rect(0.0, 0.0, w, h, rad) {
                        mask.fill_path(&path, FillRule::Winding, true, local_tf);
                    }
                    apply_mask_inplace(&mut tmp, &mask);
                }
            }
            target.draw_pixmap(bx0, by0, tmp.as_ref(), &PixmapPaint::default(), Transform::identity(), None);
            return_scratch(tmp);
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
    fn clipped_glass_content_is_visible() {
        let gfx = Gfx::new().expect("gfx");
        let pal = Palette::new(true, smooth_shapes::color::rgb(0x3584e4), 1.0);
        let style = GlassStyle::new(&gfx, Backdrop::Wallpaper, 1.0, 1.0).expect("style");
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
        let style = GlassStyle::new(&gfx, Backdrop::Wallpaper, 1.0, 1.0).expect("style");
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
        apply_edge_fade_inplace(&mut pm, 10.0, 10.0);
        let d = pm.data();
        let alpha_at = |y: usize| d[(y * 10 + 5) * 4 + 3];
        assert!(alpha_at(0) < 40, "top edge should be faded, got {}", alpha_at(0));
        assert_eq!(alpha_at(20), 255, "middle should stay opaque");
        assert!(alpha_at(39) < 40, "bottom edge should be faded, got {}", alpha_at(39));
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
