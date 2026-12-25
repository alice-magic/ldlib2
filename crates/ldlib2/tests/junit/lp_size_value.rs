//! `LPSizeValueTest` — a size of two amounts, for the gap between children. No word is one.
//!
//! What is the same for [`dimension_size_value`](crate::dimension_size_value), the size that may be `auto`, is
//! asserted there for both.

use ldlib2::gui::ui::style::values::{Length, ValueKind};

use crate::dimension_size_value::size;
use crate::read;

const KIND: ValueKind = ValueKind::DefiniteSize;

/// `testParseEmpty`: nothing is no gap, where for a width it would be `auto`.
#[test]
fn nothing_is_zero() {
    assert_eq!(size(KIND, ""), [Length::ZERO; 2]);
    assert_eq!(size(KIND, "   "), [Length::ZERO; 2]);
}

/// `testParseInvalid`, with what this is stricter about than a width.
#[test]
fn no_word_is_an_amount() {
    for text in ["10px invalid", "auto", "auto 10px", "10px stretch"] {
        assert_eq!(read(KIND, text), None, "{text}");
    }
}
