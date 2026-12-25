//! `VideoClockTest` — while a take is open, a frame is a frame of video, however long it took.
//!
//! There is no `VideoClock`. A scenario has one clock for all of it, which goes on a frame at a time whether there is
//! a take or not: [`TestContext::elapsed`](ldlib2::uitest::TestContext::elapsed). So most of what Java's test guards
//! cannot happen. Nothing is stopped and started, and time does not jump or go back between the two.
//!
//! `aTakeStepsExactlyOneFramePerAdvance` found that ours did not. It added up frames of 16 666 666 nanoseconds, so
//! that three of them were less than a tick of 50 ms, and a second of sixty frames had 19 ticks. Java multiplies and
//! then divides. It is fixed.
//!
//! `takesDoNotNest` is in `uitest`, in `a_take_in_a_take_leaves_the_first_alone`.

use std::cell::Cell;
use std::num::NonZeroU32;
use std::rc::Rc;
use std::thread::sleep;
use std::time::Duration;

use ldlib2::gui::ui::widget::EventKind;
use ldlib2::uitest::record::TakeOptions;
use ldlib2::uitest::{Failure, RunConfig, Scenario, TestContext, run};

#[track_caller]
fn record(fps: u32, body: impl Fn(&mut TestContext) -> Result<(), Failure> + 'static) {
    let config = RunConfig {
        record_fps: NonZeroU32::new(fps),
        ..RunConfig::default()
    };
    let report = run(&config, &[Scenario::new("clock", "record", body)]);
    assert!(report.is_pass(), "{}", report.summary());
}

/// How long so many frames are. The part of a nanosecond that is left over is dropped once, and not for each.
fn frames(count: u64, fps: u64) -> Duration {
    Duration::from_nanos(count * 1_000_000_000 / fps)
}

/// `aTakeStepsExactlyOneFramePerAdvance`, and what it is for: the ticks.
#[test]
fn ten_seconds_of_frames_are_ten_seconds() {
    record(60, |t| {
        let ui = t.stage.load("<ui><root/></ui>")?;
        let ticks = Rc::new(Cell::new(0));
        let counted = Rc::clone(&ticks);
        ui.root
            .on(EventKind::Tick, move |_| counted.set(counted.get() + 1));
        t.open("a screen", ui)?;
        t.take("ten seconds", TakeOptions::default(), |t| {
            // To the start of a frame that is a whole number of nanoseconds, and of a tick.
            while t.elapsed().as_nanos() % 50_000_000 != 0 {
                t.frame()?;
            }
            let (start, before) = (t.elapsed(), ticks.get());
            for count in 1..=600 {
                t.frame()?;
                t.require(
                    "no more and no less",
                    t.elapsed() - start == frames(count, 60),
                )?;
                if count % 60 == 0 {
                    let seconds = count as i32 / 60;
                    t.check_equals("ticks", seconds * 20, ticks.get() - before);
                }
            }
            Ok(())
        })
    });
}

/// `timeStandsStillBetweenFrames`, and `timeNeverJumpsWhenATakeOpensOrCloses`.
#[test]
fn time_goes_by_in_frames_only() {
    record(30, |t| {
        let ui = t.stage.load("<ui><root/></ui>")?;
        t.open("a screen", ui)?;
        let before = t.elapsed();
        t.take("still", TakeOptions::default(), |t| {
            t.check(
                "nothing at the start",
                t.elapsed() - before <= frames(1, 60),
            );
            let opened = t.elapsed();
            sleep(Duration::from_millis(20));
            t.check_equals("nor while the test takes its time", opened, t.elapsed());
            t.frame()?;
            t.check_equals("a frame of this take", frames(1, 30), t.elapsed() - opened);
            Ok(())
        })?;
        let closed = t.elapsed();
        t.frame()?;
        t.check_equals("and of none", frames(1, 60), t.elapsed() - closed);
        Ok(())
    });
}
