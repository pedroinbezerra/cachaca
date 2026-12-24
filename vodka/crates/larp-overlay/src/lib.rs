//! The in-game overlay, drawn on the processor: the notices at the top of
//! the picture ([`notice`]).
//!
//! A notice is a plain value that its owner fills in. It says how large it
//! is and draws itself into a [`Picture`] at any scale. Nothing here knows
//! about D3D12, windows, files or the game: `larp-gpu` blends the pictures
//! into the frame.
//!
//! Lengths are in design units: pixels of a 1280 x 720 picture.

pub mod canvas;
pub mod geometry;
pub mod notice;
pub mod text;
pub mod theme;
pub mod widgets;

pub use canvas::{Canvas, Picture};
pub use geometry::{Point, Rect, Size};
pub use notice::Notice;
pub use theme::{Rgb, Theme};

/// A number with its thousands separated: "3,798".
pub fn count(value: u64) -> String {
    let mut digits = value.to_string();
    let mut end = digits.len();
    while end > 3 {
        end -= 3;
        digits.insert(end, ',');
    }
    digits
}

/// A key and what it does: "F11", "Dismiss".
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeyHint {
    pub keys: Vec<String>,
    pub action: String,
}
