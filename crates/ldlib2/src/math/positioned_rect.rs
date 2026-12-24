//! `math.PositionedRect` — a [`Position`] plus a [`Size`], the form the layout works in.
//!
//! Unlike [`Rect`](super::Rect) it carries no argument-order quirk: the two halves are named fields
//! and every constructor says which is which.

use serde::{Deserialize, Serialize};

use super::{Position, Size};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct PositionedRect {
    pub position: Position,
    pub size: Size,
}

impl PositionedRect {
    pub const fn of(position: Position, size: Size) -> Self {
        Self { position, size }
    }

    pub const fn of_wh(x: i32, y: i32, width: i32, height: i32) -> Self {
        Self {
            position: Position::of(x, y),
            size: Size::of(width, height),
        }
    }

    /// Normalises two corners into an origin and an extent, so a drag started below-right of where
    /// it ends up still describes the same box.
    pub fn of_corners(pos1: Position, pos2: Position) -> Self {
        let position = Position::of(pos1.x.min(pos2.x), pos1.y.min(pos2.y));
        let size = Size::of(
            pos1.x.max(pos2.x) - position.x,
            pos1.y.max(pos2.y) - position.y,
        );
        Self { position, size }
    }

    /// Inclusive on every side, so a point exactly on the edge counts as inside.
    pub const fn intersects_position(&self, other: Position) -> bool {
        self.position.x <= other.x
            && self.position.y <= other.y
            && self.position.x + self.size.width >= other.x
            && self.position.y + self.size.height >= other.y
    }

    /// The Java tests its own four corner-ish points against the other rect rather than doing the
    /// interval overlap algebra, which misses a box that strictly contains this one only when
    /// neither has zero extent. Reproduced as written.
    pub const fn intersects(&self, other: PositionedRect) -> bool {
        self.intersects_position(other.position)
            || self.intersects_position(
                other
                    .position
                    .add_xy(other.size.width, other.size.height),
            )
            || self.intersects_position(other.position.add_x(other.size.width))
            || self.intersects_position(other.position.add_y(other.size.height))
    }
}

impl std::fmt::Display for PositionedRect {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "PositionedRect[position={}, size={}]", self.position, self.size)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn corners_normalise_into_an_origin_and_extent() {
        let rect = PositionedRect::of_corners(Position::of(9, 7), Position::of(3, 1));
        assert_eq!(rect.position, Position::of(3, 1));
        assert_eq!(rect.size, Size::of(6, 6));
    }

    #[test]
    fn point_containment_is_inclusive() {
        let rect = PositionedRect::of_wh(0, 0, 10, 10);
        assert!(rect.intersects_position(Position::of(0, 0)));
        assert!(rect.intersects_position(Position::of(10, 10)));
        assert!(!rect.intersects_position(Position::of(11, 0)));
    }

    #[test]
    fn two_boxes_overlap() {
        let a = PositionedRect::of_wh(0, 0, 10, 10);
        assert!(a.intersects(PositionedRect::of_wh(5, 5, 10, 10)));
        assert!(!a.intersects(PositionedRect::of_wh(20, 20, 5, 5)));
    }
}