//! The recordings of `test/uitest/`: `RecorderOutputsRecording`, `VideoClockRecording` and
//! `VideoDemoFormRecording`, which make a video and then check that it is what was asked for.
//!
//! In a binary of its own, for these are about the harness and all others are about what is in it. They are the
//! only ones that run with [`record_fps`](RunConfig::record_fps).
//!
//! There is no video here: encoding one is the host's. What is asked of the files of one is asked of the
//! [`Recording`], and what Java reads from the header of the poster is its [`size`](Recording::size).
//! `VideoClockRecording` compares the clock of the game to the frames of the video. The harness has one clock
//! for both, so what is left is that it keeps it.
//!
//! Dropped is `VideoDemoGraphRecording`. That a node is dragged, that Ctrl+Z puts all back after they were
//! arranged, and that Ctrl+A selects them is in `nodegraphtookit_edit`, without a camera.

use std::cell::{Cell, RefCell};
use std::collections::BTreeSet;
use std::fs;
use std::num::NonZeroU32;
use std::rc::Rc;

use glam::Vec2;
use serde_json::{Value, json};
use uuid::Uuid;

use ldlib2::gui::ui::elements::Bindable;
use ldlib2::gui::ui::elements::controls::Button;
use ldlib2::gui::ui::elements::selector::Selector;
use ldlib2::gui::ui::elements::text::{Text, TextElement};
use ldlib2::gui::ui::widget::{EventKind, Modifiers, UI, UIElement};
use ldlib2::uitest::record::{Happening, Recording, Region, TakeOptions};
use ldlib2::uitest::report::RunReport;
use ldlib2::uitest::target::bounds_of;
use ldlib2::uitest::{Failure, InputEvent, RunConfig, Scenario, TestContext, run};

/// Runs one that must pass, and records it.
#[track_caller]
fn record(
    name: &str,
    body: impl Fn(&mut TestContext) -> Result<(), Failure> + 'static,
) -> RunReport {
    let config = RunConfig {
        record_fps: NonZeroU32::new(60),
        ..RunConfig::default()
    };
    let report = run(&config, &[Scenario::new(name, "record", body)]);
    assert!(report.is_pass(), "{}", report.summary());
    report
}

/// A button that has a text say something else.
fn on_press(ui: &UI, button: &str, text: &str, say: impl Fn(&str) -> String + 'static) {
    let label = ui.root.find(text).unwrap();
    let button = ui.root.find(button).unwrap();
    let button = button.widget::<Button>().unwrap();
    let said = RefCell::new("0".to_owned());
    button.on_click(move |_| {
        let next = say(&said.borrow());
        label
            .widget::<TextElement>()
            .unwrap()
            .set_text(Text::literal(next.clone()));
        said.replace(next);
    });
}

/// `GLFW_KEY_A`.
const KEY_A: i32 = 65;
const PADDING: f32 = 12.0;

/// `RecorderOutputsRecording`.
#[test]
fn a_take_is_as_it_was_asked_for() {
    let panel_width = Rc::new(Cell::new(0.0));
    let seen = Rc::clone(&panel_width);
    let report = record("recorder_outputs", move |t| {
        let ui = t.stage.load(
            r#"<ui><root style="width: 100%; height: 100%; align-items: center; justify-content: center">
                <element id="panel" style="width: 180; padding-all: 10; gap-all: 8">
                    <button id="press" text="Press" style="height: 14"/>
                    <text id="count" style="height: 10"/>
                </element>
            </root></ui>"#,
        )?;
        on_press(&ui, "press", "count", |n| {
            (n.parse::<i32>().unwrap() + 1).to_string()
        });
        t.open("a panel", ui)?;
        seen.set(bounds_of(&t.el("#panel")?).size().x);
        let framed = TakeOptions {
            region: Some(Region::Element("#panel".into())),
            padding: PADDING,
            scale: 0.5,
            fps: NonZeroU32::new(30),
            poster_ms: Some(500),
            burn_captions: Some("en".into()),
            ..TakeOptions::default()
        };
        t.take("framed", framed, |t| {
            let press = t.el("#press")?;
            t.caption("en", "Hello");
            t.caption("zh", "你好");
            t.spotlight(Some(&press));
            t.click("#press")?;
            t.spotlight(None);
            t.caption("en", "");
            t.zoom(bounds_of(&press), 300)?;
            t.zoom_out(300)?;
            t.hold(300)
        })?;
        let second = TakeOptions {
            poster_ms: None,
            ..TakeOptions::default()
        };
        t.take("second", second, |t| {
            t.click("#press")?;
            t.hold(200)
        })?;
        t.check_text("#count", "2");
        Ok(())
    });

    let [framed, second] = &report.scenario("recorder_outputs").unwrap().takes[..] else {
        panic!("there are two");
    };
    let scale = RunConfig::default().gui_scale as f32;
    let expected = ((panel_width.get() + PADDING * 2.0) * scale * 0.5) as u32 & !1;
    assert_eq!(framed.size.0, expected, "the padded panel at half scale");
    assert_eq!((framed.size.0 % 2, framed.size.1 % 2), (0, 0));
    assert!(framed.poster.is_some() && second.poster.is_none());
    assert_eq!(framed.fps, 30);
    assert!(framed.seconds() > 0.9, "{}", framed.seconds());
    assert!(second.frames > 0 && second.captions.is_empty());

    let english = &framed.captions["en"];
    assert!(english.starts_with("WEBVTT") && english.contains("\nHello\n"));
    assert!(framed.captions["zh"].contains("\n你好\n"));
    assert!(framed.events.is_sorted_by_key(|event| event.frame));
    let kinds: BTreeSet<_> = framed
        .events
        .iter()
        .map(|event| kind(&event.what))
        .collect();
    for wanted in ["step", "caption", "spotlight", "press", "release", "zoom"] {
        assert!(kinds.contains(wanted), "{wanted} is not among {kinds:?}");
    }
    in_files(&report, framed);
}

/// The `type` of an event in Java's timeline.
fn kind(what: &Happening) -> &'static str {
    match what {
        Happening::Step(_) => "step",
        Happening::Caption { .. } => "caption",
        Happening::Zoom(_) => "zoom",
        Happening::Spotlight(_) => "spotlight",
        Happening::Input(InputEvent::Press(_)) => "press",
        Happening::Input(InputEvent::Release(_)) => "release",
        Happening::Input(_) => "input",
    }
}

/// What Java checks is on disk is there.
fn in_files(report: &RunReport, framed: &Recording) {
    let folder = std::env::temp_dir().join(format!("ldlib2-recorder-{}", Uuid::new_v4()));
    report.write(&folder).unwrap();
    let takes = folder.join("takes").join("recorder_outputs");
    let read = |name: &str| fs::read_to_string(takes.join(name));
    let (english, second) = (read("framed.en.vtt"), read("second.en.vtt"));
    fs::remove_dir_all(&folder).unwrap();
    assert_eq!(english.unwrap(), framed.captions["en"]);
    assert!(second.is_err(), "it has none");
}

/// `VideoClockRecording`, with ticks of the UI for those of the client.
#[test]
fn a_second_of_video_is_a_second_of_the_game() {
    const CLIP_MS: u64 = 3000;
    let report = record("video_clock", |t| {
        let ui = t.stage.load("<ui><root/></ui>")?;
        let ticks = Rc::new(Cell::new(0_u32));
        let counted = Rc::clone(&ticks);
        ui.root
            .on(EventKind::Tick, move |_| counted.set(counted.get() + 1));
        t.open("animated ui", ui)?;
        let (seconds, before) = (t.elapsed(), ticks.get());
        t.take("clock", TakeOptions::default(), |t| t.wait_ms(CLIP_MS))?;
        let seconds = (t.elapsed() - seconds).as_secs_f64();
        t.check("as long as it was to be", (seconds - 3.0).abs() < 0.1);
        let expected = seconds * 20.0;
        let ticked = f64::from(ticks.get() - before);
        t.check("20 ticks a second", (ticked - expected).abs() <= 2.0);
        Ok(())
    });
    let take = &report.scenarios[0].takes[0];
    let seconds = take.frames as f64 / 60.0;
    assert!((take.seconds() - seconds).abs() < 1e-6);
    assert!((seconds - 3.0).abs() < 0.1, "{seconds}");
}

/// `VideoDemoFormRecording`: a form that is filled in, at the pace of a person.
#[test]
fn a_form_is_filled_in_while_it_is_recorded() {
    record("video_demo_form", |t| {
        let ui = t.stage.load(
            r#"<ui><root style="width: 100%; height: 100%; align-items: center; justify-content: center">
                <element id="profile" style="width: 220; padding-all: 12; gap-all: 8">
                    <text-field id="name" style="width: 170"/>
                    <selector id="mode" style="width: 170"/>
                    <switch id="notify"/>
                    <slider-horizontal id="volume" min-value="0" max-value="100" value="30" style="width: 170"/>
                    <button id="save" text="Save" style="width: 60"/>
                    <text id="status" style="width: 100; height: 10"/>
                </element>
            </root></ui>"#,
        )?;
        on_press(&ui, "save", "status", |_| "Saved!".into());
        let mode = ui.root.find("mode").unwrap();
        let modes = ["Survival", "Creative", "Adventure", "Spectator"];
        let mode = mode.widget::<Selector>().unwrap();
        mode.set_candidates(modes.map(|mode| json!(mode)).to_vec());
        mode.set_value(json!("Survival"), false);
        t.open("profile form", ui)?;

        let options = TakeOptions {
            region: Some(Region::Element("#profile".into())),
            scale: 0.5,
            burn_captions: Some("zh".into()),
            ..TakeOptions::default()
        };
        t.take("form", options, |t| {
            t.caption("en", "Type a name");
            t.caption("zh", "输入名字");
            t.click("#name")?;
            t.type_text("Steve")?;
            let ctrl = Modifiers {
                ctrl: true,
                ..Modifiers::default()
            };
            t.key(KEY_A, ctrl)?;
            t.type_text("Alex the Builder")?;
            let mode = t.el("#mode")?;
            t.spotlight(Some(&mode));
            t.hold(700)?;
            t.spotlight(None);
            t.click("#mode")?;
            t.wait_for(".__selector_dialog__")?;
            let dialog = mode.widget::<Selector>().unwrap().dialog.clone();
            let is_it = |row: &UIElement| t.stage.text(row) == "Creative";
            let creative = dialog.flatten().into_iter().rfind(is_it);
            let creative = creative.ok_or_else(|| Failure::new("There is no Creative"))?;
            t.click(&creative)?;
            t.click("#notify")?;
            let track = bounds_of(&t.el("#volume .__slider_track__")?);
            let handle = t.el("#volume .__slider_handle__")?;
            let to = Vec2::new(
                track.min.x + track.size().x * 0.8,
                bounds_of(&handle).center().y,
            );
            t.drag(&handle, to)?;
            t.click("#save")?;
            t.hold(1200)
        })?;
        t.check_value("#name", "Alex the Builder");
        t.check_value("#mode", "Creative");
        t.check_value("#notify", true);
        let volume = t.stage.value(&t.el("#volume")?);
        let volume = volume.as_ref().and_then(Value::as_f64).unwrap_or_default();
        t.check(
            &format!("about 80, and it is {volume}"),
            70.0 < volume && volume < 90.0,
        );
        t.check_text("#status", "Saved!");
        Ok(())
    });
}
