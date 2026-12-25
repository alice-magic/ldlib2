//! `uitest.capture` — what a UI looked like at some moment.
//!
//! In Java that is a picture, read back from the graphics card. There is no card here, and drawing belongs to
//! whoever has one. What there is without it is the walk that would draw: [`ModularUI::draw`] calls for each
//! element that can be seen, from back to front, with its place on the screen. So a [`Capture`] is that list,
//! with what each element said and which states it was in. It answers what somebody looks at a picture of a
//! failed step for, whether the thing is there, where, and what it says, and unlike a picture two of them can
//! be compared.
//!
//! What it does not hold is colours and textures: a capture is the same before and after a theme. A host that
//! wants pictures draws in [`run_shown`](super::run_shown), which shows it every frame.
//!
//! # What was dropped
//!
//! - `CaptureRequest`. It puts a capture off by a frame, for a step runs after the frame it would show.
//!   Here the step turns a frame and then looks.
//! - The kind `SURFACE`, for a UI in a window of its own: [`Capture::of`] takes any.
//! - Files. A capture is JSON, and in the report.

use glam::{Mat4, Vec2};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::game::Stage;
use super::target::{bounds_of, path_of, project, state_of};
use crate::gui::ui::widget::{DrawPhase, ModularUI, UIElement};
use crate::math::Rect;
use crate::nodegraph::gui::Area;

/// How much around an element is in its capture.
const PADDING: f32 = 2.0;

/// [`Area`], as a file has it.
#[derive(Serialize, Deserialize)]
#[serde(remote = "Area")]
pub(super) struct AreaJson {
    min: Vec2,
    max: Vec2,
}

/// `CaptureRequest.Kind`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "UPPERCASE")]
pub enum CaptureKind {
    /// Of the whole screen.
    #[default]
    Full,
    /// Of what is where an element is.
    Element,
    /// Of the whole screen, because a step failed.
    Error,
}

/// An element in a [`Capture`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CapturedElement {
    /// See [`path_of`].
    pub path: String,
    /// Where it is seen, though something else may clip it or be in front.
    #[serde(with = "AreaJson")]
    pub area: Area,
    /// Its value, if it has one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<Value>,
    /// `__hovered__`, `__focused__` and their likes.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub state: Vec<String>,
}

/// `RunReport.CaptureRef` and the picture it names.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Capture {
    /// What it is of.
    pub kind: CaptureKind,
    /// What the scenario calls it.
    pub label: String,
    /// What was drawn, from back to front.
    pub elements: Vec<CapturedElement>,
}

impl Capture {
    /// `FrameCapture.grab` — of all that can be seen of `ui`.
    pub fn of(stage: &Stage, ui: &ModularUI, label: &str) -> Self {
        let screen = ui.screen();
        let viewport = Rect::of_absolute(0, 0, screen.width, screen.height);
        let mut elements = Vec::new();
        ui.draw(Mat4::IDENTITY, viewport, &mut |phase, element, frame| {
            if phase == DrawPhase::Begin {
                elements.push(CapturedElement {
                    path: path_of(element),
                    area: project(&frame.pose, frame.position, frame.size),
                    value: stage.value(element),
                    state: state_of(element),
                });
            }
        });
        Self {
            kind: CaptureKind::Full,
            label: label.to_owned(),
            elements,
        }
    }

    /// The same, called something else.
    pub(super) fn kind(self, kind: CaptureKind) -> Self {
        Self { kind, ..self }
    }

    /// `FrameCapture.crop` — only what is where `element` is, or in front of it or behind. `None` when that
    /// is off the screen.
    pub fn crop(&self, element: &UIElement) -> Option<Self> {
        let screen = element.ui()?.screen();
        let screen = Vec2::new(screen.width as f32, screen.height as f32);
        let area = bounds_of(element).grown(PADDING);
        if !area.overlaps(Area::new(Vec2::ZERO, screen)) {
            return None;
        }
        let elements = self.elements.iter().filter(|own| own.area.overlaps(area));
        Some(Self {
            kind: CaptureKind::Element,
            label: self.label.clone(),
            elements: elements.cloned().collect(),
        })
    }

    /// `suspect` — nothing was drawn at all, which is seldom what somebody wanted to look at.
    pub fn is_blank(&self) -> bool {
        self.elements.is_empty()
    }

    /// The first element whose path ends in `end`, `button#go:0`.
    pub fn find(&self, end: &str) -> Option<&CapturedElement> {
        self.elements.iter().find(|own| own.path.ends_with(end))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::math::Size;
    use serde_json::json;
    use std::time::Instant;

    fn open(stage: &Stage, xml: &str) -> ModularUI {
        let ui = ModularUI::new(stage.load(xml).unwrap(), Instant::now());
        ui.init(Size::of(100, 100));
        ui
    }

    #[test]
    fn a_capture_holds_what_is_seen_and_what_it_says() {
        let stage = Stage::new(());
        let ui = open(
            &stage,
            r#"<ui><root id="root" style="width: 100; height: 100">
                <toggle id="on" style="width: 50; height: 10"/>
                <element id="hidden" style="width: 50; height: 10" visible="false"/>
                <element id="below" style="width: 50; height: 10; top: 500"/>
            </root></ui>"#,
        );
        ui.mouse_moved(Vec2::splat(5.0));
        let capture = Capture::of(&stage, &ui, "all");
        assert!(!capture.is_blank());
        assert!(capture.elements[0].path.starts_with("/element#root"));
        let toggle = capture.elements.iter().find(|own| own.value.is_some());
        let toggle = toggle.unwrap();
        assert!(toggle.path.contains("toggle#on"));
        assert_eq!(toggle.value, Some(json!(false)));
        assert_eq!(toggle.area, Area::new(Vec2::ZERO, Vec2::new(50.0, 10.0)));
        assert_eq!(toggle.state, ["__hovered__"]);
        let is_there = |id: &str| capture.elements.iter().any(|own| own.path.contains(id));
        assert!(!is_there("#hidden") && !is_there("#below"));

        let saved = serde_json::to_value(&capture).unwrap();
        assert_eq!(saved["kind"], "FULL");
        assert_eq!(serde_json::from_value::<Capture>(saved).unwrap(), capture);
    }

    #[test]
    fn a_crop_is_of_what_is_there_and_not_of_what_is_in_it() {
        let stage = Stage::new(());
        let ui = open(
            &stage,
            r#"<ui><root id="root" style="width: 100; height: 100">
                <element id="a" style="width: 20; height: 20"/>
                <element id="b" style="width: 20; height: 20; top: 50"/>
                <element id="out" style="position: absolute; left: 500; width: 9; height: 9"/>
            </root></ui>"#,
        );
        let full = Capture::of(&stage, &ui, "a");
        let crop = full.crop(&ui.find("a").unwrap()).unwrap();
        assert_eq!(crop.kind, CaptureKind::Element);
        assert!(crop.find("#a:0").is_some() && crop.find("#root:0").is_some());
        assert!(crop.find("#b:1").is_none());
        assert_eq!(full.crop(&ui.find("out").unwrap()), None);
        assert_eq!(full.crop(&stage.load("<ui/>").unwrap().root), None);
    }

    #[test]
    fn a_closed_ui_is_blank() {
        let stage = Stage::new(());
        let ui = open(&stage, r#"<ui><root/></ui>"#);
        ui.close();
        assert!(Capture::of(&stage, &ui, "").is_blank());
    }
}
