//! `wiget/` — the things on the canvas that are not part of the graph: a mat to put nodes on, and a
//! note.
//!
//! Both are plain values, edited by [`GraphModel::edit_placemat`](super::GraphModel::edit_placemat)
//! and [`edit_sticky_note`](super::GraphModel::edit_sticky_note).
//!
//! **Deviation.** A colour is an `Option`, where Java has one with a flag beside it. A placemat in
//! Java starts out in one colour and goes back to another when its colour is reset; `None` is the one
//! it starts in.

use glam::Vec2;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use super::element::{Capabilities, ChangeHints, Edited};

/// `PlacematModel` — a coloured area behind the nodes on it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct PlacematModel {
    /// `uid`.
    pub uid: Uuid,
    /// `position`.
    pub position: Vec2,
    /// `size`.
    pub size: Vec2,
    /// `name`.
    pub name: String,
    /// `elementColor`, when the user chose one.
    #[serde(rename = "elementColor", skip_serializing_if = "Option::is_none")]
    pub color: Option<i32>,
    /// `zOrder`.
    pub z_order: i32,
    /// `capabilities`.
    #[serde(skip)]
    pub capabilities: Capabilities,
}

impl Default for PlacematModel {
    fn default() -> Self {
        type C = Capabilities;
        Self {
            uid: Uuid::new_v4(),
            position: Vec2::ZERO,
            size: Vec2::new(200.0, 150.0),
            name: "Placemat".into(),
            color: None,
            z_order: 0,
            capabilities: C::DECLARATION
                .without(C::DROPPABLE)
                .with(C::MOVABLE)
                .with(C::RESIZABLE)
                .with(C::COLORABLE)
                .with(C::ASCENDABLE),
        }
    }
}

impl PlacematModel {
    /// The colour without one of the user's.
    pub const DEFAULT_COLOR: i32 = 0x9060_6AEE_u32 as i32;

    /// `getElementColor`.
    pub fn color(&self) -> i32 {
        self.color.unwrap_or(Self::DEFAULT_COLOR)
    }

    /// Whether a node at `position` lies on the mat. All of it has to when its `size` is known.
    pub fn contains(&self, position: Vec2, size: Option<Vec2>) -> bool {
        let far = position + size.unwrap_or_default();
        position.cmpge(self.position).all() && far.cmple(self.position + self.size).all()
    }
}

impl Edited for PlacematModel {
    fn restrain(&mut self, before: &Self) {
        self.uid = before.uid;
        if !before.capabilities.has(Capabilities::MOVABLE) {
            self.position = before.position;
        }
    }

    fn changes_since(&self, before: &Self) -> ChangeHints {
        let layout = self.position != before.position || self.size != before.size;
        let style = self.color != before.color || self.z_order != before.z_order;
        ChangeHints::LAYOUT
            .when(layout)
            .union(ChangeHints::STYLE.when(style))
            .union(ChangeHints::DATA.when(self.name != before.name))
    }
}

/// `StickyNoteModel` — a piece of text.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct StickyNoteModel {
    /// `uid`.
    pub uid: Uuid,
    /// `position`.
    pub position: Vec2,
    /// `size`.
    pub size: Vec2,
    /// `content`.
    pub content: String,
    /// `elementColor`, when the user chose one.
    #[serde(rename = "elementColor", skip_serializing_if = "Option::is_none")]
    pub color: Option<i32>,
    /// `fontSize`.
    pub font_size: i32,
    /// `collapsed`.
    pub collapsed: bool,
    /// `capabilities`.
    #[serde(skip)]
    pub capabilities: Capabilities,
}

impl Default for StickyNoteModel {
    fn default() -> Self {
        type C = Capabilities;
        Self {
            uid: Uuid::new_v4(),
            position: Vec2::ZERO,
            size: Vec2::new(150.0, 100.0),
            content: String::new(),
            color: None,
            font_size: 11,
            collapsed: false,
            capabilities: C::PLACEHOLDER
                .with(C::MOVABLE)
                .with(C::RESIZABLE)
                .with(C::COLORABLE)
                .with(C::COPIABLE),
        }
    }
}

impl StickyNoteModel {
    /// `getDefaultColor`.
    pub const DEFAULT_COLOR: i32 = 0xFFFF_EB3B_u32 as i32;

    /// `getElementColor`.
    pub fn color(&self) -> i32 {
        self.color.unwrap_or(Self::DEFAULT_COLOR)
    }
}

impl Edited for StickyNoteModel {
    fn restrain(&mut self, before: &Self) {
        self.uid = before.uid;
        if !before.capabilities.has(Capabilities::MOVABLE) {
            self.position = before.position;
        }
    }

    fn changes_since(&self, before: &Self) -> ChangeHints {
        let layout = self.position != before.position
            || self.size != before.size
            || self.collapsed != before.collapsed;
        let style = self.color != before.color || self.font_size != before.font_size;
        ChangeHints::LAYOUT
            .when(layout)
            .union(ChangeHints::STYLE.when(style))
            .union(ChangeHints::DATA.when(self.content != before.content))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_node_is_on_the_mat_when_all_of_it_is() {
        let mat = PlacematModel::default();
        assert!(mat.contains(Vec2::new(150.0, 100.0), None));
        let size = Some(Vec2::new(60.0, 10.0));
        assert!(
            !mat.contains(Vec2::new(150.0, 100.0), size),
            "it sticks out"
        );
        assert!(mat.contains(Vec2::new(140.0, 100.0), size), "just fits");
        assert!(!mat.contains(Vec2::new(-1.0, 0.0), None));
    }

    #[test]
    fn a_default_colour_is_not_saved() {
        let note = StickyNoteModel::default();
        let saved = serde_json::to_value(&note).unwrap();
        assert!(saved.get("elementColor").is_none());
        let back: StickyNoteModel = serde_json::from_value(saved).unwrap();
        assert_eq!(back, note);
        assert_eq!(back.color(), StickyNoteModel::DEFAULT_COLOR);
    }

    #[test]
    fn what_cannot_be_moved_stays() {
        let mut before = PlacematModel::default();
        before.capabilities = before.capabilities.without(Capabilities::MOVABLE);
        let mut after = before.clone();
        after.position = Vec2::ONE;
        after.size = Vec2::ONE;
        after.restrain(&before);
        assert_eq!((after.position, after.size), (Vec2::ZERO, Vec2::ONE));
        assert_eq!(after.changes_since(&before), ChangeHints::LAYOUT);
    }
}
