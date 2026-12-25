//! `SkylinePackerTest` — glyphs next to each other in one image.
//!
//! This is numbers, and takes neither a font nor a device.
//!
//! Not repeated: `placedRectanglesNeverOverlapOrLeaveThePage` and `rejectsRectanglesLargerThanThePage`, which
//! `client::font::atlas` has in `nothing_is_placed_on_something_else` and `what_does_not_fit_changes_nothing`.

use std::collections::BTreeSet;

use ldlib2::client::font::atlas::SkylinePacker;

/// `fillsAPageExactlyWithAUniformGrid`.
#[test]
fn squares_of_one_size_leave_no_room() {
    let mut packer = SkylinePacker::new(64, 64);
    let places: BTreeSet<_> = (0..64)
        .map(|_| packer.insert(8, 8).expect("there is room"))
        .collect();
    let grid = (0..64).map(|at| (at % 8 * 8, at / 8 * 8));
    assert_eq!(places, grid.collect());
    assert_eq!(packer.insert(8, 8), None);
}

/// `reportsFailureInsteadOfOverflowingWhenFull`.
#[test]
fn a_page_that_is_full_stays_full() {
    let mut packer = SkylinePacker::new(32, 32);
    let placed: Vec<_> = (0..200).filter_map(|_| packer.insert(7, 7)).collect();
    // Four by four, for a fifth would stick out.
    assert_eq!(placed.len(), 16);
    assert!(placed.iter().all(|(x, y)| x + 7 <= 32 && y + 7 <= 32));
    assert_eq!(packer.insert(7, 7), None);
    // What is left over is not lost.
    assert!(packer.insert(4, 32).is_some());
}
