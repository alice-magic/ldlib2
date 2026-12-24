//! `math.Size` — an integer width and height.

use serde::{Deserialize, Serialize};

use super::Position;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Size {
    pub width: i32,
    pub height: i32,
}

impl Size {
    pub const ZERO: Size = Size { width: 0, height: 0 };

    pub const fn of(width: i32, height: i32) -> Self {
        Self { width, height }
    }

    /// `Size.add(Position)` — the Java names the position overload `add` as well, which reads as
    /// though it grew from a position; it only ever copies the two components across.
    pub fn from_position(position: Position) -> Size {
        Size::of(position.x, position.y)
    }

    pub fn add_wh(self, width: i32, height: i32) -> Size {
        Size::of(self.width + width, self.height + height)
    }

    pub fn subtract(self, other: Size) -> Size {
        Size::of(self.width - other.width, self.height - other.height)
    }

    pub fn add_width(self, width: i32) -> Size {
        Size::of(self.width + width, self.height)
    }

    pub fn add_height(self, height: i32) -> Size {
        Size::of(self.width, self.height + height)
    }
}

/// `Size.add(Size)` in the Java. Spelled as the operator here: a method called `add` that takes
/// `self` by value reads as though it were the trait implementation and never quite is.
impl std::ops::Add for Size {
    type Output = Size;

    fn add(self, other: Self) -> Self {
        Size::of(self.width + other.width, self.height + other.height)
    }
}

impl std::fmt::Display for Size {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}x{}", self.width, self.height)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_grow_and_shrink() {
        assert_eq!(Size::ZERO + Size::of(2, 3), Size::of(2, 3));
        assert_eq!(Size::of(9, 9).subtract(Size::of(2, 3)), Size::of(7, 6));
        assert_eq!(Size::of(1, 1).add_width(4), Size::of(5, 1));
        assert_eq!(Size::of(1, 1).add_height(4), Size::of(1, 5));
        assert_eq!(Size::from_position(Position::of(6, 7)), Size::of(6, 7));
        assert_eq!(Size::of(3, 4).to_string(), "3x4");
    }
}