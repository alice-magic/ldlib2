//! `LocalizedNumberTextTest` — a number as the user writes it, with a comma where that is the sign.
//!
//! The locale is an argument here, so none is set and put back.
//!
//! Not repeated: that `1,51` and `1.51` are read, that `1,2,3` is no number, and that a comma is none where the
//! sign is a point. `elements::text::numbers_are_read_with_a_point_or_the_users_own_sign` has them.

use ldlib2::gui::ui::elements::text::LocalizedNumberText;

/// `acceptsLocaleDecimalSeparatorAsFloatingPointCharacter`, for the point: whoever writes a comma may type one, too.
#[test]
fn a_point_can_be_typed_whatever_the_sign_is() {
    for sign in [',', '.', '٫'] {
        let numbers = LocalizedNumberText(sign);
        assert!(numbers.is_floating_point_character('.'), "{sign}");
        assert!(numbers.is_floating_point_character(sign));
        assert_eq!(numbers.parse("1.51"), Some(1.51), "{sign}");
        assert_eq!(numbers.parse(&format!("1{sign}51")), Some(1.51));
    }
}
