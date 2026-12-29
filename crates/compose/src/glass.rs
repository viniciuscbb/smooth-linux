//! A piece of glass: backdrop, tint, rim, shadow and content that all follow one shape.
//!
//! The shape is five animated numbers (`x`, `y`, `w`, `h`, `radius`). Exact analytical springs
//! from `smooth-motion` drive them inside the scene graph so no part can drift behind another.
use crate::gfx::Gfx;
use crate::scene::{ClipMode, KeyframeAnim, NodeContent, Prop, Visual};
use smooth_motion::{Animated, Spring};
use smooth_shapes::color::{Color, Palette};
use smooth_shapes::{rect, Rect};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::{Duration, Instant};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Backdrop {
    Live,
    Wallpaper,
    Solid,
}

#[derive(Clone)]
pub struct GlassStyle {
    pub backdrop: Backdrop,
    pub shadow_reach: f32,
    pub shadow_alpha: f32,
    pub shadow_drop: (f32, f32),
    pub blur_sigma: f32,
    pub scale: f32,
}

impl GlassStyle {
    /// `round`: 1 for a shadow of round corners, 0 for square ones. `way`: direction it falls, `(0, 1)` is down.
    pub fn new(_gfx: &Rc<Gfx>, backdrop: Backdrop, scale: f32, (strength, _round): (f32, f32), way: (f32, f32)) -> crate::Result<GlassStyle> {
        let strength = strength.clamp(0.0, 1.5);
        let blur_sigma = match backdrop {
            Backdrop::Solid => 0.0,
            Backdrop::Wallpaper => 20.0 * scale,
            Backdrop::Live => 24.0 * scale,
        };
        let reach = 26.0 * scale;
        let drop = (reach * 0.18).round();
        Ok(GlassStyle {
            backdrop,
            shadow_reach: if strength > 0.0 { reach } else { 0.0 },
            shadow_alpha: if strength > 0.0 { (0.34 * strength).min(0.6) } else { 0.0 },
            shadow_drop: (way.0 * drop, way.1 * drop),
            blur_sigma,
            scale,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Shape {
    pub rect: Rect,
    pub radius: f32,
}

/// One animated glass panel + its clipped content layer + unclipped above layer.
pub struct Glass {
    pub root: Visual,
    pub body: Visual,
    pub content: Visual,
    pub above: Visual,
    pub(crate) anchor: Cell<(f32, f32)>,
    rest_target: RefCell<Option<Visual>>,
    initialized: Cell<bool>,
    pressed: Cell<bool>,
    bare: Cell<bool>,
    lifted: Cell<(f32, f32)>,
    visible: Cell<bool>,
    leaving_until: Cell<Option<Instant>>,
    anim: RefCell<ShapeAnim>,
}

struct ShapeAnim {
    x: Animated,
    y: Animated,
    w: Animated,
    h: Animated,
    r: Animated,
}

impl Glass {
    pub fn new(_gfx: &Rc<Gfx>, _overlay: (f32, f32)) -> crate::Result<Glass> {
        let root = Visual::new();
        root.set_visible(false);
        root.set_anchor(0.5, 0.5);
        let body = Visual::new();
        body.0.borrow_mut().content = NodeContent::Glass {
            shadow_alpha: 0.32,
            shadow_reach: 24.0,
            tint_top: smooth_shapes::color::rgb(0x1c1e26).alpha(0.76),
            tint_bot: smooth_shapes::color::rgb(0x14161e).alpha(0.84),
            rim: (Color::WHITE.alpha(0.16), Color::WHITE.alpha(0.06)),
            rim_width: 1.0,
            over_blur: false,
            blur_sigma: 22.0,
            solid: false,
            radius: 16.0,
        };
        let content = Visual::new();
        content.set_anchor(0.5, 0.5);
        content.set_clip(ClipMode::Rounded(0.0));
        let above = Visual::new();
        root.add_top(&body);
        root.add_top(&content);
        root.add_top(&above);
        Ok(Glass {
            root,
            body,
            content,
            above,
            anchor: Cell::new((0.5, 0.5)),
            rest_target: RefCell::new(None),
            initialized: Cell::new(false),
            pressed: Cell::new(false),
            bare: Cell::new(false),
            lifted: Cell::new((0.0, 0.0)),
            visible: Cell::new(false),
            leaving_until: Cell::new(None),
            anim: RefCell::new(ShapeAnim {
                x: Animated::new(0.0),
                y: Animated::new(0.0),
                w: Animated::new(0.0),
                h: Animated::new(0.0),
                r: Animated::new(0.0),
            }),
        })
    }
    /// Enable live blur of panels already rendered behind this glass (for menus/popovers).
    pub fn over(&self) -> crate::Result<()> {
        if let NodeContent::Glass { over_blur, .. } = &mut self.body.0.borrow_mut().content {
            *over_blur = true;
        }
        Ok(())
    }
    pub fn style(&self, s: &GlassStyle, p: &Palette) -> crate::Result<()> {
        if let NodeContent::Glass { shadow_alpha, shadow_reach, tint_top, tint_bot, rim, rim_width, blur_sigma, solid, .. } =
            &mut self.body.0.borrow_mut().content
        {
            *solid = s.backdrop == Backdrop::Solid;
            *shadow_alpha = s.shadow_alpha;
            *shadow_reach = s.shadow_reach;
            *blur_sigma = s.blur_sigma;
            if *solid {
                *tint_top = p.solid;
                *tint_bot = p.solid;
            } else {
                *tint_top = p.tint.0;
                *tint_bot = p.tint.1;
            }
            *rim = p.rim;
            *rim_width = if p.edge.is_some() { 2.0 } else { 1.0 };
        }
        Ok(())
    }
    pub fn resize_overlay(&self, _w: f32, _h: f32) -> crate::Result<()> {
        Ok(())
    }
    pub fn pin(&self, v: &Visual, w: f32, h: f32) -> crate::Result<()> {
        v.set_size(w, h);
        let mut n = v.0.borrow_mut();
        n.anchor = self.anchor();
        n.pinned = true;
        Ok(())
    }
    fn sync_rest(&self, x: f32, y: f32, w: f32, h: f32) {
        if let Some(v) = self.rest_target.borrow().as_ref() {
            let (ax, ay) = self.anchor.get();
            v.set_center(x + ax * w, y + ay * h);
        }
    }
    /// Tie a parent carrier visual's scale/transform origin to this glass's resting anchor point
    /// in overlay pixels (e.g. horizontal center of the bottom edge for bottom-anchored islands).
    pub(crate) fn rest(&self, v: &Visual) -> crate::Result<()> {
        let r = self.target().rect;
        let (ax, ay) = self.anchor.get();
        v.set_center(r.x + ax * r.w, r.y + ay * r.h);
        *self.rest_target.borrow_mut() = Some(v.clone());
        Ok(())
    }
    pub fn set_anchor(&self, ax: f32, ay: f32) -> crate::Result<()> {
        self.anchor.set((ax, ay));
        self.root.set_anchor(ax, ay);
        self.content.set_anchor(ax, ay);
        let r = self.target().rect;
        self.sync_rest(r.x, r.y, r.w, r.h);
        Ok(())
    }
    pub fn anchor(&self) -> (f32, f32) {
        self.anchor.get()
    }
    pub fn move_to(&self, s: Shape, spring: Option<Spring>) -> crate::Result<()> {
        self.move_at(s, spring, Instant::now())
    }
    /// Use one start time for all neighbours, including those that took longer to paint.
    pub fn move_at(&self, s: Shape, spring: Option<Spring>, now: Instant) -> crate::Result<()> {
        let first = !self.initialized.replace(true);
        let changed = {
            let mut guard = self.anim.borrow_mut();
            let a = &mut *guard;
            let mut diff = first;
            for (anim, target) in [(&mut a.x, s.rect.x), (&mut a.y, s.rect.y), (&mut a.w, s.rect.w), (&mut a.h, s.rect.h), (&mut a.r, s.radius)] {
                if anim.target() != target || (spring.is_none() && !anim.settled(now)) {
                    anim.go(now, target, spring);
                    diff = true;
                }
            }
            diff
        };
        if changed {
            self.apply_shape(now, spring);
        }
        Ok(())
    }
    fn apply_shape(&self, now: Instant, spring: Option<Spring>) {
        let (x, y, w, h, r) = {
            let a = self.anim.borrow();
            (a.x.target(), a.y.target(), a.w.target(), a.h.target(), a.r.target())
        };
        self.sync_rest(x, y, w, h);
        self.root.spring_to(Prop::OffsetX, x, spring, now);
        self.root.spring_to(Prop::OffsetY, y, spring, now);
        for v in [&self.root, &self.body, &self.content, &self.above] {
            v.spring_to(Prop::Width, w, spring, now);
            v.spring_to(Prop::Height, h, spring, now);
            v.spring_to(Prop::Radius, r, spring, now);
        }
        if let NodeContent::Glass { radius, .. } = &mut self.body.0.borrow_mut().content {
            *radius = r;
        }
    }
    pub fn shape(&self, now: Instant) -> Shape {
        let a = self.anim.borrow();
        Shape { rect: rect(a.x.value(now), a.y.value(now), a.w.value(now), a.h.value(now)), radius: a.r.value(now) }
    }
    pub fn target(&self) -> Shape {
        let a = self.anim.borrow();
        Shape { rect: rect(a.x.target(), a.y.target(), a.w.target(), a.h.target()), radius: a.r.target() }
    }
    pub fn settled(&self, now: Instant) -> bool {
        let a = self.anim.borrow();
        a.x.settled(now) && a.y.settled(now) && a.w.settled(now) && a.h.settled(now) && a.r.settled(now)
    }
    /// How long until the shape is within one pixel of its target.
    pub fn left(&self, now: Instant) -> Duration {
        let a = self.anim.borrow();
        [&a.x, &a.y, &a.w, &a.h, &a.r].into_iter().map(|v| v.left(now, 1.0)).max().unwrap_or(Duration::ZERO)
    }
    pub fn visible(&self) -> bool {
        self.visible.get()
    }
    pub fn show(&self) -> crate::Result<()> {
        self.visible.set(true);
        self.leaving_until.set(None);
        self.root.set_visible(true);
        self.root.set_opacity(1.0);
        self.root.set_scale(1.0, 1.0);
        Ok(())
    }
    pub fn hide(&self) -> crate::Result<()> {
        self.visible.set(false);
        self.leaving_until.set(None);
        self.root.set_visible(false);
        self.root.set_opacity(0.0);
        Ok(())
    }
    pub fn settle(&self) -> crate::Result<()> {
        let now = Instant::now();
        let (x, y, w, h, r) = {
            let mut guard = self.anim.borrow_mut();
            let a = &mut *guard;
            for v in [&mut a.x, &mut a.y, &mut a.w, &mut a.h, &mut a.r] {
                if v.settled(now) {
                    let t = v.target();
                    v.set(t);
                }
            }
            (a.x.target(), a.y.target(), a.w.target(), a.h.target(), a.r.target())
        };
        if self.settled(now) {
            self.sync_rest(x, y, w, h);
            self.root.set_offset(x, y);
            for v in [&self.root, &self.body, &self.content, &self.above] {
                v.set_size(w, h);
                v.put_val(Prop::Radius, r, now);
            }
        }
        Ok(())
    }
    pub fn freshen(&self) -> crate::Result<()> {
        Ok(())
    }
    /// Only what is in it can be seen, because it lies on glass that is there for several.
    pub fn bare(&self, on: bool, time: Duration) -> crate::Result<()> {
        if self.bare.replace(on) == on {
            return Ok(());
        }
        fade(&self.body, None, if on { 0.0 } else { 1.0 }, time, Duration::ZERO)
    }
    /// It ends where windows begin, so it throws no shadow on them.
    pub fn flat(&self) -> crate::Result<()> {
        if let NodeContent::Glass { shadow_alpha, .. } = &mut self.body.0.borrow_mut().content {
            *shadow_alpha = 0.0;
        }
        Ok(())
    }
    pub fn press(&self, down: bool, on: Option<Spring>) -> crate::Result<()> {
        if self.pressed.replace(down) == down {
            return Ok(());
        }
        let target = if down { 0.97 } else { 1.0 };
        let now = Instant::now();
        self.root.spring_to(Prop::ScaleX, target, on, now);
        self.root.spring_to(Prop::ScaleY, target, on, now);
        Ok(())
    }
    pub fn lift(&self, by: (f32, f32), on: Option<Spring>) -> crate::Result<()> {
        let was = self.lifted.replace(by);
        let now = Instant::now();
        if was.0 != by.0 {
            for v in [&self.body, &self.content, &self.above] {
                v.spring_to(Prop::OffsetX, by.0, on, now);
            }
        }
        if was.1 != by.1 {
            for v in [&self.body, &self.content, &self.above] {
                v.spring_to(Prop::OffsetY, by.1, on, now);
            }
        }
        Ok(())
    }
    pub fn pop_in(&self, from: (f32, f32), time: Duration) -> crate::Result<()> {
        self.show()?;
        if time.is_zero() {
            return Ok(());
        }
        let r = self.target().rect;
        self.root.set_center(from.0 - r.x, from.1 - r.y);
        zoom(&self.root, Some(0.95), 1.0, time)?;
        fade(&self.root, Some(0.0), 1.0, time, Duration::ZERO)?;
        Ok(())
    }
    pub fn pop_out(&self, time: Duration) -> crate::Result<()> {
        if time.is_zero() || !self.visible() {
            return self.hide();
        }
        self.fade_out(time)?;
        zoom(&self.root, None, 0.96, time)
    }
    pub fn fade_in(&self, time: Duration) -> crate::Result<()> {
        let from = (!self.leaving()).then_some(0.0);
        self.visible.set(true);
        self.leaving_until.set(None);
        self.root.set_visible(true);
        fade(&self.root, from, 1.0, time, Duration::ZERO)
    }
    pub fn fade_out(&self, time: Duration) -> crate::Result<()> {
        self.visible.set(false);
        self.leaving_until.set(Some(Instant::now() + time));
        fade(&self.root, None, 0.0, time, Duration::ZERO)
    }
    pub fn leaving(&self) -> bool {
        self.leaving_until.get().is_some()
    }
    pub fn tick(&self, now: Instant) -> crate::Result<Option<Instant>> {
        if let Some(until) = self.leaving_until.get() {
            if now >= until {
                self.leaving_until.set(None);
                self.root.set_visible(false);
                return Ok(None);
            }
            return Ok(Some(until));
        }
        Ok(None)
    }
}

pub fn fade(v: &Visual, from: Option<f32>, to: f32, time: Duration, delay: Duration) -> crate::Result<()> {
    let now = Instant::now();
    let start = from.unwrap_or_else(|| v.get_val(Prop::Opacity, now));
    if start == to || (time.is_zero() && delay.is_zero()) {
        v.put_val(Prop::Opacity, to, now);
        return Ok(());
    }
    v.animate_kf(KeyframeAnim {
        prop: Prop::Opacity,
        start: now,
        delay,
        duration: time,
        keys: vec![(0.0, start), (1.0, to)],
        ease_out: true,
        repeat: false,
        auto_reverse: false,
    });
    Ok(())
}

pub fn fade_late(v: &Visual, to: f32, time: Duration, delay: Duration) -> crate::Result<()> {
    let now = Instant::now();
    let start = v.get_val(Prop::Opacity, now);
    if start == to || (time.is_zero() && delay.is_zero()) {
        v.put_val(Prop::Opacity, to, now);
        return Ok(());
    }
    let lerp = |p: f32| start + (to - start) * p;
    v.animate_kf(KeyframeAnim {
        prop: Prop::Opacity,
        start: now,
        delay,
        duration: time,
        keys: vec![(0.0, start), (0.35, lerp(0.08)), (0.65, lerp(0.35)), (0.88, lerp(0.84)), (1.0, to)],
        ease_out: false,
        repeat: false,
        auto_reverse: false,
    });
    Ok(())
}

pub fn zoom(v: &Visual, from: Option<f32>, to: f32, time: Duration) -> crate::Result<()> {
    let now = Instant::now();
    let sx = from.unwrap_or_else(|| v.get_val(Prop::ScaleX, now));
    let sy = from.unwrap_or_else(|| v.get_val(Prop::ScaleY, now));
    if time.is_zero() {
        v.put_val(Prop::ScaleX, to, now);
        v.put_val(Prop::ScaleY, to, now);
        return Ok(());
    }
    v.animate_kf(KeyframeAnim { prop: Prop::ScaleX, start: now, delay: Duration::ZERO, duration: time, keys: vec![(0.0, sx), (1.0, to)], ease_out: true, repeat: false, auto_reverse: false });
    v.animate_kf(KeyframeAnim { prop: Prop::ScaleY, start: now, delay: Duration::ZERO, duration: time, keys: vec![(0.0, sy), (1.0, to)], ease_out: true, repeat: false, auto_reverse: false });
    Ok(())
}

pub fn put(v: &Visual, prop: Prop, val: f32) -> crate::Result<()> {
    v.put_val(prop, val, Instant::now());
    Ok(())
}

pub fn go(v: &Visual, prop: Prop, from: Option<f32>, to: f32, on: Option<Spring>, after: Duration) -> crate::Result<()> {
    go_at(v, prop, from, to, on, after, None)
}

pub fn go_at(v: &Visual, prop: Prop, from: Option<f32>, to: f32, on: Option<Spring>, after: Duration, speed: Option<f32>) -> crate::Result<()> {
    let now = Instant::now();
    v.spring_after_at(prop, from, to, on, after, speed, now);
    Ok(())
}

pub fn scale(v: &Visual, from: Option<f32>, to: f32, on: Option<Spring>, after: Duration) -> crate::Result<()> {
    go(v, Prop::ScaleX, from, to, on, after)?;
    go(v, Prop::ScaleY, from, to, on, after)
}
