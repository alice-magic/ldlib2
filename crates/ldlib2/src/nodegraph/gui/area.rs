//! A box on the canvas. Java has a `Vector4f` for it, of a position and a size, and says so in a comment
//! at every method that takes one. [`math::Rect`](crate::math::Rect) counts in whole pixels, and a
//! canvas can be zoomed.

use glam::Vec2;

/// `Vector4f`, where it is a box.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Area {
    /// The corner up left.
    pub min: Vec2,
    /// The corner down right.
    pub max: Vec2,
}

impl Area {
    /// The box at `position` of this `size`.
    pub fn new(position: Vec2, size: Vec2) -> Self {
        Self {
            min: position,
            max: position + size,
        }
    }

    /// The box around these points. `None` when there are none.
    pub fn around(points: impl IntoIterator<Item = Vec2>) -> Option<Self> {
        let boxes = points.into_iter().map(|at| Self { min: at, max: at });
        boxes.reduce(Self::union)
    }

    /// `width` and `height`.
    pub fn size(self) -> Vec2 {
        self.max - self.min
    }

    /// The middle.
    pub fn center(self) -> Vec2 {
        self.min.midpoint(self.max)
    }

    /// The box around both.
    pub fn union(self, other: Self) -> Self {
        Self {
            min: self.min.min(other.min),
            max: self.max.max(other.max),
        }
    }

    /// This box, elsewhere.
    pub fn moved(self, by: Vec2) -> Self {
        Self {
            min: self.min + by,
            max: self.max + by,
        }
    }

    /// This box, that much larger on every side.
    pub fn grown(self, by: f32) -> Self {
        Self {
            min: self.min - by,
            max: self.max + by,
        }
    }

    /// `UIElement.isOverlapping`. Boxes that only touch do not overlap.
    pub fn overlaps(self, other: Self) -> bool {
        self.min.cmplt(other.max).all() && self.max.cmpgt(other.min).all()
    }

    /// Whether `point` is in it, or on its edge.
    pub fn contains(self, point: Vec2) -> bool {
        point.cmpge(self.min).all() && point.cmple(self.max).all()
    }

    /// Whether all of `other` is in it.
    pub fn covers(self, other: Self) -> bool {
        self.contains(other.min) && self.contains(other.max)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn boxes_that_touch_do_not_overlap() {
        let area = Area::new(Vec2::ZERO, Vec2::splat(10.0));
        assert!(area.overlaps(Area::new(Vec2::splat(9.0), Vec2::ONE)));
        assert!(!area.overlaps(Area::new(Vec2::new(10.0, 0.0), Vec2::ONE)));
        assert!(area.contains(Vec2::splat(10.0)) && area.covers(area));
        assert!(!area.covers(area.grown(1.0)) && area.grown(1.0).covers(area));
    }

    #[test]
    fn a_box_is_drawn_around_points() {
        assert_eq!(Area::around([]), None);
        let points = [
            Vec2::new(3.0, 8.0),
            Vec2::new(-1.0, 9.0),
            Vec2::new(0.0, 2.0),
        ];
        let area = Area::around(points).unwrap();
        assert_eq!(area, Area::new(Vec2::new(-1.0, 2.0), Vec2::new(4.0, 7.0)));
        assert_eq!(area.center(), Vec2::new(1.0, 5.5));
    }
}
