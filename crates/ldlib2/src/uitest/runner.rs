//! `UITestRunner` and `UIScenario` — runs the scenarios that were asked for, one after another.
//!
//! What is left of a class of 1250 lines once nothing has to be waited for: there is no title screen to get
//! to, no world to create, no server to join and no window to put anywhere. The part of it that does a step
//! is in [`super::context`].
//!
//! # Deviations
//!
//! - Scenarios are a list that whoever starts a run hands over. Java scans every mod for an annotation.
//! - A run writes nothing. [`RunReport::write`] does, for whom it should.
//! - Every scenario has a game, a mouse and a time of its own. Java closes the screen between two, and hopes.

use std::rc::Rc;

use super::config::{RunConfig, ScenarioOptions};
use super::context::{OnFrame, Shown, TestContext, guarded};
use super::report::{
    Environment, Failure, RunReport, ScenarioReport, ShardInfo, Status, nothing_selected,
};
use super::shard::assign;

/// What a scenario does.
type Body = Box<dyn Fn(&mut TestContext) -> Result<(), Failure>>;

/// `UIScenario`, `UIRecording` and `MPScenario`, with what `@LDLRegisterClient` says about them.
pub struct Scenario {
    /// What it is selected by, and called in the report.
    pub name: String,
    /// `group`.
    pub group: String,
    /// `configure`.
    pub options: ScenarioOptions,
    body: Body,
}

impl Scenario {
    /// `define` — one that does `body`, with the usual options.
    pub fn new(
        name: impl Into<String>,
        group: impl Into<String>,
        body: impl Fn(&mut TestContext) -> Result<(), Failure> + 'static,
    ) -> Self {
        Self {
            name: name.into(),
            group: group.into(),
            options: ScenarioOptions::default(),
            body: Box::new(body),
        }
    }

    /// `configure` — the same, with these options.
    pub fn with(self, options: ScenarioOptions) -> Self {
        Self { options, ..self }
    }

    fn run(&self, config: &RunConfig, on_frame: Option<&OnFrame>) -> ScenarioReport {
        if let Some(why) = &self.options.skip_reason {
            return ScenarioReport {
                name: self.name.clone(),
                group: self.group.clone(),
                tags: self.options.tags.clone(),
                status: Status::Skipped,
                skip_reason: Some(why.clone()),
                ..ScenarioReport::default()
            };
        }
        let name = (&*self.name, &*self.group);
        let mut context = TestContext::new(name, &self.options, config, on_frame.cloned());
        let outcome = guarded(|| (self.body)(&mut context));
        context.finish(outcome)
    }
}

/// `UITestRunner` — runs those of `scenarios` that `config` selects, by name.
///
/// When it selects none the report is an error, or a name that was mistyped would pass. Not so for a
/// [shard](RunConfig::shard), of which there may be more than scenarios: [`RunReport::merge`] sees whether
/// there was any at all.
pub fn run(config: &RunConfig, scenarios: &[Scenario]) -> RunReport {
    run_all(config, scenarios, None)
}

/// [`run`], for a host that can draw: `on_frame` is called for every frame, once everything is where it
/// belongs. This is where Java reads back the picture, for a screenshot or a video.
pub fn run_shown(
    config: &RunConfig,
    scenarios: &[Scenario],
    on_frame: impl Fn(&Shown<'_>) + 'static,
) -> RunReport {
    run_all(config, scenarios, Some(&(Rc::new(on_frame) as OnFrame)))
}

fn run_all(config: &RunConfig, scenarios: &[Scenario], on_frame: Option<&OnFrame>) -> RunReport {
    let is_selected = |own: &&Scenario| config.matches(&own.name, &own.group, &own.options.tags);
    let mut selected: Vec<_> = scenarios.iter().filter(is_selected).collect();
    // So that reports can be compared, and shards agree.
    selected.sort_by(|a, b| a.name.cmp(&b.name));

    let names: Vec<_> = selected.iter().map(|own| &*own.name).collect();
    let shard = config.shard.map(|shard| ShardInfo {
        index: shard.index,
        count: shard.count,
        known: names.iter().map(|name| (*name).to_owned()).collect(),
    });
    let (index, count) = config.shard.map_or((0, 1), |own| (own.index, own.count));
    let shards = assign(&names, &config.weights, count);
    let own = selected.iter().zip(shards);
    let own = own.filter(|(_, shard)| *shard == index);
    let mut reports: Vec<_> = own.map(|(own, _)| own.run(config, on_frame)).collect();
    if reports.is_empty() && shard.is_none() {
        reports.push(nothing_selected(config.selection.text()));
    }
    let environment = Environment {
        version: env!("CARGO_PKG_VERSION").to_owned(),
        os: std::env::consts::OS.to_owned(),
        gui_scale: config.gui_scale,
        window_width: config.window.width,
        window_height: config.window.height,
    };
    RunReport::new(config.selection.text(), environment, reports, shard)
}
