//! `math.Rect` — an axis-aligned box given by its four edges.
//!
//! ⚠️ **The edge-shifting family reproduces a Java argument-order bug.** [`Rect`]'s fields are
//! declared `left, up, right, down`, but `expand`, `horizontal_expand`, `vertical_expand`,
//! `with_left`, `move_horizontal` and friends all pass their arguments as
//! `(left-ish, right-ish, up-ish, down-ish)`. The result is that those methods swap the middle two
//! edges. [`Rect::of_absolute`], [`Rect::is_collide`], [`Rect::unions`] and [`Rect::intersects`]
//! are unaffected — they name their arguments correctly — and so is everything the layout does with
//! a rect it was handed rather than one it derived.
//!
//! Kept as-is on purpose: this is a port, and a caller that has learned around the quirk would be
//! broken by fixing it. Say the word and it becomes `Rect(left - x, up - y, right + x, down + y)`.

use serde::{Deserialize, Serialize};

use super::{Position, Size};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Rect {
    pub left: i32,
    pub up: i32,
    pub right: i32,
    pub down: i32,
}

impl Rect {
    pub const ZERO: Rect = Rect {
        left: 0,
        up: 0,
        right: 0,
        down: 0,
    };

    pub const fn of_absolute(left: i32, up: i32, right: i32, down: i32) -> Self {
        Self {
            left,
            up,
            right,
            down,
        }
    }

    /// Edges from an origin and an extent.
    pub const fn of_relative(left: i32, up: i32, width: i32, height: i32) -> Self {
        Self {
            left,
            up,
            right: left + width,
            down: up + height,
        }
    }

    pub const fn of(position: Position, size: Size) -> Self {
        Self {
            left: position.x,
            up: position.y,
            right: position.x + size.width,
            down: position.y + size.height,
        }
    }

    // ---- corners and edge points ----

    pub const fn to_left_up(&self) -> Position {
        Position::of(self.left, self.up)
    }
    pub const fn to_left_center(&self) -> Position {
        Position::of(self.left, (self.up + self.down) / 2)
    }
    pub const fn to_left_down(&self) -> Position {
        Position::of(self.left, self.down)
    }
    pub const fn to_down_center(&self) -> Position {
        Position::of((self.left + self.right) / 2, self.down)
    }
    pub const fn to_right_down(&self) -> Position {
        Position::of(self.right, self.down)
    }
    pub const fn to_right_center(&self) -> Position {
        Position::of(self.right, (self.up + self.down) / 2)
    }
    pub const fn to_right_up(&self) -> Position {
        Position::of(self.right, self.up)
    }
    pub const fn to_up_center(&self) -> Position {
        Position::of((self.left + self.right) / 2, self.up)
    }

    pub const fn up_and(&self, x: i32) -> Position {
        Position::of(x, self.up)
    }
    pub const fn right_and(&self, y: i32) -> Position {
        Position::of(self.right, y)
    }
    pub const fn down_and(&self, x: i32) -> Position {
        Position::of(x, self.down)
    }
    pub const fn left_and(&self, y: i32) -> Position {
        Position::of(self.left, y)
    }

    // ---- expansion (see the module note about the argument order) ----

    pub fn expand(&self, expand: i32) -> Rect {
        self.expand_xy(expand, expand)
    }

    pub fn expand_xy(&self, x: i32, y: i32) -> Rect {
        Rect::of_absolute(self.left - x, self.right + x, self.up - y, self.down + y)
    }

    pub fn horizontal_expand(&self, x: i32) -> Rect {
        self.expand_xy(x, 0)
    }

    pub fn horizontal_expand_lr(&self, left: i32, right: i32) -> Rect {
        Rect::of_absolute(self.left - left, self.right + right, self.up, self.down)
    }

    pub fn vertical_expand(&self, y: i32) -> Rect {
        self.expand_xy(0, y)
    }

    pub fn vertical_expand_ud(&self, up: i32, down: i32) -> Rect {
        Rect::of_absolute(self.left, self.right, self.up - up, self.down + down)
    }

    pub fn expand_left(&self, expand: i32) -> Rect {
        Rect::of_absolute(self.left - expand, self.right, self.up, self.down)
    }

    pub fn expand_right(&self, expand: i32) -> Rect {
        Rect::of_absolute(self.left, self.right + expand, self.up, self.down)
    }

    pub fn expand_up(&self, expand: i32) -> Rect {
        Rect::of_absolute(self.left, self.right, self.up - expand, self.down)
    }

    pub fn expand_down(&self, expand: i32) -> Rect {
        Rect::of_absolute(self.left, self.right, self.up, self.down + expand)
    }

    // ---- measurement ----

    pub const fn width(&self) -> i32 {
        self.right - self.left
    }
    pub const fn height(&self) -> i32 {
        self.down - self.up
    }
    pub const fn width_center(&self) -> i32 {
        (self.right + self.left) / 2
    }
    pub const fn height_center(&self) -> i32 {
        (self.down + self.up) / 2
    }
    pub const fn size(&self) -> Size {
        Size::of(self.width(), self.height())
    }

    // ---- single-edge replacement ----

    pub const fn with_left(&self, left: i32) -> Rect {
        Rect::of_absolute(left, self.right, self.up, self.down)
    }
    pub const fn with_right(&self, right: i32) -> Rect {
        Rect::of_absolute(self.left, right, self.up, self.down)
    }
    pub const fn with_up(&self, up: i32) -> Rect {
        Rect::of_absolute(self.left, self.right, up, self.down)
    }
    pub const fn with_down(&self, down: i32) -> Rect {
        Rect::of_absolute(self.left, self.right, self.up, down)
    }

    pub const fn with_left_fixed_width(&self, width: i32) -> Rect {
        Rect::of_absolute(self.left, self.left + width, self.up, self.down)
    }
    pub const fn with_right_fixed_width(&self, width: i32) -> Rect {
        Rect::of_absolute(self.right - width, self.right, self.up, self.down)
    }
    pub const fn with_up_fixed_height(&self, height: i32) -> Rect {
        Rect::of_absolute(self.left, self.right, self.up, self.up + height)
    }
    pub const fn with_down_fixed_height(&self, height: i32) -> Rect {
        Rect::of_absolute(self.left, self.right, self.down - height, self.down)
    }

    // ---- movement ----

    pub const fn move_horizontal(&self, delta: i32) -> Rect {
        Rect::of_absolute(self.left + delta, self.right + delta, self.up, self.down)
    }
    pub const fn move_vertical(&self, delta: i32) -> Rect {
        Rect::of_absolute(self.left, self.right, self.up + delta, self.down + delta)
    }
    pub const fn move_xy(&self, delta_x: i32, delta_y: i32) -> Rect {
        Rect::of_absolute(
            self.left + delta_x,
            self.right + delta_x,
            self.up + delta_y,
            self.down + delta_y,
        )
    }
    pub const fn move_position(&self, delta: Position) -> Rect {
        self.move_xy(delta.x, delta.y)
    }
    pub const fn move_size(&self, size: Size) -> Rect {
        self.move_xy(size.width, size.height)
    }

    // ---- relations ----

    /// Overlap test. Strict on every side, so two rects sharing an edge do not collide.
    pub const fn is_collide(&self, other: Rect) -> bool {
        self.left < other.right
            && self.right > other.left
            && self.up < other.down
            && self.down > other.up
    }

    /// The smallest box containing both.
    pub fn unions(&self, other: Rect) -> Rect {
        Rect::of_absolute(
            self.left.min(other.left),
            self.up.min(other.up),
            self.right.max(other.right),
            self.down.max(other.down),
        )
    }

    /// The overlap, which may be inverted when they miss.
    pub fn intersects(&self, other: Rect) -> Rect {
        Rect::of_absolute(
            self.left.max(other.left),
            self.up.max(other.up),
            self.right.min(other.right),
            self.down.min(other.down),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn constructors_agree_on_the_same_box() {
        let a = Rect::of_absolute(2, 3, 10, 20);
        let b = Rect::of_relative(2, 3, 8, 17);
        let c = Rect::of(Position::of(2, 3), Size::of(8, 17));
        assert_eq!(a, b);
        assert_eq!(a, c);
        assert_eq!(a.width(), 8);
        assert_eq!(a.height(), 17);
    }

    #[test]
    fn corners_land_on_the_edges() {
        let rect = Rect::of_absolute(0, 0, 10, 20);
        assert_eq!(rect.to_left_up(), Position::of(0, 0));
        assert_eq!(rect.to_right_down(), Position::of(10, 20));
        assert_eq!(rect.to_left_center(), Position::of(0, 10));
        assert_eq!(rect.to_up_center(), Position::of(5, 0));
        assert_eq!(rect.width_center(), 5);
        assert_eq!(rect.height_center(), 10);
    }

    #[test]
    fn collision_is_strict_at_shared_edges() {
        let a = Rect::of_absolute(0, 0, 10, 10);
        assert!(a.is_collide(Rect::of_absolute(5, 5, 15, 15)));
        assert!(!a.is_collide(Rect::of_absolute(10, 0, 20, 10)));
        assert_eq!(a.unions(Rect::of_absolute(5, 5, 15, 15)), Rect::of_absolute(0, 0, 15, 15));
        assert_eq!(a.intersects(Rect::of_absolute(5, 5, 15, 15)), Rect::of_absolute(5, 5, 10, 10));
    }

    /// Same quirk as [`Rect::expand`]: `move` hands `(left+dx, right+dx, up+dy, down+dy)` to a
    /// `(left, up, right, down)` constructor, so a horizontal move lands on `up`/`right`.
    #[test]
    fn movement_translates_every_edge() {
        let rect = Rect::of_absolute(0, 0, 4, 4);
        assert_eq!(rect.move_xy(3, -1), Rect::of_absolute(3, 7, -1, 3));
        assert_eq!(rect.move_horizontal(2), Rect::of_absolute(2, 6, 0, 4));
        assert_eq!(rect.move_vertical(2), Rect::of_absolute(0, 4, 2, 6));
    }

    /// Pins the Java quirk: `expand` hands `(left, right, up, down)` to a `(left, up, right, down)`
    /// constructor, so the middle edges swap. If this ever changes, the Java did too.
    #[test]
    fn expansion_reproduces_the_java_argument_order() {
        let rect = Rect::of_absolute(0, 0, 10, 20);
        assert_eq!(rect.expand(1), Rect::of_absolute(-1, 11, -1, 21));
        assert_eq!(rect.expand_left(2), Rect::of_absolute(-2, 10, 0, 20));
        assert_eq!(rect.horizontal_expand(3), Rect::of_absolute(-3, 13, 0, 20));
    }
}