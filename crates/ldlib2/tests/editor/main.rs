//! `test.resource`, `test.TestEditor`, `test.TestProject`, and what the scenarios of `test.uitest` say about the
//! editor: the asset browser, the resources, the docks and windows, the gizmos and the editor for UIs.
//!
//! One binary, for all of it is what somebody does in an editor over a folder of files, and shares the
//! fixtures for that. A module is what fails together:
//!
//! | File | Java |
//! |---|---|
//! | [`folders`] | `makeDirectory`, `writeResource` and their likes, of every test |
//! | [`desktop`] | the host of an editor's windows, `OsWindowManager` |
//! | [`desk`] | `TestEditor`, `TestProject`, `ContextMenus`, `ScenarioPreferences` |
//! | [`files`] | `AssetFilesTest`, `AssetMountsTest`, `PackOrderTest`, `DirectFileResolutionTest`, `ConcurrentResourceReadTest`, `ReleasedResourceTest` |
//! | [`paths`] | `ResourcePathMigrationTest` |
//! | [`browser`] | `AssetBrowser…Scenario`, all five |
//! | [`panel`] | `ResourceMultiSelectAndRenameScenario`, `ResourceProviderFromFolderScenario`, `ResourceEditorReopenScenario` |
//! | [`strip`] | `ResourceViewTabStripScenario`, `ResourceViewPinnedTabScenario` |
//! | [`groups`] | `ResourceViewGroupsScenario`, `GroupedTestProject` |
//! | [`shell`] | `EditorKeymapScenario`, `EditorLayoutAnchorScenario`, `EditorPaneMaximizeScenario`, `CommandRoutingScenario` |
//! | [`windows`] | `EditorSaveNotificationScenario`, `EditorWindowShortcutScenario`, `EditorCloseGuiScaleScenario`, `EditorDockMenuHostScenario`, `EditorCustomFontScenario`, `FloatingViewScenario`, `FloatingSceneScenario`, `OsWindowGuiScaleScenario` |
//! | [`ui_editor`] | `UIEditorHistoryScenario`, `UIEditorHudScenario` |
//! | [`gizmo`] | `GizmoRotateScenario`, `GizmoScaleScenario`, `GizmoTranslateScenario`, `SceneCompileCancelScenario` |
//! | [`inspector`] | `DisabledPanelEditsScenario` |
//!
//! # How a scenario is written here
//!
//! As one, through [`ldlib2::uitest`], with the mouse and the keys where Java has them and with a call where
//! Java has a call. Its resources are JSON and not NBT, and one of a kind a mod ships is a colour, for all that
//! is asked is where it is read from. The exception is [`windows`]: an editor moves between UIs there, in the
//! middle of a click, and the harness has one for each side.
//!
//! # Where the port is not what Java's test says
//!
//! The test says what Java's does and is ignored, with a reason that begins with "port differs". Run them with
//! `--ignored`. Where a header in `src` says that something is meant to be different, the test is of what that
//! header promises.
//!
//! # What was dropped
//!
//! - Two of the three in `ReleasedResourceTest`. There is no `release`: a provider holds values, and no models.
//!   They would find one that is held after nobody wants it.
//! - `FboSceneReleaseScenario`. It finds a framebuffer that is left bound, and nothing here binds one.
//! - `ResourceViewThemeStripScenario`. It is pictures of nine themes, that are files of the mod. What it checks
//!   besides, that the tabs fit, is in [`strip`] for the look the strip has without one.
//! - Threads, in `ConcurrentResourceReadTest` and `SceneCompileCancelScenario`. What is read and compiled is not
//!   shared with another. That everybody gets one value, and that a compile can be dropped anywhere, is still
//!   asked.
//! - JEI, toasts, containers and `setGameWindowReopener`, in `EditorDockMenuHostScenario`; and in
//!   `EditorCloseGuiScaleScenario` a screen that is closed or replaced by the game. They are the host's.
//! - Every picture, and what is read out of pixels.

mod desk;
mod desktop;
mod folders;

mod browser;
mod files;
mod gizmo;
mod groups;
mod inspector;
mod panel;
mod paths;
mod shell;
mod strip;
mod ui_editor;
mod windows;
