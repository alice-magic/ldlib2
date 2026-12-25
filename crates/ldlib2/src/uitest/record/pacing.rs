//! `Pacing` and `CursorPath` — how a person would do it, for somebody who watches.
//!
//! `Pacing` is a class with fifteen methods that each draw a number between two others. Here they are the
//! ranges, and [`draw`] draws. The generator is an argument, as everywhere in this crate, and a scenario
//! seeds it with its name: recorded again, it moves the same way.

use std::ops::Range;

use glam::Vec2;

use crate::utils::Rng;

/// Milliseconds of video.
pub type Pause = Range<u64>;

/// `beforePress`.
pub const BEFORE_PRESS: Pause = 90..150;
/// `pressHold`.
pub const PRESS_HOLD: Pause = 70..105;
/// `quickHold` — short enough for a second press to still make a double click.
pub const QUICK_HOLD: Pause = 55..75;
/// `doubleClickGap`.
pub const DOUBLE_CLICK_GAP: Pause = 60..85;
/// `afterRelease`.
pub const AFTER_RELEASE: Pause = 110..170;
/// `beforeKey`.
pub const BEFORE_KEY: Pause = 80..140;
/// `modifierLead` — between a modifier and the key it modifies.
pub const MODIFIER_LEAD: Pause = 50..90;
/// `keyHold`.
pub const KEY_HOLD: Pause = 60..95;
/// `afterKey`.
pub const AFTER_KEY: Pause = 100..160;
/// `afterTyping`.
pub const AFTER_TYPING: Pause = 160..260;
/// `scrollGap` — between two notches of the wheel.
pub const SCROLL_GAP: Pause = 80..120;
/// `beforeDrop`.
pub const BEFORE_DROP: Pause = 110..170;

/// `between` — how long it is this time.
pub fn draw(pause: &Pause, rng: &mut Rng) -> u64 {
    pause.start + rng.next_usize_below((pause.end - pause.start) as usize) as u64
}

/// `beforeChar` — before typing a character, given the one before. A new word takes longer, and a new
/// sentence longer still.
pub fn before_char(previous: Option<char>, rng: &mut Rng) -> u64 {
    let gap = draw(&(55..110), rng);
    match previous {
        Some(' ') => gap + draw(&(30..80), rng),
        Some('.' | ',' | ';' | ':' | '!' | '?') => gap + draw(&(90..160), rng),
        _ => gap,
    }
}

/// From 0 to 1 with the least jerk: off gently, and settled gently.
pub(super) fn minimum_jerk(t: f32) -> f32 {
    t * t * t * (10.0 - 15.0 * t + 6.0 * t * t)
}

/// The way a move takes.
#[derive(Clone, Copy, Debug)]
enum Way {
    /// `curve` — bowed a little to one side, as by a hand that turns at the wrist.
    Curve([Vec2; 4]),
    /// `elbow` — across and then along. A menu has to be walked like that, or the pointer crosses another
    /// entry on its way and the menu it was heading for closes.
    Elbow([Vec2; 3]),
}

/// Where a move goes.
#[derive(Clone, Copy, Debug)]
pub struct Move {
    /// Where the pointer is.
    pub from: Vec2,
    /// Where it should be.
    pub to: Vec2,
    /// `targetSize` — the shorter side of what is there. It takes longer to land on something small.
    pub target_size: f32,
    /// `screenHeight`, for a distance is judged by how much of the screen it is.
    pub screen_height: f32,
    /// How much longer it takes. More than one for a hand that carries something.
    pub slowdown: f32,
}

/// `CursorPath` — where the pointer is at each moment of one move. It takes as long as Fitts's law says.
#[derive(Clone, Copy, Debug)]
pub struct CursorPath {
    way: Way,
    /// `durationSeconds`.
    pub seconds: f32,
}

impl CursorPath {
    /// `CursorPath.curve`.
    pub fn curve(going: &Move, rng: &mut Rng) -> Self {
        let Move { from, to, .. } = *going;
        let along = to - from;
        let side = if rng.next_f32() < 0.7 { 1.0 } else { -1.0 };
        // Across the move, and longer for a longer one.
        let bow = along.perp() * side * (0.04 + rng.next_f32() * 0.06);
        let points = [
            from,
            from + along * 0.3 + bow,
            from + along * 0.72 + bow * 0.55,
            to,
        ];
        Self {
            way: Way::Curve(points),
            seconds: seconds(along.length(), going, rng) * going.slowdown,
        }
    }

    /// `CursorPath.elbow`.
    pub fn elbow(going: &Move, rng: &mut Rng) -> Self {
        let Move { from, to, .. } = *going;
        let distance = (to - from).abs().element_sum();
        Self {
            way: Way::Elbow([from, Vec2::new(to.x, from.y), to]),
            seconds: seconds(distance, going, rng) * going.slowdown,
        }
    }

    /// `at` — where the pointer is so many seconds into it, and whether that is the end.
    pub fn at(&self, seconds: f32) -> (Vec2, bool) {
        let t = if self.seconds > 0.0 {
            (seconds / self.seconds).clamp(0.0, 1.0)
        } else {
            1.0
        };
        // Fastest before the middle, as when reaching for something.
        let s = minimum_jerk(t.powf(0.92));
        let at = match self.way {
            Way::Curve([a, b, c, d]) => {
                let r = 1.0 - s;
                a * (r * r * r) + b * (3.0 * r * r * s) + c * (3.0 * r * s * s) + d * (s * s * s)
            }
            Way::Elbow([a, b, c]) => {
                let (across, down) = (a.distance(b), b.distance(c));
                let gone = s * (across + down);
                if gone <= across && across > 0.0 {
                    a.lerp(b, gone / across)
                } else if down > 0.0 {
                    b.lerp(c, (gone - across) / down)
                } else {
                    c
                }
            }
        };
        (at, t >= 1.0)
    }
}

/// `duration`.
fn seconds(distance: f32, going: &Move, rng: &mut Rng) -> f32 {
    /// Distances are as on a screen of so many lines, whatever the scale of the UI.
    const LINES: f32 = 1080.0;
    if distance < 0.5 {
        return 0.0;
    }
    let scale = LINES / going.screen_height.max(1.0);
    let width = (going.target_size * scale).max(12.0);
    let seconds = 0.2 + 0.1 * (distance * scale / width + 1.0).log2();
    seconds.clamp(0.18, 0.9) * (0.92 + rng.next_f32() * 0.16)
}

#[cfg(test)]
mod tests {
    use super::*;

    const FAR: Move = Move {
        from: Vec2::new(10.0, 20.0),
        to: Vec2::new(410.0, 220.0),
        target_size: 20.0,
        screen_height: 540.0,
        slowdown: 1.0,
    };

    #[test]
    fn a_move_starts_where_it_is_and_ends_where_it_should() {
        let mut rng = Rng::from_seed(1);
        for path in [
            CursorPath::curve(&FAR, &mut rng),
            CursorPath::elbow(&FAR, &mut rng),
        ] {
            assert!((0.15..1.1).contains(&path.seconds), "{path:?}");
            assert_eq!(path.at(0.0), (FAR.from, false));
            for after in [path.seconds, 99.0] {
                let (at, is_there) = path.at(after);
                assert!(is_there && at.distance(FAR.to) < 1e-2);
            }
            // Slow, fast and slow again.
            let step = |from: f32| {
                let at = |part: f32| path.at(path.seconds * part).0;
                at(from).distance(at(from + 0.1))
            };
            assert!(step(0.45) > step(0.0) * 3.0 && step(0.45) > step(0.9) * 3.0);
        }
    }

    #[test]
    fn an_elbow_goes_across_first() {
        let path = CursorPath::elbow(&FAR, &mut Rng::from_seed(1));
        for step in 0..=20 {
            let (at, _) = path.at(path.seconds * step as f32 / 20.0);
            assert!(at.y == FAR.from.y || (at.x - FAR.to.x).abs() < 1e-3, "{at}");
        }
        let down = Move {
            to: Vec2::new(10.0, 90.0),
            ..FAR
        };
        let path = CursorPath::elbow(&down, &mut Rng::from_seed(1));
        assert_eq!(path.at(0.0).0, FAR.from);
    }

    #[test]
    fn a_small_target_takes_longer_and_none_at_all_no_time() {
        let time = |going: &Move| CursorPath::curve(going, &mut Rng::from_seed(3)).seconds;
        let small = Move {
            target_size: 6.0,
            ..FAR
        };
        let large = Move {
            target_size: 200.0,
            ..FAR
        };
        assert!(time(&small) > time(&large));
        let carried = Move {
            slowdown: 1.3,
            ..FAR
        };
        assert!(time(&carried) > time(&FAR));
        let nowhere = Move {
            to: FAR.from,
            ..FAR
        };
        let path = CursorPath::curve(&nowhere, &mut Rng::from_seed(3));
        assert_eq!(path.at(0.0), (FAR.from, true));
    }

    #[test]
    fn the_same_seed_has_the_same_rhythm() {
        let pauses = |seed| {
            let mut rng = Rng::from_seed(seed);
            let mut pauses: Vec<_> = (0..20).map(|_| draw(&BEFORE_PRESS, &mut rng)).collect();
            pauses.push(before_char(Some('.'), &mut rng));
            pauses
        };
        assert_eq!(pauses(5), pauses(5));
        assert_ne!(pauses(5), pauses(6));
        assert!(pauses(5)[..20].iter().all(|ms| BEFORE_PRESS.contains(ms)));
        assert!((145..270).contains(&pauses(5)[20]));
    }
}
