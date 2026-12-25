//! Java's second test tree, `src/test/` — 54 JUnit classes about one algorithm each, without a world, a window or
//! a game that runs. The other six suites here are its first, the scenarios of `src/main`.
//!
//! A file here is a class there, with the name in Rust's spelling: `LPAValueTest` is [`lpa_value`]. Each names the
//! Java tests its own come from, for several of those are often one table. [`files`] is no test but what those about
//! files share.
//!
//! # What is not repeated
//!
//! Much of this is asserted by the modules' own tests, some with Java's numbers. What is there is not here again,
//! and each file says what that is and where. Of these classes nothing was left:
//!
//! | Java | Where it is |
//! |---|---|
//! | `FileNodeTest` | `gui::ui::util`, "files" |
//! | `TextFormattingUtilTest` | `gui::ui::util::long_numbers_are_cut_short` |
//! | `ScenePickingTest` | `editor::ui::scene::objects::a_click_is_for_the_nearest_that_wants_it` |
//! | `EditorProjectStoreRecentTest` | `editor::ui::store`, but for three tests: see below |
//! | `GraphViewPreferencesTest` | `nodegraph::gui::preferences` |
//! | `GridAndForceLayoutTest`, `LayeredLayoutTest` | `nodegraph::gui::layout` and `layout::layered` |
//! | `WireRouterTest` | `nodegraph::gui::wire` |
//! | `RunConfigRecordingTest` | `uitest::config`, but for what is about encoding: see below |
//! | `AnimationHandOverTest` | `utils::animation`, "hand over" |
//!
//! # What was dropped
//!
//! - **`GlyphRasterizerTest`.** It has FreeType draw every glyph of a font at every size the engine asks for, and
//!   passes when the process is still alive: stb_truetype wrote past the end of its buffer at small ones. It also
//!   shows that stb is fine at 48. No rasteriser is here. Whoever has one gives the crate an
//!   [`OutlineFace`](ldlib2::client::font::source::OutlineFace), and a picture whose bytes are not as many as its
//!   pixels is no [`Bitmap`](ldlib2::client::font::field::Bitmap). It would catch a rasteriser that corrupts the
//!   heap, and belongs to the crate that has it.
//! - **`GraphViewLoggerApiTest`** asks by reflection whether `GraphView.refreshGraphLogger` is public. There is
//!   nothing to refresh: [`diagnostics`](ldlib2::nodegraph::GraphModel::diagnostics) works out what is wrong
//!   whenever it is asked. It would catch a mod that logs something by hand and cannot have it shown.
//! - Of `EditorProjectStoreRecentTest`, a list from before recent projects had a type: `legacyEntriesAre…`,
//!   `addingReplacesTheLegacyEntry…` and `clearingLeavesLegacyEntries…`. That is a file of NBT, which this store
//!   does not read, and none was ever written by it. They would catch a list that is empty after an update.
//! - Of `RunConfigRecordingTest`, the path of ffmpeg, the codec and the quality, for encoding is the host's, and
//!   that tests and recordings cannot share a run: there is one selection, and
//!   [`record_fps`](ldlib2::uitest::RunConfig::record_fps) says which it is. For the same reason a rate of 0 is not
//!   lifted to 1. It is no rate, and the run is one of tests, as `RunConfig::parse` says of every number that is
//!   none.
//!
//! Smaller ones are in their files.
//!
//! # What these found
//!
//! Three places where the port was not what Java is. Each is told in the file whose test it was, and fixed:
//! [`explicit_cubic_bezier_curve2`], [`gradient_color`] and [`video_clock`].

use ldlib2::gui::ui::style::values::{StyleValue, ValueKind};
use serde_json::json;

mod asset_search;
mod captions;
mod cursor_path;
mod dialog_file_default;
mod dimension_size_value;
mod dimension_value;
mod distance_transform;
mod explicit_cubic_bezier_curve2;
mod file_dialog_path;
mod files;
mod framing;
mod gradient_color;
mod graph_logger;
mod grid_auto_value;
mod grid_template_areas_value;
mod grid_template_value;
mod grid_value;
mod hierarchical_style_matcher;
mod key_chord;
mod key_display;
mod keymap;
mod keymap_persistence;
mod localized_number_text;
mod lp_size_value;
mod lpa_rect_value;
mod lpa_value;
mod pacing;
mod pack_assets_jar;
mod parallel_test_orchestrator;
mod perlin_noise;
mod project_type_default_save_file;
mod scene_walk;
mod sdf_rect_bounds;
mod shard_plan;
mod skyline_packer;
mod snap_engine;
mod stretch_in_intrinsic_layout;
mod stylesheet;
mod texture_value;
mod token_types;
mod transform2d_value;
mod ui_batch_planner;
mod video_clock;

/// `XValue.parse` — what a property of this kind reads from the text of a stylesheet.
fn read(kind: ValueKind, text: &str) -> Option<StyleValue> {
    kind.read(&json!(text))
}

/// `parse`, `toString`, and `parse` again: that `text` is written as `written`, and means the same then.
#[track_caller]
fn reads_back(kind: ValueKind, text: &str, written: &str) {
    let value = read(kind, text).unwrap_or_else(|| panic!("{text:?} is malformed"));
    assert_eq!(value.to_json(), json!(written), "{text:?}");
    assert_eq!(read(kind, written), Some(value), "{written:?}");
}
