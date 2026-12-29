//! Drag-and-drop onto the bar and pill (Linux adapter).

/// What is being dragged, as far as it matters to us.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Load {
    Files,
    Programs,
    Pictures,
    Text,
    Other,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Does {
    Copy,
    Link,
    Move,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hint {
    pub does: Does,
    pub text: String,
}

pub fn hint(_h: Option<Hint>) {}

pub fn accept(_win: isize) {}

pub fn refuse(_win: isize) {}
