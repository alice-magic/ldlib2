//! `gui.ui.data`, the enums a style names — the keywords whose types belong to the widgets.
//!
//! [`PropertyRegistry`](super::super::style::properties::PropertyRegistry) lists their names and leaves
//! the types to whoever reads them. [`Axis`] is not one of them: it stands for the pairs of classes,
//! `Slider.Horizontal` and `Slider.Vertical` and so on, whose bodies are the same with `x` for `y`.

use glam::Vec2;
use taffy::FlexDirection;

use super::super::style::engine::LayoutStyle;
use super::super::style::values::{Length, StyleKeyword};

macro_rules! keyword_enums {
    ($($(#[$doc:meta])* $name:ident {
        $($(#[$note:meta])* $variant:ident = $text:literal,)*
    })*) => {$(
        $(#[$doc])*
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        pub enum $name { $($(#[$note])* $variant,)* }

        impl StyleKeyword for $name {
            const NAMES: &'static [&'static str] = &[$($text),*];
            const VALUES: &'static [Self] = &[$(Self::$variant),*];
        }
    )*};
}

keyword_enums! {
    /// `FillDirection` — where a progress bar starts. Its `getDrawn…` methods are for a texture that is
    /// cut off, which no widget here has.
    FillDirection {
        /// `LEFT_TO_RIGHT`.
        LeftToRight = "left-to-right",
        /// `RIGHT_TO_LEFT`.
        RightToLeft = "right-to-left",
        /// `UP_TO_DOWN`.
        UpToDown = "up-to-down",
        /// `DOWN_TO_UP`.
        DownToUp = "down-to-up",
        /// `ALWAYS_FULL`.
        AlwaysFull = "always-full",
    }
    /// `ScrollerMode` — the ways a view scrolls.
    ScrollerMode {
        /// `HORIZONTAL`.
        Horizontal = "horizontal",
        /// `VERTICAL`.
        Vertical = "vertical",
        /// `BOTH`.
        Both = "both",
    }
    /// `ScrollDisplay` — when a scroll bar is there.
    ScrollDisplay {
        /// `AUTO` — while there is something to scroll.
        Auto = "auto",
        /// `ALWAYS`.
        Always = "always",
        /// `NEVER`.
        Never = "never",
    }
    /// `VirtualItemHeightMode` — whether the rows of a virtual view are measured.
    VirtualItemHeightMode {
        /// `FIXED` — all are as high as estimated.
        Fixed = "fixed",
        /// `VARIABLE`.
        Variable = "variable",
    }
    /// `Horizontal`.
    Horizontal {
        /// `LEFT`.
        Left = "left",
        /// `CENTER`.
        Center = "center",
        /// `RIGHT`.
        Right = "right",
    }
    /// `Vertical`.
    Vertical {
        /// `TOP`.
        Top = "top",
        /// `CENTER`.
        Center = "center",
        /// `BOTTOM`.
        Bottom = "bottom",
    }
    /// `TextWrap` — what a text does that is wider than its element.
    TextWrap {
        /// `NONE` — it sticks out.
        None = "none",
        /// `WRAP` — it goes on in the next line.
        Wrap = "wrap",
        /// `ROLL` — it moves past.
        Roll = "roll",
        /// `HOVER_ROLL` — it does while the pointer is over it.
        HoverRoll = "hover-roll",
        /// `HIDE` — only the first line of what `WRAP` would make is shown.
        Hide = "hide",
    }
}

impl ScrollerMode {
    /// Whether a view of this mode scrolls along `axis`.
    pub fn scrolls(self, axis: Axis) -> bool {
        self == Self::Both
            || self
                == match axis {
                    Axis::Horizontal => Self::Horizontal,
                    Axis::Vertical => Self::Vertical,
                }
    }
}

/// Which way a slider, a scroller or a split view goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Axis {
    /// Along `x`.
    Horizontal,
    /// Along `y`.
    Vertical,
}

impl Axis {
    /// Either.
    pub(super) const BOTH: [Self; 2] = [Self::Horizontal, Self::Vertical];

    /// The part of `vector` along this axis.
    pub fn of(self, vector: Vec2) -> f32 {
        match self {
            Self::Horizontal => vector.x,
            Self::Vertical => vector.y,
        }
    }

    /// The flex direction that puts one thing after the other along this axis.
    pub(super) fn direction(self) -> FlexDirection {
        match self {
            Self::Horizontal => FlexDirection::Row,
            Self::Vertical => FlexDirection::Column,
        }
    }

    /// Sets the size along this axis.
    pub(super) fn set_length(self, layout: &LayoutStyle, length: impl Into<Length>) {
        match self {
            Self::Horizontal => layout.width(length),
            Self::Vertical => layout.height(length),
        };
    }

    /// Sets the size across it.
    pub(super) fn set_thickness(self, layout: &LayoutStyle, thickness: impl Into<Length>) {
        match self {
            Self::Horizontal => layout.height(thickness),
            Self::Vertical => layout.width(thickness),
        };
    }

    /// Sets how far from the start it is.
    pub(super) fn set_start(self, layout: &LayoutStyle, start: impl Into<Length>) {
        match self {
            Self::Horizontal => layout.left(start),
            Self::Vertical => layout.top(start),
        };
    }
}

#[cfg(test)]
mod tests {
    use super::super::super::style::properties::PropertyRegistry as P;
    use super::super::super::style::values::ValueKind;
    use super::*;

    #[test]
    fn the_names_are_those_the_properties_take() {
        let properties = P::with_builtins();
        for (id, names) in [
            (P::FILL_DIRECTION, FillDirection::NAMES),
            (P::SCROLLER_VIEW_MODE, ScrollerMode::NAMES),
            (P::SCROLLER_VERTICAL_DISPLAY, ScrollDisplay::NAMES),
            (P::VIRTUAL_ITEM_HEIGHT_MODE, VirtualItemHeightMode::NAMES),
            (P::HORIZONTAL_ALIGN, Horizontal::NAMES),
            (P::VERTICAL_ALIGN, Vertical::NAMES),
            (P::TEXT_WRAP, TextWrap::NAMES),
        ] {
            assert_eq!(
                properties.get(id).map(|property| property.kind()),
                Some(ValueKind::Keyword(names))
            );
        }
    }

    #[test]
    fn a_mode_scrolls_along_its_own_axis() {
        let scrolls =
            |mode: ScrollerMode| (mode.scrolls(Axis::Horizontal), mode.scrolls(Axis::Vertical));
        assert_eq!(scrolls(ScrollerMode::Horizontal), (true, false));
        assert_eq!(scrolls(ScrollerMode::Vertical), (false, true));
        assert_eq!(scrolls(ScrollerMode::Both), (true, true));
    }
}
