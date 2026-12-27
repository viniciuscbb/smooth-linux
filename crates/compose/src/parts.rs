//! Small animated parts drawn on top of painted content: hover frames, music wave, marquee,
//! blinking caret, scroll edge fades, and dock pointer lens magnification.
use crate::gfx::{Gfx, Layer};
use crate::glass::{fade, go};
use crate::painter::TextStyle;
use crate::scene::{KeyframeAnim, LensState, NodeContent, Prop, Visual};
use smooth_motion::{Animated, Spring};
use smooth_shapes::color::Color;
use smooth_shapes::{rect, Rect};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::{Duration, Instant};

/// Move a visual to `(x, y)` on a spring or immediately.
pub fn glide(v: &Visual, x: f32, y: f32, on: Option<Spring>) -> crate::Result<()> {
    match on {
        Some(s) => {
            go(v, Prop::OffsetX, None, x, Some(s), Duration::ZERO)?;
            go(v, Prop::OffsetY, None, y, Some(s), Duration::ZERO)
        }
        None => {
            v.set_offset(x, y);
            Ok(())
        }
    }
}

/// A rounded outline or highlight that glides smoothly from control to control.
pub struct Frame {
    pub visual: Visual,
    line: f32,
    at: Cell<Option<Rect>>,
}

impl Frame {
    pub fn new(_gfx: &Gfx, _area: (f32, f32), line: f32, col: Color) -> crate::Result<Frame> {
        let visual = Visual::new();
        visual.set_opacity(0.0);
        visual.0.borrow_mut().content = NodeContent::Rounded {
            fill: if line <= 0.0 { col } else { Color::BLACK.alpha(0.0) },
            stroke: if line > 0.0 { col } else { Color::BLACK.alpha(0.0) },
            stroke_w: line,
            radius: 10.0,
        };
        Ok(Frame { visual, line, at: Cell::new(None) })
    }
    pub fn color(&self, _gfx: &Gfx, col: Color) -> crate::Result<()> {
        if let NodeContent::Rounded { fill, stroke, .. } = &mut self.visual.0.borrow_mut().content {
            if self.line <= 0.0 {
                *fill = col;
            } else {
                *stroke = col;
            }
        }
        Ok(())
    }
    pub fn at(&self) -> Option<Rect> {
        self.at.get()
    }
    pub fn go(&self, r: Rect, radius: f32, on: Option<Spring>, time: Duration) -> crate::Result<()> {
        let first = self.at.get().is_none();
        self.at.set(Some(r));
        let now = Instant::now();
        let sp = if first { None } else { on };
        self.visual.spring_to(Prop::OffsetX, r.x, sp, now);
        self.visual.spring_to(Prop::OffsetY, r.y, sp, now);
        self.visual.spring_to(Prop::Width, r.w, sp, now);
        self.visual.spring_to(Prop::Height, r.h, sp, now);
        self.visual.spring_to(Prop::Radius, radius, sp, now);
        self.visual.set_center(r.w * 0.5, r.h * 0.5);
        fade(&self.visual, None, 1.0, time, Duration::ZERO)
    }
    pub fn squeeze(&self, by: f32, on: Option<Spring>) -> crate::Result<()> {
        let r = self.at().unwrap_or_default();
        let now = Instant::now();
        let scale = |size: f32| (1.0 - by / size.max(1.0)).clamp(0.97, 1.0);
        self.visual.spring_to(Prop::ScaleX, scale(r.w), on, now);
        self.visual.spring_to(Prop::ScaleY, scale(r.h), on, now);
        Ok(())
    }
    pub fn hide(&self, time: Duration) -> crate::Result<()> {
        self.at.set(None);
        fade(&self.visual, None, 0.0, time, Duration::ZERO)
    }
}

/// Five animated vertical sound-wave bars inside the pill.
pub struct Wave {
    pub visual: Visual,
}

impl Wave {
    pub fn new(_gfx: &Gfx, r: Rect, col: Color) -> crate::Result<Wave> {
        let visual = Visual::new();
        visual.set_offset(r.x, r.y);
        visual.set_size(r.w, r.h);
        visual.0.borrow_mut().content = NodeContent::Wave {
            color: col,
            levels: [
                Animated::new(0.25),
                Animated::new(0.55),
                Animated::new(0.85),
                Animated::new(0.45),
                Animated::new(0.30),
            ],
            anims: [None, None, None, None, None],
        };
        Ok(Wave { visual })
    }
    pub fn color(&self, _gfx: &Gfx, col: Color) -> crate::Result<()> {
        if let NodeContent::Wave { color, .. } = &mut self.visual.0.borrow_mut().content {
            *color = col;
        }
        Ok(())
    }
    pub fn set(&self, target: &[f32; 5], time: Duration) -> crate::Result<()> {
        let now = Instant::now();
        let omega = if time.is_zero() { 0.0 } else { (4.5 / time.as_secs_f32()).clamp(8.0, 45.0) };
        let sp = (omega > 0.0).then(|| Spring::new(omega, 0.85));
        if let NodeContent::Wave { levels, .. } = &mut self.visual.0.borrow_mut().content {
            for (l, &v) in levels.iter_mut().zip(target.iter()) {
                l.go(now, v.clamp(0.14, 1.0), sp);
            }
        }
        Ok(())
    }
}

/// Scrolling text for overflowing track titles inside the pill.
pub struct Marquee {
    pub visual: Visual,
    _layer: Layer,
}

impl Marquee {
    pub fn new(gfx: &Rc<Gfx>, r: Rect, scale: f32, text: &str, style: TextStyle) -> crate::Result<Marquee> {
        let layer = gfx.layer()?;
        let tw = gfx.shared.measure(text, style.size, style.weight, None).0 + 8.0;
        let w = tw.max(r.w / scale);
        layer.paint(w, r.h / scale, scale, |p| {
            p.text(text, rect(0.0, 0.0, w, r.h / scale), style);
        })?;
        let visual = Visual::new();
        visual.set_offset(r.x, r.y);
        visual.set_size(r.w, r.h);
        visual.set_clip(crate::scene::ClipMode::Inset);
        visual.add_top(&layer.visual);
        let overflow = w * scale - r.w;
        if overflow > 6.0 {
            let now = Instant::now();
            let dur = Duration::from_secs_f32((overflow / 28.0).clamp(3.0, 12.0));
            layer.visual.animate_kf(KeyframeAnim {
                prop: Prop::OffsetX,
                start: now,
                delay: Duration::from_secs(1),
                duration: dur,
                keys: vec![(0.0, 0.0), (0.85, -overflow), (1.0, -overflow)],
                ease_out: false,
                repeat: true,
                auto_reverse: true,
            });
        }
        Ok(Marquee { visual, _layer: layer })
    }
}

/// Soft top/bottom fade hint for scrolled strips (tracked cleanly; no-op in software strips).
pub fn soft_edges(_gfx: &Gfx, _strip: &Layer, _scroller: &Visual, _y: f32, _view: f32, _total: f32, _soft: f32) -> crate::Result<()> {
    Ok(())
}

/// Blinking text caret.
pub struct Caret {
    pub visual: Visual,
}

impl Caret {
    pub fn new(_gfx: &Gfx, col: Color) -> crate::Result<Caret> {
        let visual = Visual::new();
        visual.0.borrow_mut().content = NodeContent::Solid(col);
        visual.animate_kf(KeyframeAnim {
            prop: Prop::Opacity,
            start: Instant::now(),
            delay: Duration::ZERO,
            duration: Duration::from_millis(530),
            keys: vec![(0.0, 1.0), (0.48, 1.0), (0.52, 0.0), (1.0, 0.0)],
            ease_out: false,
            repeat: true,
            auto_reverse: false,
        });
        Ok(Caret { visual })
    }
    pub fn place(&self, r: Rect) -> crate::Result<()> {
        self.visual.set_offset(r.x, r.y);
        self.visual.set_size(r.w.max(1.5), r.h.max(8.0));
        Ok(())
    }
}

/// Dock-style pointer magnification lens shared across app icons on a bar island.
pub struct Lens {
    pub state: Rc<RefCell<LensState>>,
}

impl Lens {
    pub fn new(_gfx: &Gfx) -> crate::Result<Lens> {
        Ok(Lens { state: Rc::new(RefCell::new(LensState::default())) })
    }
    pub fn attach(&self, v: &Visual, reach: f32, max: f32) -> crate::Result<()> {
        v.0.borrow_mut().lens = Some((self.state.clone(), reach, max));
        Ok(())
    }
    pub fn follow(&self, x: f32) -> crate::Result<()> {
        let now = Instant::now();
        let mut s = self.state.borrow_mut();
        if s.strength.value(now) < 0.02 && s.strength.target() < 0.02 {
            s.x.set(x);
        } else {
            s.x.go(now, x, Some(Spring::new(44.0, 1.0)));
        }
        Ok(())
    }
    pub fn strength(&self, k: f32, time: Duration) -> crate::Result<()> {
        let now = Instant::now();
        let mut s = self.state.borrow_mut();
        if time.is_zero() {
            s.strength.set(k);
            return Ok(());
        }
        let omega = (4.5 / time.as_secs_f32()).clamp(18.0, 48.0);
        s.strength.go(now, k, Some(Spring::new(omega, 1.0)));
        Ok(())
    }
}
