//! Devices shared by the whole process, and cached surfaces to paint on.
use crate::painter::{Painter, Shared};
use crate::scene::{NodeContent, Visual};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use tiny_skia::Pixmap;

pub struct Gfx {
    pub shared: Rc<Shared>,
    generation: Cell<u64>,
}

impl Gfx {
    pub fn new() -> crate::Result<Rc<Gfx>> {
        Ok(Rc::new(Gfx { shared: Rc::new(Shared::new()?), generation: Cell::new(1) }))
    }
    /// Only what is needed to measure text.
    pub fn fonts() -> crate::Result<Shared> {
        Shared::new()
    }
    pub fn generation(&self) -> u64 {
        self.generation.get()
    }
    pub fn recover(&self) -> bool {
        false
    }
    pub fn trim(&self) {}
    pub fn layer(self: &Rc<Self>) -> crate::Result<Layer> {
        let visual = Visual::new();
        let buffer = Rc::new(RefCell::new(None));
        visual.0.borrow_mut().content = NodeContent::Layer(buffer.clone());
        Ok(Layer { visual, gfx: self.clone(), buffer, size: Cell::new((0, 0)), painted: Cell::new(0) })
    }
    /// Paint into memory instead of on screen. Returns premultiplied **BGRA** bytes.
    pub fn offscreen(&self, w: u32, h: u32, scale: f32, draw: impl FnOnce(&mut Painter)) -> crate::Result<Vec<u8>> {
        let mut pm = Pixmap::new(w.max(1), h.max(1)).ok_or_else(|| "cannot allocate offscreen pixmap".to_string())?;
        {
            let mut p = Painter::new(&mut pm, self, scale, (w as f32 / scale, h as f32 / scale));
            draw(&mut p);
        }
        let mut out = pm.take();
        crate::effect::swap_rb(&mut out);
        Ok(out)
    }
}

/// A painted layer backed by a cached `tiny_skia::Pixmap`.
pub struct Layer {
    pub visual: Visual,
    gfx: Rc<Gfx>,
    buffer: Rc<RefCell<Option<Pixmap>>>,
    size: Cell<(u32, u32)>,
    painted: Cell<u64>,
}

impl Layer {
    /// Repaint the layer at logical size `(w, h)` and DPI `scale`.
    pub fn paint(&self, w: f32, h: f32, scale: f32, draw: impl FnOnce(&mut Painter)) -> crate::Result<()> {
        let pw = (w * scale).round().max(1.0) as u32;
        let ph = (h * scale).round().max(1.0) as u32;
        let mut pm = Pixmap::new(pw, ph).ok_or_else(|| "cannot allocate layer pixmap".to_string())?;
        {
            let mut p = Painter::new(&mut pm, &self.gfx, scale, (w, h));
            draw(&mut p);
        }
        self.size.set((pw, ph));
        self.visual.set_size(pw as f32, ph as f32);
        *self.buffer.borrow_mut() = Some(pm);
        self.visual.bump_layer_version();
        self.painted.set(self.gfx.generation());
        Ok(())
    }
    pub fn stretch(&self) -> crate::Result<()> {
        Ok(())
    }
    pub fn stale(&self) -> bool {
        self.painted.get() != self.gfx.generation()
    }
    pub fn clear(&self) {
        *self.buffer.borrow_mut() = None;
        self.visual.bump_layer_version();
    }
    pub fn pixel_size(&self) -> (u32, u32) {
        self.size.get()
    }
}
