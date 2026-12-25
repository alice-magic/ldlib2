//! The harness as a whole. What one file does by itself is tested in that file.

use std::cell::{Cell, RefCell};
use std::num::NonZeroU32;
use std::rc::Rc;

use glam::Vec2;
use serde_json::{Value, json};

use super::capture::CaptureKind;
use super::record::{Happening, Recording, Region, TakeOptions};
use super::report::{ScenarioReport, StepReport};
use super::*;
use crate::gui::ui::elements::Bindable;
use crate::gui::ui::elements::controls::Button;
use crate::gui::ui::elements::edit::keys;
use crate::gui::ui::elements::text::{Text, TextElement};
use crate::gui::ui::style::values::Texture;
use crate::gui::ui::widget::{Drag, EventKind, Modifiers, UI, UIEvent};
use crate::math::Size;

const NONE: Modifiers = Modifiers {
    shift: false,
    ctrl: false,
    alt: false,
};

/// A button that counts in a label how often it was clicked, and a field.
const COUNTER: &str = r#"<ui><root id="root" style="width: 200; height: 100">
    <button id="more" text="More" style="width: 60; height: 20"/>
    <text id="count" style="width: 60; height: 10"/>
    <text-field id="name" style="width: 100; height: 14"/>
</root></ui>"#;

fn say(ui: &UI, id: &str, text: impl Into<String>) {
    let label = ui.root.find(id).unwrap();
    let label = label.widget::<TextElement>().unwrap();
    label.set_text(Text::literal(text));
}

fn counter(t: &TestContext) -> UI {
    let ui = t.stage.load(COUNTER).unwrap();
    say(&ui, "count", "0");
    let (count, label) = (Cell::new(0), ui.root.find("count").unwrap());
    let more = ui.root.find("more").unwrap();
    more.widget::<Button>().unwrap().on_click(move |_| {
        count.set(count.get() + 1);
        let label = label.widget::<TextElement>().unwrap();
        label.set_text(Text::literal(count.get().to_string()));
    });
    ui
}

/// Runs one, with these options.
fn run_with(
    options: ScenarioOptions,
    config: &RunConfig,
    body: impl Fn(&mut TestContext) -> Result<(), Failure> + 'static,
) -> ScenarioReport {
    let scenario = Scenario::new("test", "", body).with(options);
    let report = run(config, &[scenario]);
    report.scenarios.into_iter().next().unwrap()
}

fn run_one(body: impl Fn(&mut TestContext) -> Result<(), Failure> + 'static) -> ScenarioReport {
    run_with(ScenarioOptions::default(), &RunConfig::default(), body)
}

/// Runs one that must pass.
#[track_caller]
fn pass(body: impl Fn(&mut TestContext) -> Result<(), Failure> + 'static) -> ScenarioReport {
    let report = run_one(body);
    assert_eq!(report.status, Status::Pass, "{:#?}", report.steps);
    report
}

fn names(steps: &[StepReport]) -> Vec<&str> {
    steps.iter().map(|step| &*step.name).collect()
}

/// Why the last step of a scenario could not be done.
#[track_caller]
fn failure(body: impl Fn(&mut TestContext) -> Result<(), Failure> + 'static) -> String {
    let report = run_one(body);
    assert_eq!(report.status, Status::Error);
    report.error.unwrap().to_string()
}

mod scenarios {
    use super::*;

    #[test]
    fn a_ui_is_built_clicked_and_checked() {
        let report = pass(|t| {
            t.open("counter", counter(t))?;
            t.click("#more")?;
            assert!(t.check_text("#count", "1"));
            t.click("#name")?;
            t.click("#more")?;
            t.check_text("#count", "2");
            t.check_equals("a sum", 4, 2 + 2);
            Ok(())
        });
        assert_eq!(
            names(&report.steps),
            [
                "open counter",
                "click #more",
                "check what #count says",
                "click #name",
                "click #more",
                "check what #count says",
                "check a sum"
            ]
        );
        let click = &report.steps[1];
        assert_eq!((click.index, click.kind), (2, StepKind::Input));
        let target = click.target.as_ref().unwrap();
        assert!(target.path.ends_with("/button#more:0"), "{}", target.path);
        assert!(click.duration_ms >= 60, "it settled");
        assert_eq!(report.steps[2].duration_ms, 0, "a check takes no time");
        assert!(report.steps.iter().all(|step| step.captures.is_empty()));
    }

    #[test]
    fn a_check_that_does_not_hold_fails_and_does_not_stop() {
        let report = run_one(|t| {
            t.open("counter", counter(t))?;
            assert!(!t.check_text("#count", "7"));
            assert!(!t.check_exists("#gone"));
            assert!(t.check("the end is reached", true));
            Ok(())
        });
        assert_eq!((report.status, &report.error), (Status::Fail, &None));
        assert_eq!(report.steps.len(), 4);
        let step = &report.steps[1];
        let check = &step.checks[0];
        assert_eq!(check.expected.as_deref(), Some(r#""7""#));
        assert_eq!(check.actual.as_deref(), Some(r#""0""#));
        assert_eq!(step.captures[0].kind, CaptureKind::Error);
        let count = step.captures[0].elements.iter();
        let count = count.filter(|own| own.value == Some(json!("0"))).count();
        assert_eq!(count, 1, "it shows what was there instead");
    }

    #[test]
    fn an_empty_scenario_passes_and_does_nothing() {
        let report = run(
            &RunConfig::default(),
            &[Scenario::new("empty", "", |_| Ok(()))],
        );
        assert!(report.is_pass());
        let scenario = report.scenario("empty").unwrap();
        assert!(scenario.steps.is_empty() && scenario.duration_ms == 0);
        assert_eq!((report.totals.passed, report.totals.steps), (1, 0));
    }

    #[test]
    fn a_step_that_fails_ends_the_scenario_but_not_the_run() {
        let log: Rc<RefCell<Vec<&str>>> = Rc::default();
        let (first, second) = (Rc::clone(&log), Rc::clone(&log));
        let scenarios = [
            Scenario::new("a", "", move |t| {
                let (cleaned, again) = (Rc::clone(&first), Rc::clone(&first));
                t.teardown("broken", move |t| {
                    cleaned.borrow_mut().push("cleaned");
                    t.click("#gone")
                });
                t.teardown("clean up", move |_| {
                    again.borrow_mut().push("again");
                    Ok(())
                });
                t.open("counter", counter(t))?;
                t.click("#gone")?;
                first.borrow_mut().push("not reached");
                Ok(())
            }),
            Scenario::new("b", "", move |_| {
                second.borrow_mut().push("b");
                Ok(())
            }),
        ];
        let report = run(&RunConfig::default(), &scenarios);
        assert_eq!(*log.borrow(), ["cleaned", "again", "b"]);
        assert_eq!(report.status, Status::Error);
        assert_eq!((report.totals.errored, report.totals.passed), (1, 1));
        let first = report.scenario("a").unwrap();
        assert_eq!(
            names(&first.steps),
            [
                "open counter",
                "click #gone",
                "broken",
                "click #gone",
                "clean up"
            ]
        );
        let why = Failure::new("Nothing matches #gone");
        assert_eq!(first.error, Some(why.clone()));
        assert_eq!(first.steps[1].error, Some(why));
        assert!(!first.steps[1].captures[0].is_blank());
        assert_eq!(first.steps[4].status, Status::Pass);
        let summary = report.summary();
        assert!(summary.contains("[ERR ] a") && summary.contains("[ok  ] b"));
        assert!(summary.contains("step 2 [Input] click #gone"), "{summary}");
    }

    #[test]
    fn one_that_goes_on_reports_every_failure() {
        let options = ScenarioOptions {
            on_error: ErrorPolicy::Continue,
            ..ScenarioOptions::default()
        };
        let report = run_with(options, &RunConfig::default(), |t| {
            t.click("#early")?;
            t.open("counter", counter(t))?;
            t.click("#gone")?;
            t.click("#more")?;
            t.check_text("#count", "1");
            // There is nothing to give back here, whatever the policy.
            t.el("#nowhere")?;
            t.check("not reached", false);
            Ok(())
        });
        let statuses: Vec<_> = report.steps.iter().map(|step| step.status).collect();
        use Status::{Error, Pass};
        assert_eq!(statuses, [Error, Pass, Error, Pass, Pass, Error]);
        assert_eq!(report.steps[5].name, "between steps");
        let early = report.steps[0].error.as_ref().unwrap();
        assert_eq!(early.to_string(), "No UI is open");
        assert!(report.steps[0].captures.is_empty(), "nothing to look at");
    }

    #[test]
    fn a_panic_is_an_error_and_the_next_one_runs() {
        let scenarios = [
            Scenario::new("a", "", |t| {
                t.open("counter", counter(t))?;
                t.step("outer", |t| {
                    t.check("this holds", true);
                    assert_eq!(1 + 1, 3, "sums");
                    Ok(())
                })
            }),
            Scenario::new("b", "", |_| Ok(())),
        ];
        let report = run(&RunConfig::default(), &scenarios);
        let first = report.scenario("a").unwrap();
        let why = first.error.as_ref().unwrap().to_string();
        assert!(
            why.starts_with("Panicked: ") && why.contains("sums"),
            "{why}"
        );
        assert_eq!(names(&first.steps), ["open counter", "outer"]);
        assert_eq!(first.steps[1].error, first.error);
        assert_eq!(first.steps[1].checks.len(), 1);
        assert_eq!(report.scenario("b").unwrap().status, Status::Pass);
    }

    #[test]
    fn cleaning_up_goes_on_whatever_becomes_of_one() {
        let report = run_one(|t| {
            t.teardown("panics", |t| {
                t.group("inner", |t| {
                    t.as_role("server", |t| t.step("deep", |_| panic!("no")))
                })
            });
            t.teardown("adds one", |t| {
                t.check("it is this side again", t.ui().is_some());
                t.teardown("added", |t| {
                    t.check("and reached", false);
                    Ok(())
                });
                Ok(())
            });
            t.group("body", |t| t.open("counter", counter(t)))
        });
        assert_eq!(
            names(&report.steps),
            ["open counter", "panics", "deep", "adds one", "added"]
        );
        let statuses: Vec<_> = report.steps.iter().map(|step| step.status).collect();
        use Status::{Error, Fail, Pass};
        assert_eq!(statuses, [Pass, Error, Error, Pass, Fail]);
        assert_eq!(report.steps[2].duration_ms, 0);
        assert_eq!(
            (&report.steps[3].role, &report.steps[3].group),
            (&None, &None)
        );
        assert_eq!(report.error, None, "the scenario itself is fine");
    }

    #[test]
    fn a_ui_that_always_panics_still_has_a_report() {
        let report = run_one(|t| {
            let ui = counter(t);
            t.open("counter", ui)?;
            let _panics = t.require_ui()?.on_frame(|_| panic!("every frame"));
            t.click("#more")
        });
        let step = &report.steps[1];
        assert_eq!(step.status, Status::Error);
        let why = step.error.as_ref().unwrap().to_string();
        assert_eq!(why, "Panicked: every frame");
        assert!(step.captures.is_empty());
        assert_eq!(step.log, ["There is no capture: Panicked: every frame"]);
    }

    #[test]
    fn steps_in_a_step_are_their_own_and_checks_are_not() {
        let report = pass(|t| {
            t.open("counter", counter(t))?;
            t.group("twice", |t| {
                t.step("outer", |t| {
                    t.check("before", true);
                    t.click("#more")?;
                    t.check_text("#count", "1");
                    t.log("a line");
                    t.attach("key", "value");
                    Ok(())
                })
            })?;
            t.check("after", true);
            Ok(())
        });
        assert_eq!(
            names(&report.steps),
            ["open counter", "outer", "click #more", "check after"]
        );
        let outer = &report.steps[1];
        assert_eq!(
            (outer.checks.len(), &*outer.log),
            (2, &["a line".to_owned()][..])
        );
        assert_eq!(outer.attachments["key"], "value");
        let groups: Vec<_> = report
            .steps
            .iter()
            .map(|own| own.group.as_deref())
            .collect();
        assert_eq!(groups, [None, Some("twice"), Some("twice"), None]);
        assert!(outer.duration_ms >= report.steps[2].duration_ms);
    }

    #[test]
    fn two_runs_have_the_same_report() {
        let once = || {
            let scenario = Scenario::new("test", "", |t| {
                t.open("counter", counter(t))?;
                t.take("a", TakeOptions::default(), |t| t.click("#more"))?;
                t.type_into("#name", "Ann")?;
                t.screenshot("end")
            });
            let config = RunConfig {
                record_fps: NonZeroU32::new(30),
                ..RunConfig::default()
            };
            run(&config, &[scenario])
        };
        let (first, second) = (once(), once());
        assert!(first.is_pass(), "{}", first.summary());
        assert_eq!(first, second);
        assert_eq!(first.totals.captures, 1);
        let saved = serde_json::to_string(&first).unwrap();
        assert_eq!(serde_json::from_str::<RunReport>(&saved).unwrap(), first);
    }
}

mod selecting {
    use super::*;

    fn scenarios() -> Vec<Scenario> {
        let make = |name: &str, tag: &str| {
            let options = ScenarioOptions {
                tags: vec![tag.to_owned()],
                ..ScenarioOptions::default()
            };
            let body = |t: &mut TestContext| t.wait_ms(10);
            Scenario::new(name, "group", body).with(options)
        };
        vec![make("c", "slow"), make("a", "fast"), make("b", "fast")]
    }

    fn ran(report: &RunReport) -> Vec<&str> {
        report.scenarios.iter().map(|own| &*own.name).collect()
    }

    #[test]
    fn what_is_selected_runs_by_name() {
        let ran_with = |selection, exclusion| {
            let config = RunConfig {
                selection: Selection::parse(selection).unwrap(),
                exclusion: Selection::parse(exclusion).unwrap(),
                ..RunConfig::default()
            };
            ran(&run(&config, &scenarios())).join(" ")
        };
        assert_eq!(ran_with("all", ""), "a b c");
        assert_eq!(ran_with("tag:fast, c", "b"), "a c");
        assert_eq!(ran_with("typo", ""), "<selection>");
        assert_eq!(ran_with("all", "group:group"), "<selection>");
        assert!(!run(&RunConfig::default(), &[]).is_pass());
    }

    #[test]
    fn a_plan_of_one_shard_is_the_whole_run() {
        let config = RunConfig {
            shard: Some(Shard { index: 0, count: 1 }),
            ..RunConfig::default()
        };
        let single = run(&config, &scenarios());
        assert_eq!(ran(&single), ["a", "b", "c"]);
        let merged = RunReport::merge(vec![("shard0".to_owned(), Ok(single))]);
        assert_eq!(merged, run(&RunConfig::default(), &scenarios()));
    }

    #[test]
    fn shards_run_everything_once_between_them() {
        let weights = run(&RunConfig::default(), &scenarios()).durations();
        assert_eq!(weights.len(), 3);
        for weights in [shard::Weights::new(), weights] {
            let part = |index| {
                let config = RunConfig {
                    shard: Some(Shard { index, count: 5 }),
                    weights: weights.clone(),
                    ..RunConfig::default()
                };
                let report = run(&config, &scenarios());
                assert!(report.is_pass(), "one with nothing to do is fine");
                (format!("shard{index}"), Ok(report))
            };
            let merged = RunReport::merge((0..5).map(part).collect());
            assert!(merged.is_pass(), "{}", merged.summary());
            assert_eq!(ran(&merged), ["a", "b", "c"]);
        }
    }

    #[test]
    fn one_that_cannot_run_here_is_skipped_and_says_why() {
        let options = ScenarioOptions {
            skip_reason: Some("no printer".to_owned()),
            ..ScenarioOptions::default()
        };
        let report = run_with(options, &RunConfig::default(), |_| panic!("it runs"));
        assert_eq!(report.status, Status::Skipped);
        assert_eq!(report.skip_reason.as_deref(), Some("no printer"));
    }
}

mod time {
    use super::*;

    #[test]
    fn waiting_ends_when_it_holds() {
        pass(|t| {
            let ui = counter(t);
            let (ticks, label) = (Cell::new(0), ui.root.find("count").unwrap());
            ui.root.on(EventKind::Tick, move |_| {
                ticks.set(ticks.get() + 1);
                let label = label.widget::<TextElement>().unwrap();
                label.set_text(Text::literal(format!("tick {}", ticks.get())));
            });
            t.open("ticking", ui)?;
            let before = t.elapsed();
            t.wait_for_text("#count", "tick 20")?;
            let took = (t.elapsed() - before).as_millis();
            t.check("a second has twenty ticks", (900..=1_000).contains(&took));
            t.wait_for_text_containing("#count", "2")?;
            t.wait_for("#count")?;
            t.wait_until("nothing", |_| true)?;
            let ticks = t.ticks.get();
            t.wait_ticks(3)?;
            t.check_equals("three ticks", ticks + 3, t.ticks.get());
            Ok(())
        });
    }

    #[test]
    fn forever_is_until_the_scenario_is_out_of_time() {
        let options = ScenarioOptions {
            scenario_timeout_ms: 300,
            ..ScenarioOptions::default()
        };
        let report = run_with(options, &RunConfig::default(), |t| {
            let (here, there) = t.wire(u64::MAX);
            t.wait_ticks(2)?;
            here.send(json!("never"));
            t.check("it is on its way", there.receive().is_none());
            t.wait_ticks(u64::MAX)
        });
        assert_eq!(report.steps[1].status, Status::Pass);
        assert!(report.error.unwrap().to_string().contains("300 ms"));
    }

    #[test]
    fn waiting_for_what_never_comes_says_what_there_was() {
        let options = ScenarioOptions {
            timeout_ms: 200,
            ..ScenarioOptions::default()
        };
        let report = run_with(options, &RunConfig::default(), |t| {
            t.open("counter", counter(t))?;
            t.wait_for_text("#count", "9")
        });
        let step = &report.steps[1];
        let why = step.error.as_ref().unwrap().to_string();
        assert_eq!(why, r##"After 200 ms, still: #count says "0""##);
        assert!((200..240).contains(&step.duration_ms));
        assert!(failure(|t| t.wait_for("#x")).ends_with("still: No UI is open"));
    }

    #[test]
    fn a_scenario_has_so_much_time_and_no_more() {
        let options = ScenarioOptions {
            scenario_timeout_ms: 500,
            on_error: ErrorPolicy::Continue,
            ..ScenarioOptions::default()
        };
        let cleaned = Rc::new(Cell::new(false));
        let seen = Rc::clone(&cleaned);
        let report = run_with(options, &RunConfig::default(), move |t| {
            let cleaned = Rc::clone(&cleaned);
            t.teardown("clean up", move |t| {
                t.wait_ms(100)?;
                cleaned.set(true);
                Ok(())
            });
            loop {
                t.wait_ms(100)?;
            }
        });
        assert_eq!(report.status, Status::Error);
        let why = report.error.unwrap().to_string();
        assert_eq!(why, "The scenario is not over after 500 ms");
        assert!(seen.get(), "cleaning up is not timed");
    }

    #[test]
    fn a_hold_is_only_for_who_watches() {
        let took = |record_fps| {
            let config = RunConfig {
                record_fps,
                ..RunConfig::default()
            };
            run_with(ScenarioOptions::default(), &config, |t| t.hold(1_000)).duration_ms
        };
        assert_eq!(took(None), 0);
        assert!((1_000..1_040).contains(&took(NonZeroU32::new(30))));
    }
}

mod gestures {
    use super::*;

    type Heard = Rc<RefCell<Vec<UIEvent>>>;

    /// Notes these events of the root.
    fn listen(ui: &UI, kinds: &[EventKind]) -> Heard {
        let heard = Heard::default();
        for kind in kinds {
            let heard = Rc::clone(&heard);
            ui.root
                .on(*kind, move |event| heard.borrow_mut().push(event.clone()));
        }
        heard
    }

    fn kinds(heard: &Heard) -> Vec<EventKind> {
        heard.take().iter().map(|event| event.kind).collect()
    }

    #[test]
    fn what_cannot_be_clicked_is_an_error() {
        const ODD: &str = r#"<ui><root id="root" style="width: 200; height: 100">
            <element id="flat" style="width: 60; height: 0"/>
            <button id="far" style="position: absolute; left: 5000; width: 10; height: 10"/>
            <button id="under" style="position: absolute; left: 0; width: 50; height: 50"/>
            <element id="over" style="position: absolute; left: 0; width: 50; height: 50"/>
        </root></ui>"#;
        for (target, why) in [
            ("#flat", "has no size"),
            ("#far", "is off the screen"),
            ("#under", "is covered or clipped"),
            ("#gone", "Nothing matches"),
            ("#root *", "elements match"),
            ("#a, #b", "is a list of selectors"),
        ] {
            let said = failure(move |t| {
                t.open("odd", t.stage.load(ODD)?)?;
                t.click(target)
            });
            assert!(said.contains(why), "{target}: {said}");
        }
        let elsewhere = failure(|t| {
            t.open("counter", counter(t))?;
            let more = t.el("#more")?;
            t.open("another", counter(t))?;
            t.click(&more)
        });
        assert!(elsewhere.contains("is not in this UI"), "{elsewhere}");
    }

    #[test]
    fn it_is_clicked_by_selector_by_element_and_by_place() {
        pass(|t| {
            t.open("counter", counter(t))?;
            let more = t.el("#more")?;
            t.click(&more)?;
            t.click(more.position() + Vec2::splat(3.0))?;
            t.check_text("#count", "2");
            t.hover("#more")?;
            t.check_hovered("#more");
            t.check("not the other", !t.el("#name")?.has_class("__hovered__"));
            // The path of a report leads back.
            let path = target::path_of(&more);
            t.check("by its path", t.by_path(&path) == Some(more));
            Ok(())
        });
    }

    #[test]
    fn buttons_and_double_clicks_are_told_apart() {
        pass(|t| {
            let ui = counter(t);
            let clicks = [EventKind::Click, EventKind::DoubleClick];
            let heard = listen(&ui, &clicks);
            t.open("counter", ui)?;
            t.right_click("#more")?;
            t.middle_click("#more")?;
            let buttons: Vec<_> = heard.take().iter().map(|event| event.button).collect();
            assert_eq!(buttons, [1, 2]);
            t.double_click("#more")?;
            assert_eq!(kinds(&heard), [clicks[0], clicks[0], clicks[1]]);
            t.wait_ms(300)?;
            t.shift_click("#more")?;
            let shifted: Vec<_> = heard.take().iter().map(|own| own.modifiers.shift).collect();
            assert_eq!(shifted, [true]);
            t.wait_ms(300)?;
            t.click("#more")?;
            assert!(!heard.take()[0].modifiers.shift, "it was let go");
            Ok(())
        });
    }

    #[test]
    fn typing_goes_where_the_focus_is() {
        pass(|t| {
            t.open("counter", counter(t))?;
            t.type_text("lost")?;
            t.check_value("#name", "");
            t.focus("#name")?;
            t.check_focused("#name");
            t.type_text("one two")?;
            t.check_value("#name", "one two");
            t.type_into("#name", "three")?;
            t.check_value("#name", "three");
            let ctrl = Modifiers { ctrl: true, ..NONE };
            t.key(65, ctrl)?;
            t.key(67, ctrl)?;
            assert_eq!(*t.game.clipboard.borrow(), "three");
            t.key(keys::END, NONE)?;
            t.key(86, ctrl)?;
            t.check_value("#name", "threethree");
            t.blur()?;
            t.check("nothing has the focus", t.require_ui()?.focused().is_none());
            Ok(())
        });
    }

    #[test]
    fn a_key_can_be_held() {
        pass(|t| {
            let ui = counter(t);
            let heard = listen(&ui, &[EventKind::MouseDown, EventKind::MouseWheel]);
            t.open("counter", ui)?;
            t.key_down(input::LEFT_ALT)?;
            t.click("#more")?;
            t.scroll("#more", -3.0)?;
            t.key_up(input::LEFT_ALT)?;
            t.click("#more")?;
            let heard = heard.take();
            let alt: Vec<_> = heard.iter().map(|event| event.modifiers.alt).collect();
            assert_eq!(alt, [true, true, false]);
            assert_eq!(heard[1].delta, Vec2::new(0.0, -3.0));
            Ok(())
        });
    }

    #[test]
    fn a_drag_starts_goes_over_and_is_dropped() {
        const PAIR: &str = r#"<ui><root id="root" style="width: 200; height: 100">
            <element id="from" style="width: 40; height: 40"/>
            <element id="to" style="width: 40; height: 40"/>
        </root></ui>"#;
        let report = pass(|t| {
            let ui = t.stage.load(PAIR)?;
            let from = ui.root.find("from").unwrap();
            // As the inventory does it: once the pointer leaves with the button down.
            let is_down = Rc::new(Cell::new(false));
            let pressed = Rc::clone(&is_down);
            from.on(EventKind::MouseDown, move |_| pressed.set(true));
            from.on(EventKind::MouseLeave, move |event| {
                if is_down.take() {
                    let drag = Drag::new("a stone", Texture::default());
                    event.current.start_drag(drag);
                }
            });
            let dropped: Rc<RefCell<Vec<String>>> = Rc::default();
            let to = ui.root.find("to").unwrap();
            for kind in [
                EventKind::DragEnter,
                EventKind::DragUpdate,
                EventKind::DragPerform,
            ] {
                let dropped = Rc::clone(&dropped);
                to.on(kind, move |event| {
                    let what = event.drag.as_ref().and_then(Drag::object::<&str>);
                    let line = format!("{:?} {}", event.kind, what.unwrap());
                    dropped.borrow_mut().push(line);
                });
            }
            t.open("pair", ui)?;
            t.drag("#from", "#to")?;
            let dropped = dropped.take();
            assert_eq!(dropped[0], "DragEnter a stone");
            assert_eq!(dropped[1], "DragUpdate a stone");
            assert_eq!(dropped.last().unwrap(), "DragPerform a stone");
            assert!(!t.require_ui()?.is_dragging());
            // Nothing comes along from there, which is no error but worth knowing.
            t.drag("#to", Vec2::new(150.0, 90.0))
        });
        assert!(report.steps[1].log.is_empty());
        assert_eq!(report.steps[2].log, ["Nothing is being dragged"]);
    }

    #[test]
    fn files_are_dropped_on_what_is_there() {
        pass(|t| {
            let ui = counter(t);
            let heard = listen(&ui, &[EventKind::FileDrop]);
            t.open("counter", ui)?;
            t.drop_files("#name", vec!["a.png".into()])?;
            let event = heard.take().remove(0);
            assert_eq!(
                event.dropped_files,
                ["a.png".as_ref()] as [&std::path::Path; 1]
            );
            assert_eq!(*event.target.id(), *"name");
            Ok(())
        });
    }
}

mod checking {
    use super::*;

    #[test]
    fn every_check_can_hold_and_can_not() {
        let report = run_one(|t| {
            t.open("counter", counter(t))?;
            t.hover("#more")?;
            t.focus("#name")?;
            t.el("#count")?.set_visible(false);
            t.el("#name")?.add_class("wide");
            let is_small = |area: crate::nodegraph::gui::Area| area.size().x < 80.0;
            // What holds, and the same where it does not.
            for (name, other) in [("#more", "#name"), ("#name", "#more")] {
                let first = name == "#more";
                assert_eq!(t.check_hovered(name), first);
                assert_eq!(t.check_focused(other), first);
                assert_eq!(t.check_class(other, "wide"), first);
                assert_eq!(t.check_bounds(name, is_small), first);
                assert_eq!(t.check_value(other, ""), first);
            }
            assert!(t.check_visible("#more") && !t.check_visible("#count"));
            assert!(t.check_hidden("#count") && !t.check_hidden("#more"));
            assert!(t.check_hidden("#gone") && !t.check_visible("#gone"));
            assert!(t.check_count("button", 1) && !t.check_count("button", 2));
            assert!(t.check_count("#gone", 0) && !t.check_count("#a, #b", 0));
            assert!(t.check_exists("#more") && !t.check_exists("#gone"));
            assert!(t.check_text_contains("#more", "or") && !t.check_text("#more", "or"));
            assert!(!t.check_text_contains("#root *", "or"), "which of them?");
            assert!(t.require("it is", true).is_ok());
            t.require("the sky is green", false)
        });
        assert_eq!(report.status, Status::Error);
        let why = report.error.unwrap().to_string();
        assert_eq!(why, "It takes that the sky is green");
        for step in &report.steps {
            for check in step.checks.iter().filter(|check| !check.passed) {
                assert!(check.actual.is_some(), "{check:?}");
            }
        }
    }

    #[test]
    fn a_value_is_compared_as_json() {
        let report = pass(|t| {
            let bar = r#"<ui><root><progress-bar id="bar"/></root></ui>"#;
            t.open("bar", t.stage.load(bar)?)?;
            let bar = t.el("#bar")?;
            let bar = bar.widget::<crate::gui::ui::elements::range::ProgressBar>();
            bar.unwrap().set_value(1.0, true);
            t.check_value("#bar", 1.0);
            t.check_value("#bar", 1);
            Ok(())
        });
        assert_eq!(report.steps.len(), 3);
        let odd = run_one(|t| {
            t.open("counter", counter(t))?;
            assert!(!t.check_value("#count", 0), "a text is not a number");
            // JSON has no keys but strings, so this is no value at all.
            let no_json = std::collections::BTreeMap::from([(vec![1], 1)]);
            assert!(!t.check_value("#count", no_json));
            assert!(!t.check_value("#root", Value::Null), "it has none");
            Ok(())
        });
        assert_eq!(odd.status, Status::Fail);
    }

    #[test]
    fn a_screenshot_is_of_the_frame_after() {
        let report = pass(|t| {
            t.open("counter", counter(t))?;
            t.click("#more")?;
            t.screenshot("clicked")?;
            t.screenshot_element("label", "#count")?;
            t.el("#count")?.layout().left(5_000.0);
            t.screenshot_element("away", "#count")?;
            t.close()?;
            t.check("nothing is open", t.ui().is_none());
            Ok(())
        });
        let full = &report.steps[2].captures[0];
        assert_eq!((&*full.label, full.kind), ("clicked", CaptureKind::Full));
        let count = full.elements.iter().find(|own| own.path.contains("#count"));
        assert_eq!(count.unwrap().value, Some(json!("1")));
        let label = &report.steps[3].captures[0];
        assert_eq!(label.kind, CaptureKind::Element);
        assert!(label.elements.len() < full.elements.len());
        let away = &report.steps[4];
        assert!(away.captures.is_empty());
        assert_eq!(away.log, ["The element is off the screen"]);
    }

    #[test]
    fn the_screen_is_as_large_as_the_scale_leaves_it() {
        let options = ScenarioOptions {
            gui_scale: Some(4),
            ..ScenarioOptions::default()
        };
        let report = run_with(options, &RunConfig::default(), |t| {
            t.open("counter", counter(t))?;
            let size = t.require_ui()?.screen();
            t.check_equals("a quarter", Size::of(480, 270), size);
            Ok(())
        });
        assert_eq!(report.status, Status::Pass);
    }
}

mod sides {
    use super::*;

    /// A server that counts, and a client that shows what it is told and asks for more.
    fn connect(t: &mut TestContext, latency: u64) -> Result<Rc<Cell<i64>>, Failure> {
        let (server, client) = t.wire(latency);
        let count = Rc::new(Cell::new(0));

        let ui = t.stage.load(r#"<ui><root id="menu"/></ui>"#)?;
        let counted = Rc::clone(&count);
        ui.root.on(EventKind::Tick, move |_| {
            while let Some(message) = server.receive() {
                counted.set(counted.get() + message["add"].as_i64().unwrap_or(0));
                server.send(json!(counted.get()));
            }
        });
        t.as_role("server", |t| t.open("menu", ui))?;

        let ui = t.stage.load(COUNTER)?;
        say(&ui, "count", "0");
        let label = ui.root.find("count").unwrap();
        let wire = client.clone();
        ui.root.on(EventKind::Tick, move |_| {
            while let Some(Value::Number(count)) = wire.receive() {
                let label = label.widget::<TextElement>().unwrap();
                label.set_text(Text::literal(count.to_string()));
            }
        });
        let more = ui.root.find("more").unwrap();
        let send = move |_: &mut UIEvent| client.send(json!({ "add": 2 }));
        more.widget::<Button>().unwrap().on_click(send);
        t.as_role("A", |t| t.open("counter", ui))?;
        Ok(count)
    }

    #[test]
    fn a_click_goes_to_the_server_and_comes_back() {
        let report = pass(|t| {
            let count = connect(t, 3)?;
            t.as_role("A", |t| {
                t.click("#more")?;
                t.check_text("#count", "0");
                Ok(())
            })?;
            t.check_equals("it is still on its way", 0, count.get());
            let server = Rc::clone(&count);
            t.as_role("A", |t| {
                t.wait_for_sync(
                    "the count",
                    move |_| server.get().to_string(),
                    |t| t.text("#count").unwrap_or_default(),
                )?;
                // They agreed before it had come to either.
                t.wait_for_text("#count", "2")
            })?;
            t.check_equals("it has arrived", 2, count.get());
            Ok(())
        });
        let roles: Vec<_> = report.steps.iter().map(|own| own.role.as_deref()).collect();
        assert_eq!(roles[..3], [Some("server"), Some("A"), Some("A")]);
        assert_eq!(roles.last(), Some(&None));
    }

    #[test]
    fn two_that_never_agree_say_who_is_behind() {
        let why = failure(|t| {
            let count = connect(t, 1)?;
            count.set(5);
            t.as_role("A", |t| {
                let server = move |_: &TestContext| count.get().to_string();
                let client = |t: &TestContext| t.text("#count").unwrap_or_default();
                t.wait_for_sync("the count", server, client)
            })
        });
        assert!(
            why.ends_with(r#"the count: the server has "5", and the client "0""#),
            "{why}"
        );
    }

    #[test]
    fn everybody_has_a_mouse_and_a_screen_of_their_own() {
        pass(|t| {
            for role in ["A", "B"] {
                t.as_role(role, |t| t.open("counter", counter(t)))?;
            }
            t.as_role("A", |t| t.click("#more"))?;
            t.as_role("B", |t| {
                t.check_text("#count", "0");
                t.check("its mouse has not moved", t.cursor().x < 0.0);
                Ok(())
            })?;
            t.as_role("A", |t| {
                t.check_text("#count", "1");
                Ok(())
            })?;
            t.check("nobody else has one", t.ui().is_none());
            Ok(())
        });
    }

    #[test]
    fn a_message_takes_its_time_and_keeps_its_place() {
        pass(|t| {
            let (here, there) = t.wire(0);
            here.send(json!(1));
            here.send(json!(2));
            assert_eq!(there.receive(), None, "never at once");
            t.wait_ticks(1)?;
            assert_eq!(here.receive(), None, "it is not for the one who sent it");
            assert_eq!(there.receive(), Some(json!(1)));
            assert_eq!(there.receive(), Some(json!(2)));
            assert_eq!(there.receive(), None);
            Ok(())
        });
    }
}

mod recording {
    use super::*;

    fn recorded(
        body: impl Fn(&mut TestContext) -> Result<(), Failure> + 'static,
    ) -> ScenarioReport {
        let config = RunConfig {
            record_fps: NonZeroU32::new(50),
            ..RunConfig::default()
        };
        run_with(ScenarioOptions::default(), &config, body)
    }

    fn whole() -> TakeOptions {
        TakeOptions::default()
    }

    #[test]
    fn a_take_in_a_test_is_only_its_steps() {
        let report = pass(|t| {
            t.open("counter", counter(t))?;
            t.take("click", whole(), |t| {
                t.caption("en", "Click it");
                t.zoom(target::bounds_of(&t.el("#more")?), 5_000)?;
                t.spotlight(None);
                t.click("#more")
            })?;
            t.zoom_out(5_000)?;
            t.check_text("#count", "1");
            Ok(())
        });
        assert!(report.takes.is_empty());
        assert_eq!(names(&report.steps)[1], "click #more");
        assert!(report.duration_ms < 500);
    }

    #[test]
    fn a_take_in_which_nothing_happens_is_empty() {
        let report = recorded(|t| {
            t.open("counter", counter(t))?;
            t.hover(Vec2::new(480.0, 270.0))?;
            t.take("nothing", whole(), |_| Ok(()))?;
            t.replay(&Recording::default())
        });
        assert_eq!(report.status, Status::Pass);
        let take = &report.takes[0];
        assert_eq!((&take.events[..], take.frames), (&[][..], 0));
        assert_eq!((take.seconds(), take.inputs().count()), (0.0, 0));
        assert!(take.captions.is_empty() && take.poster.is_none());
        assert_eq!(take.size, (1920, 1080));
        assert_eq!(Recording::default().seconds(), 0.0);
    }

    #[test]
    fn a_take_is_paced_and_says_what_happened_when() {
        let report = recorded(|t| {
            t.open("counter", counter(t))?;
            let options = TakeOptions {
                poster_ms: Some(100),
                ..whole()
            };
            t.take("click", options, |t| {
                t.caption("en", "Click it");
                t.click("#more")?;
                t.caption("en", "");
                t.focus("#name")?;
                t.type_text("Hi.")?;
                t.hold(500)
            })?;
            t.check_text("#count", "1");
            t.check_value("#name", "Hi.");
            Ok(())
        });
        assert_eq!(report.status, Status::Pass, "{:#?}", report.steps);
        let take = &report.takes[0];
        assert_eq!(take.fps, 50);
        assert!((1.0..6.0).contains(&take.seconds()), "{}", take.seconds());
        let moves = |input: &InputEvent| matches!(input, InputEvent::Move(_));
        let moves = take.inputs().filter(|(_, input)| moves(input)).count();
        assert!(moves > 5, "it travelled");
        let at = |wanted: InputEvent| {
            let mut inputs = take.inputs();
            inputs.find(|(_, input)| **input == wanted).unwrap().0
        };
        let held = at(InputEvent::Release(0)) - at(InputEvent::Press(0));
        assert!((3..=6).contains(&held), "70 to 105 ms at 50 a second");
        assert!(at(InputEvent::Char('H')) < at(InputEvent::Char('.')));
        assert!(take.captions["en"].contains("Click it"));
        let poster = take.poster.as_ref().unwrap();
        assert!(
            poster
                .elements
                .iter()
                .any(|own| own.value == Some(json!("0")))
        );
        let steps = take.events.iter().filter_map(|event| match &event.what {
            Happening::Step(name) => Some(&**name),
            _ => None,
        });
        let steps: Vec<_> = steps.collect();
        assert_eq!(
            steps,
            ["click #more", "focus #name", "type \"Hi.\"", "500 ms"]
        );
    }

    #[test]
    fn what_was_recorded_can_be_done_again() {
        let report = recorded(|t| {
            // Each in a game of its own, or what they say would differ by what came before.
            t.open("counter", counter(t))?;
            t.take("some", whole(), |t| {
                t.double_click("#more")?;
                t.click("#name")?;
                t.type_text("again\t")?;
                t.blur()?;
                t.type_into("#name", "and again")
            })?;
            t.check_value("#name", "and again");
            t.check_text("#count", "2");
            t.screenshot("first")?;
            let take = t.report.takes[0].clone();
            t.open("another", counter(t))?;
            t.replay(&take)?;
            t.screenshot("second")
        });
        assert_eq!(report.status, Status::Pass, "{:#?}", report.steps);
        let shots = report.steps.iter().flat_map(|step| &step.captures);
        let shots: Vec<_> = shots.map(|shot| &shot.elements).collect();
        assert_eq!(shots.len(), 2);
        assert_eq!(shots[0], shots[1]);
    }

    #[test]
    fn a_host_sees_every_frame_and_what_goes_on_top() {
        let frames: Rc<RefCell<Vec<record::Overlay>>> = Rc::default();
        let all = Rc::new(Cell::new(0));
        let (seen, counted) = (Rc::clone(&frames), Rc::clone(&all));
        let scenario = Scenario::new("test", "", |t| {
            t.open("counter", counter(t))?;
            let options = TakeOptions {
                region: Some(Region::Element("#root".to_owned())),
                burn_captions: Some("en".to_owned()),
                ..TakeOptions::default()
            };
            t.take("tour", options, |t| {
                t.caption("en", "Look");
                t.caption("de", "Schau");
                let more = t.el("#more")?;
                t.spotlight(Some(&more));
                t.zoom(target::bounds_of(&more), 200)?;
                t.shift_click(&more)?;
                more.remove_self();
                t.frame()?;
                t.zoom_out(200)?;
                t.frame()
            })
        });
        let config = RunConfig {
            record_fps: NonZeroU32::new(60),
            ..RunConfig::default()
        };
        let report = run_shown(&config, &[scenario], move |shown| {
            counted.set(counted.get() + 1);
            assert!(shown.role.is_empty());
            seen.borrow_mut().extend(shown.overlay.clone());
        });
        assert!(report.is_pass(), "{}", report.summary());
        let take = &report.scenarios[0].takes[0];
        let frames = frames.take();
        assert_eq!(frames.len() as u64, take.frames);
        assert!(all.get() > frames.len(), "and those without a take");
        assert_eq!(take.captions.len(), 2);

        let (first, last) = (&frames[0], frames.last().unwrap());
        assert_eq!(first.camera, take.region);
        assert_eq!(first.caption.as_deref(), Some("Look"));
        assert!(first.spotlight.is_some() && last.spotlight.is_none());
        let widths: Vec<_> = frames.iter().map(|own| own.camera.size().x).collect();
        let closest = widths.iter().copied().fold(f32::MAX, f32::min);
        assert!(closest < widths[0] && last.camera == take.region);
        assert!(frames.iter().any(|own| own.ripples.len() == 1));
        let keys = frames.iter().flat_map(|own| &own.keys);
        let mut keys = keys.map(|key| &*key.text);
        assert!(keys.any(|text| text == "Shift + Click"));
        assert!(frames.iter().all(|own| own.cursor.is_some()));
    }

    #[test]
    fn a_take_in_a_take_leaves_the_first_alone() {
        let config = RunConfig {
            record_fps: NonZeroU32::new(50),
            ..RunConfig::default()
        };
        let options = ScenarioOptions {
            on_error: ErrorPolicy::Continue,
            ..ScenarioOptions::default()
        };
        let report = run_with(options, &config, |t| {
            t.open("counter", counter(t))?;
            t.take("outer", whole(), |t| {
                t.take("inner", whole(), |t| t.click("#more"))?;
                t.type_into("#name", "after")
            })
        });
        assert_eq!(report.status, Status::Error);
        assert_eq!(report.takes.len(), 1);
        let mut inputs = report.takes[0].inputs();
        assert!(inputs.any(|(_, input)| *input == InputEvent::Char('r')));
    }

    #[test]
    fn time_passes_at_any_rate() {
        let config = RunConfig {
            record_fps: Some(NonZeroU32::MAX),
            ..RunConfig::default()
        };
        let report = run_with(ScenarioOptions::default(), &config, |t| {
            t.open("counter", counter(t))?;
            t.take("fast", whole(), |t| t.wait_ms(100))?;
            t.replay(&Recording {
                fps: u32::MAX,
                frames: 100,
                ..Recording::default()
            })
        });
        assert_eq!(report.status, Status::Pass);
        assert_eq!(report.takes[0].seconds(), 0.1);
        assert!(report.steps.last().unwrap().duration_ms >= 100);
    }

    #[test]
    fn a_step_in_a_take_settles_like_any_other() {
        let report = recorded(|t| {
            let ui = counter(t);
            let (label, name) = (
                ui.root.find("count").unwrap(),
                ui.root.find("name").unwrap(),
            );
            ui.root.on(EventKind::Tick, move |_| {
                let text = if name.is_focused() { "yes" } else { "no" };
                let label = label.widget::<TextElement>().unwrap();
                label.set_text(Text::literal(text));
            });
            t.open("focus", ui)?;
            t.take("focus", whole(), |t| {
                t.focus("#name")?;
                t.check_text("#count", "yes");
                t.blur()?;
                t.check_text("#count", "no");
                Ok(())
            })
        });
        assert_eq!(report.status, Status::Pass, "{:#?}", report.steps);
    }

    #[test]
    fn a_take_that_cannot_be_is_an_error_and_one_cut_short_is_kept() {
        let report = recorded(|t| {
            t.open("counter", counter(t))?;
            t.take("outer", whole(), |t| {
                t.click("#more")?;
                t.take("inner", whole(), |_| Ok(()))
            })
        });
        let why = report.error.unwrap().to_string();
        assert_eq!(why, "The take 'outer' is not over yet");
        assert_eq!(report.takes.len(), 1);
        assert!(report.takes[0].frames > 0);

        let panics = recorded(|t| {
            t.open("counter", counter(t))?;
            t.take("some", whole(), |_| panic!("no"))
        });
        assert_eq!(panics.takes.len(), 1);
        let nothing = recorded(|t| t.take("none", whole(), |_| Ok(())));
        assert_eq!(nothing.error.unwrap().to_string(), "No UI is open");
        let tiny = recorded(|t| {
            t.open("counter", counter(t))?;
            let options = TakeOptions {
                scale: 0.0,
                ..whole()
            };
            t.take("none", options, |_| Ok(()))
        });
        assert_eq!(
            tiny.error.unwrap().to_string(),
            "There is nothing to record"
        );
        assert!(tiny.takes.is_empty());
    }

    #[test]
    fn a_menu_is_walked_across_and_then_along() {
        use crate::gui::ui::elements::menu::Menu;
        use crate::gui::ui::util::MenuBuilder;

        let report = recorded(|t| {
            t.open("counter", counter(t))?;
            let mut menu = MenuBuilder::default();
            menu.branch("more", |more| {
                more.leaf("one", || {});
                more.leaf("two", || {});
            });
            let tools = t.stage.tools.clone();
            let menu = Menu::open(&tools, &t.require_ui()?, &menu.build(), Vec2::ZERO);
            let menu = menu.unwrap();
            t.frames(2)?;
            let entry = |menu: &crate::gui::ui::widget::UIElement, at: usize| {
                menu.widget::<Menu>().unwrap().entries()[at].1.clone()
            };
            t.take("menu", whole(), |t| {
                t.hover(&entry(&menu, 0))?;
                let inner = menu.widget::<Menu>().unwrap().opened().unwrap();
                t.hover(&entry(&inner, 1))?;
                t.check("it is still open", inner.ui().is_some());
                Ok(())
            })
        });
        assert_eq!(report.status, Status::Pass, "{:#?}", report.steps);
        // On the second way, no step goes in both directions.
        let take = &report.takes[0];
        let is_hover = |event: &record::Event| match &event.what {
            Happening::Step(name) => name.starts_with("hover"),
            _ => false,
        };
        let second = take.events.iter().rposition(is_hover).unwrap();
        let moves = take.events[second..]
            .iter()
            .filter_map(|event| match event.what {
                Happening::Input(InputEvent::Move(at)) => Some(at),
                _ => None,
            });
        let moves: Vec<_> = moves.collect();
        assert!(moves.len() > 5);
        let turns = moves.windows(2).filter(|pair| {
            let by = (pair[1] - pair[0]).abs();
            by.x > 1e-3 && by.y > 1e-3
        });
        assert!(turns.count() <= 1, "but for the one at the corner");
    }
}

#[test]
fn a_scenario_may_bring_a_game_of_its_own() {
    use crate::gui::ui::elements::Game;
    struct Shouting;
    impl Game for Shouting {
        fn text_width(&self, text: &str, _: &crate::utils::xml::TextStyle) -> f32 {
            text.len() as f32 * 60.0
        }
    }
    pass(|t| {
        t.stage = Stage::new(Shouting);
        t.open("counter", counter(t))?;
        t.click("#name")?;
        t.type_text("x")?;
        t.check_value("#name", "x");
        assert_eq!(
            t.stage.tools.game.text_width("ab", &Default::default()),
            120.0
        );
        let label = t.el("#count")?;
        assert_eq!(
            label.widget::<TextElement>().unwrap().value(),
            Text::literal("0")
        );
        Ok(())
    });
}
