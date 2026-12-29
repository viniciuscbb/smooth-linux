//! Accessibility adapter stub on Linux (clean no-op preserving the upstream API).
use crate::app::App;
use crate::overlay::Slot;
use crate::surface::Place;

#[derive(Clone, Debug, PartialEq)]
pub enum Ask {
    Invoke,
    Toggle,
    Value(f32),
    Text(String),
    SetValue(f64),
    Focus,
}

pub fn decode(_id: usize) -> Option<(Slot, Place)> {
    None
}

pub fn publish(_a: &App) {}

pub fn announce(_a: &App, _text: &str) {}

pub fn listening() -> bool {
    false
}

pub fn focused(_a: &App) {}

pub fn forget(_win: isize) {}
