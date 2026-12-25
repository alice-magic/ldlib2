//! `uitest.report` — what came of a run.
//!
//! The format is Java's `report.json`: the same names, the same words for a [`Status`], written through
//! serde. What a run cannot know without a game is left out, and what it could not hold is in it: the
//! [captures](Capture) are JSON as well, and need no files next to it.
//!
//! There is nothing in a report that differs between two runs of the same scenarios, no date, no name of the
//! run and no time that was measured. How long something took is told by the clock of the harness, see
//! [`super::context`]. So two reports can be compared, and what is different is what changed.
//!
//! # What was dropped
//!
//! - `HUNG` and the watchdog that says it, see [`super::config`].
//! - The type and the stack trace of an error. A [`Failure`] is what it says.
//! - The class of a scenario, the versions of the game and its mods, and the log. Print the
//!   [summary](RunReport::summary).
//! - `finalise`, which adds up a report that was filled in bit by bit. A report is made of its scenarios.
//! - The multi-process half of merging. The sides of a [wire](super::wire) are in one run, and in its one
//!   report.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::{self, Write};
use std::path::Path;
use std::{fs, io};

use serde::{Deserialize, Serialize};

use super::capture::{AreaJson, Capture};
use super::record::Recording;
use super::shard::Weights;
use crate::nodegraph::gui::Area;
use crate::utils::files::FileUtility;

/// `REPORT_FILE`.
pub const REPORT_FILE: &str = "report.json";
/// `SUMMARY_FILE`.
pub const SUMMARY_FILE: &str = "report.txt";
/// `SCHEMA` — one more whenever a field means something else, or is gone. Java's has 1.
const SCHEMA: u32 = 2;

/// What a step says when it cannot be done. Java throws an `IllegalStateException`, and the runner catches
/// it; here a step returns it, and `?` ends the scenario.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Failure(String);

impl Failure {
    /// Of anything that can be said, an error of another crate included.
    pub fn new(message: impl fmt::Display) -> Self {
        Self(message.to_string())
    }
}

impl fmt::Display for Failure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Failure {}

/// `RunReport.Status`, of a step, a scenario or a run. That of several is the greatest.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "UPPERCASE")]
pub enum Status {
    /// It was not run.
    Skipped,
    /// It did what it should.
    #[default]
    Pass,
    /// A check did not hold.
    Fail,
    /// A step could not be done, or waited for too long.
    Error,
}

impl Status {
    /// `statusMark`.
    fn mark(self) -> &'static str {
        match self {
            Self::Skipped => "[skip]",
            Self::Pass => "[ok  ]",
            Self::Fail => "[FAIL]",
            Self::Error => "[ERR ]",
        }
    }
}

/// `StepKind` — tells a UI that did the wrong thing ([`Self::Assert`]) from one that was never brought to
/// where it could.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "UPPERCASE")]
pub enum StepKind {
    /// Opens or closes a UI.
    Open,
    /// Uses the mouse or the keyboard.
    Input,
    /// Waits until something holds.
    Wait,
    /// Says what should.
    Assert,
    /// Looks at the UI, or records it.
    Capture,
    /// The scenario's own. Java's `WORLD` too, for there is no world.
    #[default]
    Custom,
    /// Cleans up.
    Teardown,
}

/// `RunReport.CheckResult`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct CheckResult {
    /// What was to hold.
    pub desc: String,
    /// Whether it did.
    pub passed: bool,
    /// What it was compared with.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expected: Option<String>,
    /// What it was.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub actual: Option<String>,
}

/// `RunReport.TargetInfo` — the element a step aimed at.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TargetInfo {
    /// How it was asked for.
    pub selector: String,
    /// See [`path_of`](super::target::path_of).
    pub path: String,
    /// Where it was seen.
    #[serde(with = "AreaJson")]
    pub area: Area,
    /// `hitTestActual` — what is at its middle. When that is not in the element, the step fails: what was
    /// covered or clipped would not have been clicked.
    pub hit: Option<String>,
}

/// `RunReport.StepReport`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct StepReport {
    /// Counted from one.
    pub index: usize,
    /// What it does.
    pub name: String,
    /// Of what sort it is.
    pub kind: StepKind,
    /// Which [side](super::TestContext::as_role) did it, when there are several.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub role: Option<String>,
    /// The [group](super::TestContext::group) it is in.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub group: Option<String>,
    /// How it went.
    pub status: Status,
    /// How long it took, by the clock of the harness.
    pub duration_ms: u64,
    /// What it aimed at last.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub target: Option<TargetInfo>,
    /// What it checked.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub checks: Vec<CheckResult>,
    /// What the UI looked like.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub captures: Vec<Capture>,
    /// Why it could not be done.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<Failure>,
    /// What else there is to say.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub log: Vec<String>,
    /// The same, by name.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub attachments: BTreeMap<String, String>,
}

/// `RunReport.ScenarioReport`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ScenarioReport {
    /// Its name.
    pub name: String,
    /// Its group.
    pub group: String,
    /// Its tags.
    pub tags: Vec<String>,
    /// The worst of its steps, and [`Status::Error`] when it ended early.
    pub status: Status,
    /// How long it took, by the clock of the harness.
    pub duration_ms: u64,
    /// What it did, in order. A step within a step comes after it.
    pub steps: Vec<StepReport>,
    /// What it recorded.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub takes: Vec<Recording>,
    /// Why it ended early.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<Failure>,
    /// Why it did not run.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub skip_reason: Option<String>,
}

impl ScenarioReport {
    /// `ReportMerge.syntheticError` — a failure of the run, and not of any scenario. It is one all the same,
    /// or a run of nothing would pass.
    pub(super) fn synthetic(name: &str, message: impl fmt::Display) -> Self {
        Self {
            name: format!("<{name}>"),
            status: Status::Error,
            error: Some(Failure::new(message)),
            ..Self::default()
        }
    }

    fn is_synthetic(&self) -> bool {
        self.name.starts_with('<')
    }
}

/// `RunReport.ShardInfo`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ShardInfo {
    /// Which one this is.
    pub index: usize,
    /// Of how many.
    pub count: usize,
    /// Every scenario that was selected, and not only those this ran. It is how one that nobody ran is
    /// found out.
    pub known: Vec<String>,
}

/// `RunReport.Environment`, as far as there is one.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Environment {
    /// Of this crate.
    pub version: String,
    /// `os.name`.
    pub os: String,
    /// How many pixels are one unit.
    pub gui_scale: u32,
    /// In pixels.
    pub window_width: i32,
    /// In pixels.
    pub window_height: i32,
}

/// `RunReport.Totals`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Totals {
    /// All of them.
    pub scenarios: usize,
    /// Those that are [`Status::Pass`].
    pub passed: usize,
    /// [`Status::Fail`].
    pub failed: usize,
    /// [`Status::Error`].
    pub errored: usize,
    /// [`Status::Skipped`].
    pub skipped: usize,
    /// In all scenarios together.
    pub steps: usize,
    /// In all steps together.
    pub checks: usize,
    /// Those that did not hold.
    pub checks_failed: usize,
    /// In all steps together.
    pub captures: usize,
}

impl Totals {
    fn of(scenarios: &[ScenarioReport]) -> Self {
        let count = |status| scenarios.iter().filter(|own| own.status == status).count();
        let steps = || scenarios.iter().flat_map(|scenario| &scenario.steps);
        let checks = || steps().flat_map(|step| &step.checks);
        Self {
            scenarios: scenarios.len(),
            passed: count(Status::Pass),
            failed: count(Status::Fail),
            errored: count(Status::Error),
            skipped: count(Status::Skipped),
            steps: steps().count(),
            checks: checks().count(),
            checks_failed: checks().filter(|check| !check.passed).count(),
            captures: steps().map(|step| step.captures.len()).sum(),
        }
    }
}

/// `RunReport`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RunReport {
    schema: u32,
    /// The worst of its scenarios.
    pub status: Status,
    /// What was asked for.
    pub selection: String,
    /// Where it ran.
    pub environment: Environment,
    /// The sums.
    pub totals: Totals,
    /// What ran, by name.
    pub scenarios: Vec<ScenarioReport>,
    /// Which part of the selection this is, unless it is all of it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shard: Option<ShardInfo>,
}

impl RunReport {
    /// `ReportWriter.finalise` — adds up what the scenarios came to.
    pub(super) fn new(
        selection: &str,
        environment: Environment,
        scenarios: Vec<ScenarioReport>,
        shard: Option<ShardInfo>,
    ) -> Self {
        let statuses = scenarios.iter().map(|scenario| scenario.status);
        Self {
            schema: SCHEMA,
            // Skipping all there is, is no failure.
            status: statuses.fold(Status::Pass, Status::max),
            selection: selection.to_owned(),
            environment,
            totals: Totals::of(&scenarios),
            scenarios,
            shard,
        }
    }

    /// The exit code, as Java has it.
    pub fn is_pass(&self) -> bool {
        self.status == Status::Pass
    }

    /// The scenario of that name.
    pub fn scenario(&self, name: &str) -> Option<&ScenarioReport> {
        self.scenarios.iter().find(|scenario| scenario.name == name)
    }

    /// `writeWeights` — how long each scenario took, for a later run to be split by. Those that were skipped
    /// are left out, so as not to replace what is known of them.
    pub fn durations(&self) -> Weights {
        let ran = self.scenarios.iter();
        let ran = ran.filter(|own| own.status != Status::Skipped && !own.is_synthetic());
        ran.map(|own| (own.name.clone(), own.duration_ms)).collect()
    }

    // ---- files ----

    /// `ReportWriter.write` — `report.json`, `report.txt`, and for a take with captions
    /// `takes/<scenario>/<take>.<language>.vtt`.
    ///
    /// # Errors
    ///
    /// When one of them cannot be written.
    pub fn write(&self, folder: &Path) -> io::Result<()> {
        // Whole or not at all, for something may be waiting for it.
        let part = folder.join(format!("{REPORT_FILE}.tmp"));
        FileUtility::save_json(&part, self)?;
        fs::rename(part, folder.join(REPORT_FILE))?;
        fs::write(folder.join(SUMMARY_FILE), self.summary())?;
        for scenario in &self.scenarios {
            for take in &scenario.takes {
                let folder = folder.join("takes").join(file_name(&scenario.name));
                for (language, track) in &take.captions {
                    fs::create_dir_all(&folder)?;
                    let name = file_name(&format!("{}.{language}.vtt", take.name));
                    fs::write(folder.join(name), track)?;
                }
            }
        }
        Ok(())
    }

    /// `ReportMerge.read`.
    ///
    /// # Errors
    ///
    /// When there is none, or it is of another version of the format.
    pub fn read(file: &Path) -> Result<Self, Failure> {
        let report: Self = FileUtility::load_json(file)
            .map_err(|error| Failure::new(format!("{}: {error}", file.display())))?;
        if report.schema != SCHEMA {
            let schema = report.schema;
            return Err(Failure::new(format!(
                "{} has version {schema} of the format, and not {SCHEMA}",
                file.display()
            )));
        }
        Ok(report)
    }

    // ---- shards ----

    /// `ParallelTestOrchestrator.mergeAndReport` — one report of those of every [shard](super::Shard), each
    /// with a name for it. One that is missing is an error in the result, and so is a scenario that no shard
    /// ran, or more than one: then they did not agree on what there is, and what is left would look fine.
    pub fn merge(parts: Vec<(String, Result<Self, Failure>)>) -> Self {
        let mut scenarios = Vec::new();
        let mut known: Option<(String, Vec<String>)> = None;
        let mut all = BTreeSet::new();
        let mut first = None;
        for (name, part) in parts {
            let part = match part {
                Ok(part) => part,
                Err(why) => {
                    let why = format!("The shard left no report: {why}");
                    scenarios.push(ScenarioReport::synthetic(&name, why));
                    continue;
                }
            };
            let of_shard = part.shard.map(|shard| shard.known).unwrap_or_default();
            all.extend(of_shard.iter().cloned());
            match &known {
                Some((other, known)) if *known != of_shard => {
                    let why = format!(
                        "'{name}' and '{other}' know different scenarios, {} and {}, so one may have \
                         run nowhere",
                        of_shard.len(),
                        known.len()
                    );
                    scenarios.push(ScenarioReport::synthetic("shards", why));
                }
                Some(_) => {}
                None => known = Some((name, of_shard)),
            }
            // A shard with nothing to do says nothing; that there is nothing at all is said below.
            scenarios.extend(part.scenarios);
            first.get_or_insert((part.selection, part.environment));
        }

        let mut runs: BTreeMap<&str, usize> = BTreeMap::new();
        for scenario in scenarios.iter().filter(|own| !own.is_synthetic()) {
            *runs.entry(&scenario.name).or_default() += 1;
        }
        let missing: Vec<_> = all
            .iter()
            .filter(|name| !runs.contains_key(&***name))
            .collect();
        let twice: Vec<_> = runs.iter().filter(|(_, count)| **count > 1).collect();
        let twice: Vec<_> = twice.into_iter().map(|(name, _)| *name).collect();
        let mut wrong = Vec::new();
        if !missing.is_empty() {
            let why = format!("No shard ran {missing:?}");
            wrong.push(ScenarioReport::synthetic("missing", why));
        }
        if !twice.is_empty() {
            let why = format!("More than one shard ran {twice:?}");
            wrong.push(ScenarioReport::synthetic("duplicated", why));
        }
        scenarios.extend(wrong);
        let (selection, environment) = first.unwrap_or_default();
        if scenarios.is_empty() {
            scenarios.push(nothing_selected(&selection));
        }
        scenarios.sort_by(|a, b| a.name.cmp(&b.name));
        Self::new(&selection, environment, scenarios, None)
    }

    // ---- reading it ----

    /// `summaryOf` — for somebody to read: how it went, and of what did not go well, why.
    pub fn summary(&self) -> String {
        let mut out = String::new();
        // Writing to a string does not fail.
        let _ = self.write_summary(&mut out);
        out
    }

    fn write_summary(&self, out: &mut String) -> fmt::Result {
        let totals = &self.totals;
        writeln!(out, "selection : {}", self.selection)?;
        writeln!(out, "status    : {:?}", self.status)?;
        write!(
            out,
            "scenarios : {}/{} passed",
            totals.passed, totals.scenarios
        )?;
        for (count, what) in [
            (totals.failed, "failed"),
            (totals.errored, "errored"),
            (totals.skipped, "skipped"),
        ] {
            if count > 0 {
                write!(out, ", {count} {what}")?;
            }
        }
        let held = totals.checks.saturating_sub(totals.checks_failed);
        writeln!(out, "\nchecks    : {held}/{} passed", totals.checks)?;
        writeln!(out, "steps     : {}", totals.steps)?;
        for scenario in &self.scenarios {
            let ScenarioReport { name, status, .. } = scenario;
            writeln!(
                out,
                "\n{} {name} ({} ms)",
                status.mark(),
                scenario.duration_ms
            )?;
            if let Some(why) = &scenario.skip_reason {
                writeln!(out, "    skipped: {why}")?;
            }
            if let Some(why) = &scenario.error {
                writeln!(out, "    {why}")?;
            }
            for step in &scenario.steps {
                step.write_summary(out)?;
            }
        }
        Ok(())
    }
}

impl StepReport {
    /// Nothing for one that passed.
    fn write_summary(&self, out: &mut String) -> fmt::Result {
        if self.status <= Status::Pass {
            return Ok(());
        }
        let Self {
            index, kind, name, ..
        } = self;
        writeln!(
            out,
            "    {} step {index} [{kind:?}] {name}",
            self.status.mark()
        )?;
        if let Some(why) = &self.error {
            writeln!(out, "        {why}")?;
        }
        for check in self.checks.iter().filter(|check| !check.passed) {
            write!(out, "        '{}' does not hold", check.desc)?;
            if let (Some(expected), Some(actual)) = (&check.expected, &check.actual) {
                write!(out, ": expected {expected}, and it is {actual}")?;
            }
            writeln!(out)?;
        }
        for line in &self.log {
            writeln!(out, "        {line}")?;
        }
        Ok(())
    }
}

/// `emptySelection` — or a name that was mistyped would pass, having tested nothing.
pub(super) fn nothing_selected(selection: &str) -> ScenarioReport {
    let why = format!("'{selection}' selects no scenario");
    ScenarioReport::synthetic("selection", why)
}

/// `sanitize` — a name as that of a file. It leads nowhere else, whatever it is.
fn file_name(name: &str) -> String {
    let is_plain = |c: char| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-');
    let plain: String = name
        .chars()
        .map(|c| if is_plain(c) { c } else { '_' })
        .collect();
    match plain.trim_start_matches('.') {
        "" => "_".to_owned(),
        plain => plain.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use uuid::Uuid;

    fn passed(name: &str) -> ScenarioReport {
        ScenarioReport {
            name: name.to_owned(),
            duration_ms: 10,
            ..ScenarioReport::default()
        }
    }

    fn part(index: usize, known: &[&str], ran: &[&str]) -> (String, Result<RunReport, Failure>) {
        let shard = ShardInfo {
            index,
            count: 2,
            known: known.iter().map(|name| (*name).to_owned()).collect(),
        };
        let ran = ran.iter().map(|name| passed(name)).collect();
        let report = RunReport::new("all", Environment::default(), ran, Some(shard));
        (format!("shard{index}"), Ok(report))
    }

    fn names(report: &RunReport) -> Vec<&str> {
        report.scenarios.iter().map(|own| &*own.name).collect()
    }

    #[test]
    fn the_worst_counts() {
        let scenario = |status| ScenarioReport {
            status,
            ..passed("a")
        };
        let status = |of: &[Status]| {
            let scenarios = of.iter().map(|status| scenario(*status)).collect();
            RunReport::new("", Environment::default(), scenarios, None).status
        };
        assert_eq!(status(&[]), Status::Pass);
        assert_eq!(status(&[Status::Skipped]), Status::Pass);
        assert_eq!(status(&[Status::Fail, Status::Pass]), Status::Fail);
        assert_eq!(status(&[Status::Error, Status::Fail]), Status::Error);
    }

    #[test]
    fn shards_that_agree_make_one_report() {
        let known = ["a", "b", "c"];
        let merged = RunReport::merge(vec![part(0, &known, &["a", "c"]), part(1, &known, &["b"])]);
        assert!(merged.is_pass(), "{}", merged.summary());
        assert_eq!(names(&merged), ["a", "b", "c"]);
        assert_eq!((merged.totals.passed, &merged.shard), (3, &None));
        assert_eq!(merged.durations().len(), 3);
        // One shard of one, and one that had nothing to do.
        let single = RunReport::merge(vec![part(0, &["a"], &["a"]), part(1, &["a"], &[])]);
        assert!(single.is_pass() && names(&single) == ["a"]);
    }

    #[test]
    fn a_scenario_that_was_lost_or_ran_twice_is_an_error() {
        let known = ["a", "b"];
        let lost = RunReport::merge(vec![part(0, &known, &["a"]), part(1, &known, &[])]);
        assert_eq!(names(&lost), ["<missing>", "a"]);
        assert!(lost.summary().contains(r#"No shard ran ["b"]"#));
        let twice = RunReport::merge(vec![part(0, &known, &["a", "b"]), part(1, &known, &["b"])]);
        assert_eq!(names(&twice)[0], "<duplicated>");
        let apart = RunReport::merge(vec![part(0, &["a"], &["a"]), part(1, &known, &["b"])]);
        assert_eq!(names(&apart), ["<shards>", "a", "b"]);
        let gone = ("shard1".to_owned(), Err(Failure::new("not found")));
        let gone = RunReport::merge(vec![part(0, &known, &["a"]), gone]);
        assert_eq!(names(&gone), ["<missing>", "<shard1>", "a"]);
        assert_eq!(gone.durations().len(), 1, "of scenarios only");
        for nothing in [vec![], vec![part(0, &[], &[])]] {
            let nothing = RunReport::merge(nothing);
            assert_eq!(names(&nothing), ["<selection>"]);
            assert!(!nothing.is_pass());
        }
    }

    #[test]
    fn a_report_is_written_and_read() {
        let folder = std::env::temp_dir().join(format!("ldlib2-uitest-{}", Uuid::new_v4()));
        let captions = BTreeMap::from([("en".to_owned(), "WEBVTT\n".to_owned())]);
        let scenario = ScenarioReport {
            takes: vec![Recording {
                name: "../a b".to_owned(),
                captions,
                ..Recording::default()
            }],
            ..passed("..")
        };
        let report = RunReport::new("all", Environment::default(), vec![scenario], None);
        report.write(&folder).unwrap();
        report.write(&folder).unwrap();
        let file = folder.join(REPORT_FILE);
        assert_eq!(RunReport::read(&file).unwrap(), report);
        let summary = fs::read_to_string(folder.join(SUMMARY_FILE)).unwrap();
        assert!(summary.contains("scenarios : 1/1 passed"));
        assert!(
            folder.join("takes/_/_a_b.en.vtt").is_file(),
            "and nowhere else"
        );

        let mut other: serde_json::Value = FileUtility::load_json(&file).unwrap();
        assert_eq!(other["scenarios"][0]["durationMs"], json!(10));
        other["schema"] = json!(1);
        FileUtility::save_json(&file, &other).unwrap();
        // Nobody adds up what is in a file.
        let mut odd = report.clone();
        odd.totals.checks_failed = 5;
        assert!(odd.summary().contains("checks    : 0/0 passed"));
        let refused = RunReport::read(&file).unwrap_err().to_string();
        assert!(refused.contains("version 1"), "{refused}");
        assert!(RunReport::read(&folder.join("none.json")).is_err());
        fs::remove_dir_all(folder).unwrap();
    }
}
