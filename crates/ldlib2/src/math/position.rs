//! `math.Position` — an integer point, the origin of a [`Rect`](crate::math::Rect) or a layout box.

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Position {
    pub x: i32,
    pub y: i32,
}

impl Position {
    pub const ORIGIN: Position = Position { x: 0, y: 0 };

    pub const fn of(x: i32, y: i32) -> Self {
        Self { x, y }
    }

    pub const fn add(self, other: Position) -> Position {
        Position::of(self.x + other.x, self.y + other.y)
    }

    pub const fn add_xy(self, x: i32, y: i32) -> Position {
        Position::of(self.x + x, self.y + y)
    }

    pub const fn subtract(self, other: Position) -> Position {
        Position::of(self.x - other.x, self.y - other.y)
    }

    pub const fn add_x(self, x: i32) -> Position {
        Position::of(self.x + x, self.y)
    }

    pub const fn add_y(self, y: i32) -> Position {
        Position::of(self.x, self.y + y)
    }

    /// `Position.vec2()` — the float form the layout code works in.
    pub fn vec2(self) -> glam::Vec2 {
        glam::Vec2::new(self.x as f32, self.y as f32)
    }
}

impl std::fmt::Display for Position {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Position[x={}, y={}]", self.x, self.y)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn positions_move_and_compare() {
        assert_eq!(Position::ORIGIN.add(Position::of(3, -4)), Position::of(3, -4));
        assert_eq!(Position::of(5, 5).subtract(Position::of(2, 9)), Position::of(3, -4));
        assert_eq!(Position::of(1, 1).add_x(4), Position::of(5, 1));
        assert_eq!(Position::of(1, 1).add_y(4), Position::of(1, 5));
        assert_eq!(Position::of(2, 3).vec2(), glam::Vec2::new(2.0, 3.0));
    }
}