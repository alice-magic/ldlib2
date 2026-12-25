//! Java's `test/ui/`, with `test/StyleUserLayerTest`, `test/UIElementTreeTest` and the scenarios of
//! `test/uitest/` that are about widgets.
//!
//! Twenty-two of these are game tests, which assert something. Most of the rest is screens that somebody opens
//! and looks at, or scenarios that take pictures of them. A scenario's assertions are made here as they are
//! there, through [`uitest`](ldlib2::uitest); of a demo, what it exists to show is said as one.
//!
//! # Where each went
//!
//! | File | Java |
//! |---|---|
//! | [`graph`] | `GraphViewGridTest`, `GraphViewLodTest`, `TestGraphView` |
//! | [`values`] | `SliderTest`, `UIElementRegistryTest` |
//! | [`styles`] | `StyleUserLayerTest`, `UIElementTreeTest`, `TestLSS`, `TestBuiltinStyles`, `TestAnimation`, `TestDoc` |
//! | [`scrolling`] | `TestOverflow`, `TestSlots`, `ScrollerAdaptiveSize`, `ScrollerShiftAxis`, `TextFieldScroll` |
//! | [`trees`] | `TreeListArrow`, `TreeListRediff` |
//! | [`menus`] | `MenuCloseFocus`, `MenuSubmenuOverlap`, the menu of `TestElements` |
//! | [`config`] | `TestConfigurators`, `TestSerialization`, `DoubleVectorConfigurator` |
//! | [`gallery`] | `TestComponentExamples`, the rest of `TestElements`, `WikiComponentGallery`, `WikiComponentSpecial`, `ThemeGallery` |
//! | [`demos`] | `TestUIEvent`, `TestSelectorInitialValue`, `TestContainerInput`, `TestSync`, `TestMCP`, with `SelectorInitialValue`, `ContainerInput` and `SnakeHud` |
//! | [`panels`] | `FileDialogPaths`, `WindowTooltipBounds`, and the three `UIDebugger` scenarios |
//! | [`walks`] | `UISubtreeCulling`, `UILayoutCache` |
//!
//! By what goes wrong together, and not a file for each class, many of which would hold one test.
//!
//! # What was dropped
//!
//! - **Pixels.** `UIBatchingEquivalenceScenario`, `UIBatchingShaderPackScenario`, `TestFontRendering`,
//!   `TestRenderOperation`, `TestLDShaderInstance`, the crosshair of `UIDebuggerWindowScenario` and the
//!   pictures of every gallery. This crate makes a list of vertices, and nobody draws them. They would have
//!   caught a shader that is wrong, state left behind by somebody else's draw, and text that is blurred or
//!   falls back to boxes. That batching changes no order is `rendering::batch`'s to test, and it does.
//! - **`UIRenderBenchScenario`**, which measures and asserts nothing.
//! - **The world.** `TestScene` and what is in `TestSlots`, `TestMenuDoc` and `TestSync` of a player: which
//!   items may be taken from a slot or put there, a hand that fills a tank, a chest that is drawn open.
//! - **`gui.sync`**, which is not ported: the RPC events and messages of `TestSync` and what of `TestMenuDoc`
//!   and `TestSyncHooks` goes between two sides. They would have caught a value that is sent to the wrong one,
//!   or twice.
//! - **Windows of the system**: that one opens, is pinned, and is where it was when it is opened again. The
//!   last is `DebuggerWindowState`, tested where it is.
//! - `TestEditor`, `TestSceneEditor` and `TestGraphToolkit` only open an editor, which has tests of its own.
//!   `IMenuTest` and `IScreenTest` are how Java finds the others.
//!
//! The themes are resources, and only one of them is here: `dusk.lss`, as LDLib2 ships it.
//!
//! # Ignored tests
//!
//! Each asserts what the Java does where the port does something else, and says so in its reason.

use glam::Mat4;
use ldlib2::gui::ui::elements::Bindable;
use ldlib2::gui::ui::widget::{UI, UIElement, Widget};
use ldlib2::math::{Position, Rect};
use ldlib2::uitest::{Failure, RunConfig, Scenario, TestContext, run};

mod config;
mod demos;
mod gallery;
mod graph;
mod menus;
mod panels;
mod scrolling;
mod styles;
mod trees;
mod values;
mod walks;

/// Runs one scenario, and says everything that did not hold when it does not pass.
#[track_caller]
fn pass(name: &str, body: impl Fn(&mut TestContext) -> Result<(), Failure> + 'static) {
    let report = run(&RunConfig::default(), &[Scenario::new(name, "ui", body)]);
    assert!(report.is_pass(), "{}", report.summary());
}

/// The cast to an element class, for one that is known to be of it.
#[track_caller]
fn of<W: Widget>(element: &UIElement) -> &W {
    element.widget().expect("an element of another class")
}

/// `UI.of(root)`.
fn ui_of(root: &UIElement) -> UI {
    UI::new(root.clone(), Vec::new())
}

/// The value of a widget.
#[track_caller]
fn value<W: Bindable>(element: &UIElement) -> W::Value {
    of::<W>(element).value()
}

/// The elements that are drawn while the screen is.
fn drawn(t: &TestContext) -> Result<Vec<UIElement>, Failure> {
    let (ui, screen) = (t.require_ui()?, t.screen());
    let mut drawn = Vec::new();
    let viewport = Rect::of(Position::ORIGIN, screen);
    ui.draw(Mat4::IDENTITY, viewport, &mut |_, element, _| {
        if !drawn.contains(element) {
            drawn.push(element.clone());
        }
    });
    Ok(drawn)
}
