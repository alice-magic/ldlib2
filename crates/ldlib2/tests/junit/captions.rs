//! `CaptionsTest` — what is said in a video, as the WebVTT that players read.
//!
//! `escape` and `timestamp` are private here, so they are read in a document.
//!
//! Not repeated from `uitest::record::captions`: a caption lasts until the next in its language, an empty one only
//! clears, a blank line does not end one early, and a language in which nothing was seen has no document.

use ldlib2::uitest::record::captions::Captions;

/// The lines of the only cue there is: when, and what.
#[track_caller]
fn cue(captions: &Captions, end: f64) -> (String, String) {
    let document = captions.to_vtt(end).remove("en").unwrap();
    let cue = document.strip_prefix("WEBVTT\n\n").unwrap();
    let (when, what) = cue.split_once('\n').unwrap();
    assert!(!what.contains("-->"), "{document}");
    (when.to_owned(), what.trim_end().to_owned())
}

/// `aCaptionReplacedInTheSameInstantIsDropped`.
#[test]
fn a_caption_replaced_at_once_was_never_there() {
    let mut captions = Captions::default();
    captions.caption("en", "Gone at once", 1.0);
    captions.caption("en", "Kept", 1.0);
    let expected = ("00:00:01.000 --> 00:00:02.000", "Kept");
    let (when, what) = cue(&captions, 2.0);
    assert_eq!((&*when, &*what), expected);
}

/// `markupAndArrowsAreEscaped`. An arrow in a text would be taken for the times of another cue.
#[test]
fn markup_and_arrows_are_only_text() {
    let mut captions = Captions::default();
    captions.caption("en", "a <b> & c --> d", 0.0);
    assert_eq!(cue(&captions, 1.0).1, "a &lt;b&gt; &amp; c --&gt; d");
}

/// `timestampsCarryHoursAndRoundToMilliseconds`.
#[test]
fn times_have_hours_and_are_rounded() {
    let when = |start, end| {
        let mut captions = Captions::default();
        captions.caption("en", "x", start);
        cue(&captions, end).0
    };
    assert_eq!(when(-0.4, 61.2346), "00:00:00.000 --> 00:01:01.235");
    assert_eq!(when(61.2346, 3600.0), "00:01:01.235 --> 01:00:00.000");
}
