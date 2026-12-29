//! The drawing side of the shell on Linux.
//!
//! Containers live in a pure-Rust retained scene graph animated with exact analytical
//! springs from `smooth-motion`. Content inside layers is rasterised once with `tiny-skia`
//! and `cosmic-text` only when it changes; when idle, zero frames are rendered.
pub mod effect;
pub mod gfx;
pub mod glass;
pub mod gpu;
pub mod icons;
pub mod painter;
pub mod parts;
pub mod play;
pub mod reading;
pub mod scene;
pub mod thumbs;

pub use gfx::{Gfx, Layer};
pub use glass::{Backdrop, Glass, GlassStyle, Shape};
pub use painter::{Align, Bitmap, Painter, TextStyle};
pub use thumbs::Thumbs;

pub type Error = String;
pub type Result<T> = std::result::Result<T, Error>;
