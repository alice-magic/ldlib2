//! `RunConfig`, `ScenarioOptions` and `ErrorPolicy` — what a run is of, and how a scenario behaves in it.
//!
//! The options are fields and not setters: a scenario says `ScenarioOptions { timeout_ms: 500,
//! ..Default::default() }`, and may change [its own](super::TestContext::options) halfway through. That is
//! also what is left of `settleMs` and `timeoutMs` for the next step only.
//!
//! # What was dropped
//!
//! - `InputMode`. `REAL` moves the cursor of the operating system, and there is none here. The one thing
//!   only it could do is [`TestContext::drop_files`](super::TestContext::drop_files).
//! - `headless`, `keepOpen`, `watchdogSec`, the window's focus, ffmpeg with its codec and quality: there is
//!   no window, no process to keep and no encoder. A step that waits is bounded by the clock of the
//!   harness, and one that never returns is `cargo test`'s to report.
//! - `requiresWorld`, `WorldBootstrap` and `WorldRules`, for there is no world.
//! - `settleAfterAssertions`. It existed because a settle was attached to the step after the one it was
//!   written behind. Here an assertion takes no time, and who wants some to pass says so where it does.
//! - `mod:` in a selection, which looks at the package of a class, and `regex:`, for there is no engine for
//!   it in this crate. Both are refused, for a term that never matches loses a scenario without a word.
//!
//! # Deviations
//!
//! - System properties are environment variables. Java had to avoid the arguments, which Minecraft parses;
//!   `cargo test` has the same trouble with its own.
//! - The weights are the report of an earlier run, and not a file of their own: how long everything took is
//!   in there already.
//! - The scale of 0, as large as the window allows, is gone. It made the size of the screen depend on the
//!   machine.

use std::num::NonZeroU32;
use std::path::{Path, PathBuf};

use super::report::{Failure, RunReport};
use super::shard::{Shard, Weights};
use crate::math::Size;

/// `ErrorPolicy` — what becomes of the rest of a scenario after a step failed.
///
/// That is about a step that could not be done. A [check](super::TestContext::check) that does not hold
/// never stops anything, for a scenario that goes on usually says more than one that does not.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ErrorPolicy {
    /// `ABORT_SCENARIO` — the step returns its [`Failure`], and `?` ends the scenario. What it left to its
    /// [teardown](super::TestContext::teardown) still runs, and so does the next scenario.
    #[default]
    AbortScenario,
    /// `CONTINUE` — the failure is in the report, and the step returns `Ok`. For one that is really a batch
    /// of independent probes.
    Continue,
}

/// `ScenarioOptions`. Times are of the harness's clock, see [`super::context`].
#[derive(Clone, Debug, PartialEq)]
pub struct ScenarioOptions {
    /// `defaultSettleMs` — how long to idle after each step that did something. The default is a tick and a
    /// margin, for a tick is what refreshes a label bound to a value.
    pub settle_ms: u64,
    /// `defaultTimeoutMs` — how long a step may wait.
    pub timeout_ms: u64,
    /// `scenarioTimeoutMs` — how long all of it may take, whatever [`Self::on_error`] says.
    pub scenario_timeout_ms: u64,
    /// `onError`.
    pub on_error: ErrorPolicy,
    /// `captureOnFailure` — whether a step that failed has a [`Capture`](super::Capture) of the UI.
    pub capture_on_failure: bool,
    /// `captureEveryStep`. A capture takes a frame, so with this everything is a little later.
    pub capture_every_step: bool,
    /// `guiScale`, in place of that of the run: a small panel and a whole editor want different ones.
    pub gui_scale: Option<u32>,
    /// `tags`, to select it by.
    pub tags: Vec<String>,
    /// `skipUnless` — why not to run it.
    pub skip_reason: Option<String>,
}

impl Default for ScenarioOptions {
    fn default() -> Self {
        Self {
            settle_ms: 60,
            timeout_ms: 5_000,
            scenario_timeout_ms: 120_000,
            on_error: ErrorPolicy::default(),
            capture_on_failure: true,
            capture_every_step: false,
            gui_scale: None,
            tags: Vec::new(),
            skip_reason: None,
        }
    }
}

/// `RunConfig.selectionMatches` — which scenarios to run: `all`, a name, `group:<g>`, `tag:<t>`, or several
/// of these with commas between them. The default selects none.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Selection(String);

impl Selection {
    /// Reads one.
    ///
    /// # Errors
    ///
    /// For `mod:` and `regex:`, which the Java knows and this does not.
    pub fn parse(text: &str) -> Result<Self, Failure> {
        let selection = Self(text.trim().to_owned());
        let refused = |term: &&str| term.starts_with("mod:") || term.starts_with("regex:");
        if let Some(term) = selection.terms().find(refused) {
            let why = format!("'{term}' cannot be selected by; use a name, group: or tag:");
            return Err(Failure::new(why));
        }
        Ok(selection)
    }

    /// As it was written.
    pub fn text(&self) -> &str {
        &self.0
    }

    fn terms(&self) -> impl Iterator<Item = &str> {
        let terms = self.0.split(',').map(str::trim);
        terms.filter(|term| !term.is_empty())
    }

    /// Whether a scenario is among them.
    pub fn matches(&self, name: &str, group: &str, tags: &[String]) -> bool {
        self.terms().any(|term| {
            if let Some(wanted) = term.strip_prefix("group:") {
                group.eq_ignore_ascii_case(wanted)
            } else if let Some(wanted) = term.strip_prefix("tag:") {
                tags.iter().any(|tag| tag.eq_ignore_ascii_case(wanted))
            } else {
                term == "*" || term.eq_ignore_ascii_case("all") || term.eq_ignore_ascii_case(name)
            }
        })
    }
}

/// `RunConfig`. The default is all of them, on a screen of 960 by 540.
#[derive(Clone, Debug, PartialEq)]
pub struct RunConfig {
    /// `ldlib2.uitest.run`, or `.recordings` when [`Self::record_fps`] is set.
    pub selection: Selection,
    /// `ldlib2.uitest.exclude`.
    pub exclusion: Selection,
    /// `ldlib2.uitest.out` — where whoever [writes](RunReport::write) the report should put it. A run
    /// itself writes nothing.
    pub out_dir: PathBuf,
    /// `ldlib2.uitest.window`, in pixels.
    pub window: Size,
    /// `ldlib2.uitest.guiScale` — how many of them are one unit of a UI.
    pub gui_scale: u32,
    /// `ldlib2.uitest.shard`.
    pub shard: Option<Shard>,
    /// `ldlib2.uitest.weights`.
    pub weights: Weights,
    /// `RecordSettings` — at how many frames a second takes are recorded. `None` for a run of tests, in
    /// which a [take](super::TestContext::take) is only the steps in it.
    pub record_fps: Option<NonZeroU32>,
}

impl Default for RunConfig {
    fn default() -> Self {
        Self {
            selection: Selection("all".to_owned()),
            exclusion: Selection::default(),
            out_dir: PathBuf::from("ldlib2-uitest"),
            window: Size::of(1920, 1080),
            gui_scale: 2,
            shard: None,
            weights: Weights::new(),
            record_fps: None,
        }
    }
}

impl RunConfig {
    /// `fromSystemProperties`, from the environment. `None` when no run was asked for.
    ///
    /// # Errors
    ///
    /// Those of [`Self::parse`].
    pub fn from_env() -> Result<Option<Self>, Failure> {
        Self::parse(|name| std::env::var(name).ok())
    }

    /// `fromSystemProperties`, from whatever `variable` knows: `LDLIB2_UITEST_RUN`, and with the same start
    /// `EXCLUDE`, `OUT`, `WINDOW` (`1920x1080`), `GUI_SCALE`, `SHARD` (`0/4`), `WEIGHTS` (the path of an
    /// earlier report) and `RECORD_FPS`. `None` without the first.
    ///
    /// A size, a scale or a rate that is not one is the default, and weights that cannot be read are none:
    /// not worth ending a run over.
    ///
    /// # Errors
    ///
    /// For a selection or a shard that is not one. A run of the wrong scenarios would look like a good one.
    pub fn parse(variable: impl Fn(&str) -> Option<String>) -> Result<Option<Self>, Failure> {
        let get = |name: &str| {
            let value = variable(&format!("LDLIB2_UITEST_{name}")).unwrap_or_default();
            Some(value.trim().to_owned()).filter(|value| !value.is_empty())
        };
        let Some(selection) = get("RUN") else {
            return Ok(None);
        };
        let default = Self::default();
        let number = |name| get(name)?.parse::<NonZeroU32>().ok();
        let weights = |path: String| Some(RunReport::read(Path::new(&path)).ok()?.durations());
        Ok(Some(Self {
            selection: Selection::parse(&selection)?,
            exclusion: Selection::parse(&get("EXCLUDE").unwrap_or_default())?,
            out_dir: get("OUT").map_or(default.out_dir, PathBuf::from),
            window: get("WINDOW")
                .and_then(|size| parse_size(&size))
                .unwrap_or(default.window),
            gui_scale: number("GUI_SCALE").map_or(default.gui_scale, NonZeroU32::get),
            shard: get("SHARD").map(|shard| shard.parse()).transpose()?,
            weights: get("WEIGHTS").and_then(weights).unwrap_or_default(),
            record_fps: number("RECORD_FPS"),
        }))
    }

    /// `matches`.
    pub fn matches(&self, name: &str, group: &str, tags: &[String]) -> bool {
        self.selection.matches(name, group, tags) && !self.exclusion.matches(name, group, tags)
    }

    /// `getGuiScaledWidth` and `getGuiScaledHeight` at a scale.
    pub(super) fn screen(&self, gui_scale: u32) -> Size {
        let scale = i32::try_from(gui_scale).unwrap_or(i32::MAX).max(1);
        let units = |pixels: i32| (pixels / scale).max(1);
        Size::of(units(self.window.width), units(self.window.height))
    }
}

fn parse_size(text: &str) -> Option<Size> {
    let (width, height) = text.split_once(['x', 'X'])?;
    let size = Size::of(width.trim().parse().ok()?, height.trim().parse().ok()?);
    (size.width > 0 && size.height > 0).then_some(size)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config(variables: &[(&str, &str)]) -> Result<Option<RunConfig>, Failure> {
        RunConfig::parse(|name| {
            let name = name.strip_prefix("LDLIB2_UITEST_")?;
            let found = variables.iter().find(|(own, _)| *own == name)?;
            Some(found.1.to_owned())
        })
    }

    #[test]
    fn a_selection_is_any_of_its_terms() {
        let tags = ["slow".to_owned()];
        let matches = |text| {
            let selection = Selection::parse(text).unwrap();
            selection.matches("Furnace", "machines", &tags)
        };
        for yes in [
            "all",
            "*",
            "furnace",
            "a, furnace",
            "group:Machines",
            "tag:SLOW",
            ",,all",
        ] {
            assert!(matches(yes), "{yes}");
        }
        for no in ["", ",", "furn", "group:furnace", "tag:", "slow"] {
            assert!(!matches(no), "{no}");
        }
        for refused in ["mod:a", "all, regex:.*"] {
            assert!(Selection::parse(refused).is_err(), "{refused}");
        }
    }

    #[test]
    fn a_run_is_configured_by_what_is_there() {
        assert_eq!(config(&[("OUT", "x")]), Ok(None), "an ordinary launch");
        assert_eq!(config(&[("RUN", " ")]), Ok(None));
        assert_eq!(config(&[("RUN", "all")]), Ok(Some(RunConfig::default())));

        let given = [
            ("RUN", "all"),
            ("EXCLUDE", "tag:slow"),
            ("OUT", "there"),
            ("WINDOW", "800x600"),
            ("GUI_SCALE", "4"),
            ("SHARD", "1/3"),
            ("WEIGHTS", "/nowhere/report.json"),
            ("RECORD_FPS", "30"),
        ];
        let read = config(&given).unwrap().unwrap();
        assert!(read.matches("a", "", &[]) && !read.matches("a", "", &["slow".to_owned()]));
        assert_eq!(read.out_dir, Path::new("there"));
        assert_eq!(read.screen(read.gui_scale), Size::of(200, 150));
        assert_eq!(read.shard, Some(Shard { index: 1, count: 3 }));
        assert_eq!(read.weights, Weights::new());
        assert_eq!(read.record_fps, NonZeroU32::new(30));
    }

    #[test]
    fn what_is_not_a_number_is_the_default_but_a_wrong_shard_ends_it() {
        let odd = [
            ("RUN", "all"),
            ("WINDOW", "0x9"),
            ("GUI_SCALE", "0"),
            ("RECORD_FPS", "fast"),
        ];
        assert_eq!(config(&odd), Ok(Some(RunConfig::default())));
        for shard in ["3/3", "-1/2", "1", "a/b", "0/0"] {
            assert!(
                config(&[("RUN", "all"), ("SHARD", shard)]).is_err(),
                "{shard}"
            );
        }
        assert!(config(&[("RUN", "regex:a")]).is_err());
        assert_eq!(RunConfig::default().screen(u32::MAX), Size::of(1, 1));
    }
}
