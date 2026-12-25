//! `test/noddegraphtoolkit` (that spelling is Java's), the half of it that edits a graph, and the scenarios of
//! `test/uitest` that do it with the mouse.
//!
//! The package has 118 tests in one folder. They are two test binaries here, for they answer two questions. The
//! other one is `nodegraphtookit_save`: is a graph that was saved, or is inside of another, still the same? This
//! one is: does an edit do what it says, and nothing else? Each has the nodes it needs, in its own `nodes`.
//!
//! | File | Java | Tests there |
//! |---|---|---|
//! | [`blocks`] | `ContextBlockTest` | 5 |
//! | [`rules`] | `GraphAnnotationRegistrationTest`, `GraphCommandPolicyTest` | 3 and 3 |
//! | [`copy_paste`] | `GraphCopyPasteTest` | 11 |
//! | [`fuzz`] | `GraphFuzzTest` | 2 |
//! | [`looks`] | `GraphNodePreviewTest`, `GraphRenameColorTest` | 7 and 6 |
//! | [`reroute`] | `GraphWireReroutePointTest` | 10 |
//! | [`constants`] | `PortConstantTest` | 12, of which 2 are dropped |
//! | [`canvas`] | `NgtSelectAll…`, `NgtGlobalClipboard…`, `NgtInspectorOnlyOption…`, `NgtOptionRemovesPort…`, `GraphViewLodScenario` | |
//! | [`library`] | `NgtPortRecommendation…`, `NgtNodeDescription…`, `NgtDescriptionControlsScenario` | |
//! | [`snapping`] | `NgtSnapScenario` | |
//! | [`rerouting`] | `NgtWireReroutePointScenario` | |
//! | [`wire_style`] | `NgtWireStyleScenario` | |
//! | [`arranging`] | `NgtAutoLayoutScenario` | |
//! | [`dropdowns`] | `NgtSelectorDialogScaleScenario` | |
//!
//! The first seven files ask the model. The others open a canvas in the [harness](ldlib2::uitest), with what is
//! in [`desk`], and click on it. No test of Java's needs Minecraft for more than its game test runner, so none is
//! run against a fake.
//!
//! # What cannot be asked
//!
//! Java compares objects: the block in the context *is* the block that was inserted, the ports of a wire *are*
//! those it was made with. An element is its uid here, and a port its [`PortKey`](ldlib2::nodegraph::PortKey), so
//! those are compared. What is gone with it is every test that something still has a pointer to what was replaced.
//!
//! # What was dropped
//!
//! - Two tests about constants, for what they reach into is not there. [`constants`] says what each would have
//!   caught.
//! - Every screenshot, the nine themes of the library's description, and a sweep of the grid through its levels.
//!   Somebody has to look at those. They would have caught a part that no stylesheet has a colour for, and lines
//!   that jump while one zooms.
//! - The nodes of a `TestGraph` that hold items, blocks and directions.
//!
//! # Where the port differs
//!
//! Three tests are ignored. They ask for what Java does, and the port does not. Run them with `--ignored`.

mod arranging;
mod blocks;
mod canvas;
mod constants;
mod copy_paste;
mod desk;
mod dropdowns;
mod fuzz;
mod library;
mod looks;
mod nodes;
mod reroute;
mod rerouting;
mod rules;
mod snapping;
mod wire_style;
