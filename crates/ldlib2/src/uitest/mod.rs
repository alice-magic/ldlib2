//! `com.lowdragmc.lowdraglib2.uitest` — drives a UI as a user would, and says whether it did what it should.
//!
//! ```
//! use ldlib2::uitest::{RunConfig, Scenario, run};
//!
//! let greeting = Scenario::new("greeting", "example", |t| {
//!     let ui = t.stage.load(r#"<ui><root style="width: 200; height: 50">
//!         <text-field id="name"/>
//!     </root></ui>"#)?;
//!     t.open("greeting", ui)?;
//!     t.click("#name")?;
//!     t.type_text("world")?;
//!     t.check_value("#name", "world");
//!     Ok(())
//! });
//! let report = run(&RunConfig::default(), &[greeting]);
//! assert!(report.is_pass(), "{}", report.summary());
//! ```
//!
//! # Where the builder went
//!
//! `ScenarioBuilder` and `UITestRunner` are half of the Java: a language to write steps in, and what
//! interprets it. Neither is here. A scenario is a function, and what were the words of that language are
//! methods of the [`TestContext`] it is given, which do what they say before they return.
//!
//! The Java cannot do that. Minecraft owns the loop: the runner is called once a frame, on the thread that
//! draws, and must return for there to be another. A scenario that waited in there would wait forever. So it
//! has to hand over what it *will* do, and everything else follows. Arguments are not known yet, so each
//! gesture is there three times, for a selector, for a point and for a function that finds one. What a step
//! finds out can only reach another through a map of `Object`s. Waiting is a request to be called again, and
//! a gesture of several frames a list of steps that share an array.
//!
//! This harness owns the loop. [`TestContext::frame`] turns it, so a step is a call that turns as many as it
//! takes. A result is a `let`, waiting is a loop, and repeating a `for`. That is why it did not become one of
//! the two other things it could have:
//!
//! - *A list of steps as data*, an `enum` with an interpreter, would be read, saved and changed by
//!   programs. But half of what scenarios do is their own code, and an entry that holds a closure is none of
//!   these. What is worth keeping as data is what the user did, and that is one level below:
//!   [`InputEvent`], which a [`Recording`](record::Recording) is made of.
//! - *Macros* would give the language a nicer look, and take away the compiler's messages and the editor's
//!   help. They are for what a function cannot say, and there is nothing of the sort.
//!
//! What the list was good for is still there. Each call is a step of the [report](RunReport), with its name,
//! its kind and its time. A step that fails returns a [`Failure`], and `?` is
//! [`ErrorPolicy::AbortScenario`]. And what goes last is [handed over](TestContext::teardown) after all,
//! for it has to happen also when the rest does not.
//!
//! # How it is split
//!
//! | File | Java |
//! |---|---|
//! | [`runner`] | `UITestRunner`, `UIScenario`, `UIRecording`, `MPScenario` |
//! | [`context`] | `TestContext`, `ScenarioRun`, `Step`, and the step machine of the runner |
//! | [`gestures`] | `ScenarioBuilder`, its input |
//! | [`checks`] | `ScenarioBuilder`, its waits and assertions |
//! | [`wire`] | `mp`, `MPServerRunner`, `MPClientSession`, `ServerContext` |
//! | [`target`] | `ElementQuery`, `ElementRef`, `ElementBounds`, `target.ElementPath`, `target.Selectors` |
//! | [`input`] | `input` |
//! | [`game`] | `PrivateClipboard`, `target.Texts`, and Minecraft |
//! | [`config`] | `RunConfig`, `ScenarioOptions`, `ErrorPolicy`, `InputMode` |
//! | [`shard`] | `ShardPlan`, `ShardWeights`, `par`, `proc` |
//! | [`capture`] | `capture` |
//! | [`record`] | `record` |
//! | [`report`] | `report`, `StepKind` |
//!
//! Along what changes together, and not along the classes. `TestContext` is one type over four files, for it
//! would be the longest of the package otherwise, and what a scenario may say is easier to find by what it is
//! about. What each file drops is in its header.
//!
//! `UITestBootstrap`, `MPServerBootstrap`, `WorldBootstrap` and `WorldRules` have no successor. They get a
//! game to where a run can begin.

pub mod capture;
pub mod checks;
pub mod config;
pub mod context;
pub mod game;
pub mod gestures;
pub mod input;
pub mod record;
pub mod report;
pub mod runner;
pub mod shard;
pub mod target;
pub mod wire;

#[cfg(test)]
mod tests;

pub use capture::Capture;
pub use config::{ErrorPolicy, RunConfig, ScenarioOptions, Selection};
pub use context::{Shown, TestContext};
pub use game::{HarnessGame, Stage};
pub use gestures::Target;
pub use input::{Input, InputEvent};
pub use report::{Failure, RunReport, Status, StepKind};
pub use runner::{Scenario, run, run_shown};
pub use shard::Shard;
pub use target::ElementQuery;
pub use wire::Port;
