//! What makes the bar feel alive: coming out from under the pointer, icons that give way and hop,
//! light spreading from a click, screenshots flying into the pill.
use crate::gfx::Gfx;
use crate::glass::{fade, fade_late, go, go_at, scale, Glass};
use crate::painter::Bitmap;
use crate::scene::{KeyframeAnim, NodeContent, Prop, Visual};
use smooth_motion::Spring;
use smooth_shapes::color::Color;
use smooth_shapes::Rect;
use std::cell::Cell;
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
    /// From when on nothing of it can be seen.
    gone: Cell<Option<Instant>>,
}

impl Carrier {
    pub fn new(_gfx: &Gfx, glass: &Glass) -> crate::Result<Carrier> {
        let visual = Visual::new();
        visual.add_top(&glass.root);
        glass.rest(&visual)?;
        Ok(Carrier { visual, gone: Cell::new(None) })
    }
    pub fn stow(&self) -> crate::Result<()> {
        self.gone.set(Some(Instant::now()));
        self.visual.set_opacity(0.0);
        self.visual.set_visible(false);
        Ok(())
    }
    pub fn hidden(&self) -> bool {
        self.gone.get().is_some_and(|t| Instant::now() >= t)
    }
    /// Come from there to where it belongs. If it has not quite left yet, it smoothly turns around.
    pub fn enter(&self, from: Away, on: Option<Spring>, after: Duration, time: Duration) -> crate::Result<()> {
        let hidden = self.hidden();
        self.gone.set(None);
        let start = |v| hidden.then_some(v);
        let after = if hidden { after } else { Duration::ZERO };
        self.visual.set_visible(true);
        go(&self.visual, Prop::OffsetX, start(from.x), 0.0, on, after)?;
        go(&self.visual, Prop::OffsetY, start(from.y), 0.0, on, after)?;
        scale(&self.visual, start(from.scale), 1.0, on, after)?;
        fade(&self.visual, start(0.0), 1.0, time, after)
    }
    pub fn leave(&self, to: Away, on: Option<Spring>, after: Duration, time: Duration, run_up: Option<f32>) -> crate::Result<()> {
        self.gone.set(Some(Instant::now() + after + time));
        let back = |way: f32| run_up.map(|r| -way * r);
        go_at(&self.visual, Prop::OffsetX, None, to.x, on, after, back(to.x))?;
        go_at(&self.visual, Prop::OffsetY, None, to.y, on, after, back(to.y))?;
        scale(&self.visual, None, to.scale, on, after)?;
        fade_late(&self.visual, 0.0, time, after)
    }
}

/// Quick ballistic hop in one of the four directions (`to`: e.g. `(0.0, -up)` or `(out, 0.0)`).
pub fn hop(v: &Visual, to: (f32, f32), time: Duration) -> crate::Result<()> {
    if time.is_zero() {
        return Ok(());
    }
    let now = Instant::now();
    let (prop, peak) = if to.0 != 0.0 { (Prop::OffsetX, to.0) } else { (Prop::OffsetY, to.1) };
    let start = v.get_val(prop, now);
    // Two ballistic arcs. A rebound lasting a third as long reaches a ninth of the peak.
    let keys = (0..=16)
        .map(|i| {
            let (u, height, from) = if i <= 12 { (i as f32 / 12.0, peak, start) } else { ((i - 12) as f32 / 4.0, peak / 9.0, 0.0) };
            let pos = from * (1.0 - 2.0 * u).max(0.0).powi(2) + 4.0 * height * u * (1.0 - u);
            (i as f32 / 16.0, pos)
        })
        .collect();
    v.animate_kf(KeyframeAnim { prop, start: now, delay: Duration::ZERO, duration: time, keys, ease_out: false, repeat: false, auto_reverse: false });
    Ok(())
}

/// Subtle dip in one of the four directions, springing cleanly back to rest.
pub fn dip(v: &Visual, to: (f32, f32), on: Option<Spring>) -> crate::Result<()> {
    let Some(s) = on else { return Ok(()) };
    let (prop, down) = if to.0 != 0.0 { (Prop::OffsetX, to.0) } else { (Prop::OffsetY, to.1) };
    go_at(v, prop, None, 0.0, Some(s), Duration::ZERO, Some(down * s.omega * 1.7))?;
    scale(v, None, 1.0, Some(s), Duration::ZERO)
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
    pub fn tint(&self, col: Color) -> crate::Result<()> {
        self.visual.0.borrow_mut().content = NodeContent::Radial(col);
        Ok(())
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
    use crate::glass::{Glass, Shape};
    use crate::scene;
    use smooth_shapes::rect;

    #[test]
    fn hop_keeps_the_current_height_and_lands_on_its_feet() {
        let v = Visual::new();
        let time = Duration::from_millis(360);
        for up in [15.0, -15.0] {
            v.set_offset(0.0, -up * 0.5);
            hop(&v, (0.0, -up), time).unwrap();
            let start = v.0.borrow().kf[0].start;
            let y = |t| v.get_val(Prop::OffsetY, start + time.mul_f32(t));
            assert_eq!(y(0.0), -up * 0.5);
            assert_eq!(y(0.375), -up);
            assert!(y(0.5).abs() > up.abs() * 0.85);
            assert_eq!(y(0.75), 0.0);
            assert_eq!(y(1.0), 0.0);
            v.spring_to(Prop::OffsetY, 0.0, smooth_motion::Motion::default().bounce(), start + time.mul_f32(0.375));
            assert_eq!(y(0.375), -up);
        }
    }

    #[test]
    fn dip_springs_back_to_zero() {
        let v = Visual::new();
        let sp = Spring::new(28.0, 0.72);
        dip(&v, (0.0, 7.0), Some(sp)).expect("dip");
        let t_later = Instant::now() + Duration::from_secs(2);
        scene::tick_tree(&v, t_later);
        let y = v.0.borrow().y.value(t_later);
        assert!(y.abs() < 0.05, "expected icon OffsetY to return to 0.0 after dip, got {y}");
    }

    #[test]
    fn carrier_emerges_from_below_bottom_edge_not_top_left() {
        let gfx = Gfx::new().expect("gfx");
        let glass = Glass::new(&gfx, (1920.0, 1080.0)).expect("glass");
        glass.set_anchor(0.5, 1.0).expect("anchor");
        glass.move_to(Shape { rect: rect(800.0, 1020.0, 240.0, 46.0), radius: 23.0 }, None).expect("move");
        glass.show().expect("show");

        let carrier = Carrier::new(&gfx, &glass).expect("carrier");
        assert_eq!(carrier.visual.0.borrow().center, Some((920.0, 1066.0)));

        carrier.stow().expect("stow");
        carrier
            .enter(Away { x: 0.0, y: 76.0, scale: 0.35 }, Some(Spring::new(25.0, 0.65)), Duration::ZERO, Duration::from_millis(80))
            .expect("enter");

        // Early in the emerge animation, the island must still be near/below the bottom edge,
        // NEVER pulled upward toward the top-left origin (0, 0).
        let t_early = Instant::now() + Duration::from_millis(12);
        let bounds_early = scene::visible_bounds(&carrier.visual, 1920, 1200, t_early).expect("early bounds");
        let t_rest = Instant::now() + Duration::from_secs(2);
        let bounds_rest = scene::visible_bounds(&carrier.visual, 1920, 1200, t_rest).expect("rest bounds");

        assert!(
            bounds_early.1 > bounds_rest.1,
            "dock must rise from below resting position: early top={} rest top={}",
            bounds_early.1,
            bounds_rest.1
        );
        assert!(
            bounds_early.0 >= 750 && bounds_early.0 <= 960,
            "dock must stay horizontally near its resting x, got early x={}",
            bounds_early.0
        );
    }

    #[test]
    fn glass_pop_in_preserves_normalized_anchor() {
        let gfx = Gfx::new().expect("gfx");
        let glass = Glass::new(&gfx, (1920.0, 1080.0)).expect("glass");
        glass.set_anchor(0.5, 1.0).expect("anchor");
        glass.move_to(Shape { rect: rect(800.0, 700.0, 320.0, 300.0), radius: 22.0 }, None).expect("move");
        glass.pop_in((960.0, 1000.0), Duration::from_millis(140)).expect("pop_in");
        assert_eq!(glass.anchor(), (0.5, 1.0));
        assert_eq!(glass.root.0.borrow().center, Some((160.0, 300.0)));
    }
}
