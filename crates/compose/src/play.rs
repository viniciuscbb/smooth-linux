//! What makes the bar feel alive: coming out from under the pointer, icons that give way and hop,
//! light spreading from a click, screenshots flying into the pill.
use crate::gfx::Gfx;
use crate::glass::{fade, go, scale, Glass};
use crate::painter::Bitmap;
use crate::scene::{KeyframeAnim, NodeContent, Prop, Visual};
use smooth_motion::Spring;
use smooth_shapes::color::Color;
use smooth_shapes::Rect;
use std::rc::Rc;
use std::time::{Duration, Instant};

#[derive(Clone, Copy, Debug)]
pub struct Away {
    pub x: f32,
    pub y: f32,
    pub scale: f32,
}

/// Carries an island over the screen edge and back.
pub struct Carrier {
    pub visual: Visual,
}

impl Carrier {
    pub fn new(_gfx: &Gfx, glass: &Glass) -> crate::Result<Carrier> {
        let visual = Visual::new();
        visual.add_top(&glass.root);
        Ok(Carrier { visual })
    }
    pub fn stow(&self) -> crate::Result<()> {
        self.visual.set_opacity(0.0);
        self.visual.set_visible(false);
        Ok(())
    }
    pub fn enter(&self, from: Away, on: Option<Spring>, after: Duration, time: Duration) -> crate::Result<()> {
        self.visual.set_visible(true);
        go(&self.visual, Prop::OffsetX, Some(from.x), 0.0, on, after)?;
        go(&self.visual, Prop::OffsetY, Some(from.y), 0.0, on, after)?;
        scale(&self.visual, Some(from.scale), 1.0, on, after)?;
        fade(&self.visual, Some(0.0), 1.0, time, after)
    }
    pub fn leave(&self, to: Away, on: Option<Spring>, after: Duration, time: Duration) -> crate::Result<()> {
        go(&self.visual, Prop::OffsetX, None, to.x, on, after)?;
        go(&self.visual, Prop::OffsetY, None, to.y, on, after)?;
        scale(&self.visual, None, to.scale, on, after)?;
        fade(&self.visual, None, 0.0, time, after)
    }
}

/// Quick vertical hop on app launch.
pub fn hop(v: &Visual, up: f32, time: Duration) -> crate::Result<()> {
    if time.is_zero() {
        return Ok(());
    }
    v.animate_kf(KeyframeAnim {
        prop: Prop::OffsetY,
        start: Instant::now(),
        delay: Duration::ZERO,
        duration: time,
        keys: vec![(0.0, 0.0), (0.35, -up), (0.7, 0.0), (0.85, -up * 0.35), (1.0, 0.0)],
        ease_out: true,
        repeat: false,
        auto_reverse: false,
    });
    Ok(())
}

/// Subtle dip downward on press, springing cleanly back to rest.
pub fn dip(v: &Visual, down: f32, on: Option<Spring>) -> crate::Result<()> {
    go(v, Prop::OffsetY, Some(down), 0.0, on, Duration::ZERO)
}

/// A dragged preview or card that follows the pointer with velocity tilt.
pub struct Held {
    pub root: Visual,
    body: Visual,
    grip: (f32, f32),
}

impl Held {
    pub fn new(_gfx: &Rc<Gfx>, b: &Bitmap, (w, h): (f32, f32), grip: (f32, f32), _k: f32, spring: Option<Spring>) -> crate::Result<Held> {
        let root = Visual::new();
        let body = Visual::new();
        body.set_size(w, h);
        body.set_center(w * 0.5, h * 0.5);
        let bmp = Bitmap::new(b.w, b.h, b.bgra.clone());
        body.0.borrow_mut().content = NodeContent::Bitmap(bmp);
        root.add_top(&body);
        scale(&body, Some(0.92), 1.0, spring, Duration::ZERO)?;
        fade(&body, Some(0.0), 1.0, Duration::from_millis(120), Duration::ZERO)?;
        Ok(Held { root, body, grip })
    }
    pub fn at(&self, x: f32, y: f32) -> crate::Result<()> {
        self.root.set_offset(x - self.grip.0, y - self.grip.1);
        Ok(())
    }
    pub fn lean(&self, degrees: f32, spring: Option<Spring>) -> crate::Result<()> {
        go(&self.body, Prop::Rotation, None, degrees.to_radians(), spring, Duration::ZERO)
    }
    pub fn leave(&self, spring: Option<Spring>, time: Duration) -> crate::Result<()> {
        scale(&self.body, None, 0.35, spring, Duration::ZERO)?;
        fade(&self.body, None, 0.0, time, Duration::ZERO)
    }
}

/// Screenshot flying from its source rectangle into the pill.
#[allow(clippy::too_many_arguments)]
pub fn fly(_gfx: &Rc<Gfx>, b: &Bitmap, _k: f32, from: Rect, to: Rect, _radius: f32, fresh: bool, time: Duration) -> crate::Result<Visual> {
    let v = Visual::new();
    let bmp = Bitmap::new(b.w, b.h, b.bgra.clone());
    v.0.borrow_mut().content = NodeContent::Bitmap(bmp);
    v.set_size(from.w, from.h);
    v.set_offset(from.x, from.y);
    let now = Instant::now();
    let small = (to.w / from.w.max(1.0)).clamp(0.05, 1.0);
    v.animate_kf(KeyframeAnim { prop: Prop::OffsetX, start: now, delay: Duration::ZERO, duration: time, keys: vec![(0.0, from.x), (1.0, to.x)], ease_out: true, repeat: false, auto_reverse: false });
    v.animate_kf(KeyframeAnim { prop: Prop::OffsetY, start: now, delay: Duration::ZERO, duration: time, keys: vec![(0.0, from.y), (1.0, to.y)], ease_out: true, repeat: false, auto_reverse: false });
    v.animate_kf(KeyframeAnim { prop: Prop::ScaleX, start: now, delay: Duration::ZERO, duration: time, keys: vec![(0.0, if fresh { 0.7 } else { 1.0 }), (0.24, 1.0), (1.0, small)], ease_out: true, repeat: false, auto_reverse: false });
    v.animate_kf(KeyframeAnim { prop: Prop::ScaleY, start: now, delay: Duration::ZERO, duration: time, keys: vec![(0.0, if fresh { 0.7 } else { 1.0 }), (0.24, 1.0), (1.0, small)], ease_out: true, repeat: false, auto_reverse: false });
    if fresh {
        v.animate_kf(KeyframeAnim { prop: Prop::Opacity, start: now, delay: Duration::ZERO, duration: time, keys: vec![(0.0, 0.0), (0.12, 1.0), (1.0, 1.0)], ease_out: false, repeat: false, auto_reverse: false });
    }
    Ok(v)
}

/// Radial light bloom spreading from the point of a click inside a rounded rectangle.
pub fn bloom(_gfx: &Gfx, r: Rect, radius: f32, at: (f32, f32), col: Color, time: Duration) -> crate::Result<Visual> {
    let spot = Visual::new();
    spot.set_offset(r.x, r.y);
    spot.set_size(r.w, r.h);
    spot.set_clip(crate::scene::ClipMode::Rounded(radius));
    let (x, y) = (at.0 - r.x, at.1 - r.y);
    let reach = x.max(r.w - x).hypot(y.max(r.h - y)) * 1.35;
    let v = Visual::new();
    v.set_size(reach * 2.0, reach * 2.0);
    v.set_offset(x - reach, y - reach);
    v.set_center(reach, reach);
    v.0.borrow_mut().content = NodeContent::Radial(col);
    spot.add_top(&v);
    crate::glass::zoom(&v, Some(0.12), 1.0, time)?;
    v.animate_kf(KeyframeAnim {
        prop: Prop::Opacity,
        start: Instant::now(),
        delay: Duration::ZERO,
        duration: time,
        keys: vec![(0.0, 0.7), (0.15, 1.0), (0.4, 0.75), (1.0, 0.0)],
        ease_out: true,
        repeat: false,
        auto_reverse: false,
    });
    Ok(spot)
}

/// Subtle glow on the screen edge where the pointer wakes the hidden bar.
pub struct Touch {
    pub visual: Visual,
    size: (f32, f32),
}

impl Touch {
    pub fn new(_gfx: &Gfx, size: (f32, f32), col: Color) -> crate::Result<Touch> {
        let visual = Visual::new();
        visual.set_size(size.0, size.1);
        visual.set_center(size.0 * 0.5, size.1 * 0.5);
        visual.0.borrow_mut().content = NodeContent::Radial(col);
        visual.set_opacity(0.0);
        Ok(Touch { visual, size })
    }
    pub fn at(&self, x: f32, y: f32, time: Duration) -> crate::Result<()> {
        if time.is_zero() {
            return Ok(());
        }
        self.visual.set_offset(x - self.size.0 * 0.5, y - self.size.1 * 0.5);
        self.visual.animate_kf(KeyframeAnim {
            prop: Prop::Opacity,
            start: Instant::now(),
            delay: Duration::ZERO,
            duration: time,
            keys: vec![(0.0, 0.0), (0.16, 1.0), (1.0, 0.0)],
            ease_out: true,
            repeat: false,
            auto_reverse: false,
        });
        crate::glass::zoom(&self.visual, Some(0.35), 1.0, time)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn dip_springs_back_to_zero() {
        let v = Visual::new();
        let sp = Spring::new(28.0, 0.72);
        dip(&v, 7.0, Some(sp)).expect("dip");
        let t_later = Instant::now() + Duration::from_secs(2);
        let y = v.0.borrow().y.value(t_later);
        assert!(y.abs() < 0.05, "expected icon OffsetY to return to 0.0 after dip, got {y}");
    }
}
