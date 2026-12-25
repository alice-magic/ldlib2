//! `CursorPathTest` — how the pointer gets somewhere, for who watches.
//!
//! Not repeated from `uitest::record::pacing`: that a move starts where the pointer is and ends on its target, that
//! an elbow goes across and then along, and that something small takes longer.

use glam::Vec2;
use ldlib2::uitest::record::pacing::{CursorPath, Move};
use ldlib2::utils::Rng;

fn going(to: Vec2) -> Move {
    Move {
        from: Vec2::ZERO,
        to,
        target_size: 16.0,
        screen_height: 540.0,
        slowdown: 1.0,
    }
}

fn curve(going: &Move, seed: u64) -> CursorPath {
    CursorPath::curve(going, &mut Rng::from_seed(seed))
}

/// `curveNeverMovesAwayFromTheTarget`.
#[test]
fn a_move_never_goes_back() {
    let path = curve(&going(Vec2::new(500.0, 0.0)), 7);
    let mut last = f32::MAX;
    for step in 0..=120 {
        let left = 500.0 - path.at(path.seconds * step as f32 / 120.0).0.x;
        assert!(left <= last + 1e-3, "step {step}: {left} after {last}");
        last = left;
    }
}

/// `durationGrowsWithDistanceAndShrinksWithTargetSizeWithinBounds` and `slowdownScalesTheDuration`.
#[test]
fn a_longer_way_takes_longer_up_to_a_limit() {
    let far = going(Vec2::new(900.0, 0.0));
    let near = curve(&going(Vec2::new(20.0, 0.0)), 3).seconds;
    assert!(near < curve(&far, 3).seconds);
    for distance in [1.0, 50.0, 5000.0] {
        let tiny = Move {
            target_size: 4.0,
            ..going(Vec2::new(distance, 0.0))
        };
        // Between 0.18 and 0.9 seconds, give or take 8 in a hundred.
        let seconds = curve(&tiny, 5).seconds;
        let limits = 0.18 * 0.92 - 1e-4..=0.9 * 1.08 + 1e-4;
        assert!(limits.contains(&seconds), "{distance}: {seconds}");
    }
    let carried = Move {
        slowdown: 1.3,
        ..far
    };
    let (own, carried) = (curve(&far, 9).seconds, curve(&carried, 9).seconds);
    assert!((own * 1.3 - carried).abs() < 1e-4);
}

/// `aMoveOfNothingFinishesAtOnce`: of less than half a pixel, and it still arrives.
#[test]
fn next_to_nothing_takes_no_time() {
    let to = Vec2::new(0.2, 0.0);
    let path = curve(&going(to), 1);
    assert_eq!((path.seconds, path.at(0.0)), (0.0, (to, true)));
}

/// `theSameSeedPlansTheSamePath`.
#[test]
fn a_video_recorded_again_moves_the_same_way() {
    let to = going(Vec2::new(640.0, 360.0));
    let places = |seed| {
        let path = curve(&to, seed);
        [0.0, 0.1, 0.3, 0.5, 0.7, 0.9, 1.0].map(|part| path.at(path.seconds * part).0)
    };
    assert_eq!(places(42), places(42));
    assert_ne!(places(42), places(43));
}
