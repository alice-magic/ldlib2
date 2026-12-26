//! `key.keyboard.e` → GLFW's number, which is what the library takes.
//!
//! Horizon names a key the way vanilla does. [`ScreenEvent.KeyPressed.Pre`] hands over that name and
//! nothing else; [`ModularUI::key_pressed`](ldlib2::gui::ui::widget::ModularUI::key_pressed) wants GLFW's
//! number, because Java's LDLib2 reads keys off GLFW and every keymap it saves holds those numbers —
//! `editor/keymap/KeyNames.java` stores a chord as an `int` and only turns it into a name to show one.
//! So the conversion has to happen here, once, at the seam.
//!
//! Letters and digits are derived rather than listed: `key.keyboard.a` is `GLFW_KEY_A`, which ASCII
//! already numbers, and listing twenty-six names to say so would be noise. Everything else is a table,
//! because GLFW's numbering has no rule to follow — F1 is 290, the number pad starts at 320, and there
//! is a gap of five between them.
//!
//! The names are Minecraft 26.3's own, read off `assets/minecraft/lang/en_us.json` in its jar: 222 of
//! them, of which the ones below are the ones GLFW numbers.
//!
//! # What is not here
//!
//! - **A scan code.** [`ModularUI::key_pressed`] takes one, and the screen hooks do not carry it — only
//!   the window-wide `InputEvent.Key` does, and that fires after the screen's, so the first press of a
//!   key would arrive without one. It is passed as [`UNKNOWN`] and nothing in the library reads it: the
//!   keymap matches on the code, as Java's does.
//! - **The names GLFW does not number.** Vanilla has 222 and GLFW numbers about ninety of them; the
//!   media keys, `key.keyboard.ac.home`, the international keys and the rest come back as [`UNKNOWN`],
//!   and a screen ignores a key it cannot name.

/// `GLFW_KEY_UNKNOWN` — a name this table does not have.
pub const UNKNOWN: i32 = -1;

/// `GLFW_KEY_F1`, and there is no F26 after it.
const FIRST_FUNCTION_KEY: i32 = 290;
/// `GLFW_KEY_KP_0`. The number pad starts here, twenty-five past the last function key.
const FIRST_KEYPAD_KEY: i32 = 320;

/// The GLFW number of a key vanilla named, or [`UNKNOWN`].
pub fn code_of(name: &str) -> i32 {
    let Some(key) = name.strip_prefix("key.keyboard.") else {
        return UNKNOWN;
    };

    // A letter or a digit is named after itself, and ASCII already numbers both. This is the one part
    // of the table with a rule, which is why it is a rule and not twenty-six rows.
    if key.len() == 1 {
        let only = key.as_bytes()[0];
        return match only {
            b'a'..=b'z' => only.to_ascii_uppercase() as i32,
            b'0'..=b'9' => only as i32,
            _ => UNKNOWN,
        };
    }

    if let Some(number) = key.strip_prefix('f').and_then(|rest| rest.parse::<u8>().ok()) {
        return if (1..=25).contains(&number) {
            FIRST_FUNCTION_KEY + number as i32 - 1
        } else {
            UNKNOWN
        };
    }

    match key {
        "space" => 32,
        "apostrophe" => 39,
        "comma" => 44,
        "minus" => 45,
        "period" => 46,
        "slash" => 47,
        "semicolon" => 59,
        "equal" => 61,
        "left.bracket" => 91,
        "backslash" => 92,
        "right.bracket" => 93,
        "grave.accent" => 96,
        "world.1" => 161,
        "world.2" => 162,

        "escape" => 256,
        "enter" => 257,
        "tab" => 258,
        "backspace" => 259,
        "insert" => 260,
        "delete" => 261,
        "right" => 262,
        "left" => 263,
        "down" => 264,
        "up" => 265,
        "page.up" => 266,
        "page.down" => 267,
        "home" => 268,
        "end" => 269,
        "caps.lock" => 280,
        "scroll.lock" => 281,
        "num.lock" => 282,
        "print.screen" => 283,
        "pause" => 284,

        "keypad.0" => FIRST_KEYPAD_KEY,
        "keypad.1" => FIRST_KEYPAD_KEY + 1,
        "keypad.2" => FIRST_KEYPAD_KEY + 2,
        "keypad.3" => FIRST_KEYPAD_KEY + 3,
        "keypad.4" => FIRST_KEYPAD_KEY + 4,
        "keypad.5" => FIRST_KEYPAD_KEY + 5,
        "keypad.6" => FIRST_KEYPAD_KEY + 6,
        "keypad.7" => FIRST_KEYPAD_KEY + 7,
        "keypad.8" => FIRST_KEYPAD_KEY + 8,
        "keypad.9" => FIRST_KEYPAD_KEY + 9,
        "keypad.decimal" => FIRST_KEYPAD_KEY + 10,
        "keypad.divide" => FIRST_KEYPAD_KEY + 11,
        "keypad.multiply" => FIRST_KEYPAD_KEY + 12,
        "keypad.subtract" => FIRST_KEYPAD_KEY + 13,
        "keypad.add" => FIRST_KEYPAD_KEY + 14,
        "keypad.enter" => FIRST_KEYPAD_KEY + 15,
        "keypad.equal" => FIRST_KEYPAD_KEY + 16,

        "left.shift" => 340,
        "left.control" => 341,
        "left.alt" => 342,
        // Five names for one key: Command, Meta, Option, Win and Windows are all GLFW_KEY_LEFT_SUPER,
        // and which one vanilla sends depends on the keyboard it was read from.
        "left.command" | "left.meta" | "left.option" | "left.win" | "left.windows" => 343,
        "right.shift" => 344,
        "right.control" => 345,
        "right.alt" => 346,
        "right.command" | "right.meta" | "right.option" | "right.win" | "right.windows" => 347,
        "menu" => 348,

        _ => UNKNOWN,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The keys a text field or a keymap actually reacts to, each with the number Java's would give.
    #[test]
    fn the_keys_a_screen_cares_about_are_numbered() {
        for (name, code) in [
            ("key.keyboard.a", 65),
            ("key.keyboard.z", 90),
            ("key.keyboard.0", 48),
            ("key.keyboard.9", 57),
            ("key.keyboard.space", 32),
            ("key.keyboard.escape", 256),
            ("key.keyboard.enter", 257),
            ("key.keyboard.tab", 258),
            ("key.keyboard.backspace", 259),
            ("key.keyboard.delete", 261),
            ("key.keyboard.left", 263),
            ("key.keyboard.right", 262),
            ("key.keyboard.up", 265),
            ("key.keyboard.down", 264),
            ("key.keyboard.home", 268),
            ("key.keyboard.end", 269),
            ("key.keyboard.page.up", 266),
            ("key.keyboard.page.down", 267),
            ("key.keyboard.keypad.enter", 335),
        ] {
            assert_eq!(code_of(name), code, "{name}");
        }
    }

    /// The punctuation, which is where a guess would go wrong: `[` is 91 and `` ` `` is 96, and neither
    /// follows from the name.
    #[test]
    fn punctuation_is_numbered_as_glfw_numbers_it() {
        for (name, code) in [
            ("key.keyboard.apostrophe", 39),
            ("key.keyboard.comma", 44),
            ("key.keyboard.minus", 45),
            ("key.keyboard.period", 46),
            ("key.keyboard.slash", 47),
            ("key.keyboard.semicolon", 59),
            ("key.keyboard.equal", 61),
            ("key.keyboard.left.bracket", 91),
            ("key.keyboard.backslash", 92),
            ("key.keyboard.right.bracket", 93),
            ("key.keyboard.grave.accent", 96),
        ] {
            assert_eq!(code_of(name), code, "{name}");
        }
    }

    /// F1 is 290 and F25 is 314. Vanilla names keys past F25 that GLFW does not number.
    #[test]
    fn function_keys_stop_where_glfw_stops() {
        assert_eq!(code_of("key.keyboard.f1"), 290);
        assert_eq!(code_of("key.keyboard.f12"), 301);
        assert_eq!(code_of("key.keyboard.f25"), 314);
        assert_eq!(code_of("key.keyboard.f26"), UNKNOWN);
        // `find` starts with an f and is not a function key.
        assert_eq!(code_of("key.keyboard.find"), UNKNOWN);
    }

    /// The number pad, whose digits are named `keypad.0` and not `keypad.zero`.
    #[test]
    fn the_number_pad_is_numbered_from_320() {
        assert_eq!(code_of("key.keyboard.keypad.0"), 320);
        assert_eq!(code_of("key.keyboard.keypad.9"), 329);
        assert_eq!(code_of("key.keyboard.keypad.add"), 334);
        assert_eq!(code_of("key.keyboard.keypad.divide"), 331);
    }

    /// Five names for one key, because vanilla took the name from whichever keyboard it was written on.
    #[test]
    fn the_super_key_has_five_names_and_one_number() {
        for name in [
            "key.keyboard.left.command",
            "key.keyboard.left.meta",
            "key.keyboard.left.option",
            "key.keyboard.left.win",
            "key.keyboard.left.windows",
        ] {
            assert_eq!(code_of(name), 343, "{name}");
        }
        assert_eq!(code_of("key.keyboard.left.shift"), 340);
        assert_eq!(code_of("key.keyboard.right.control"), 345);
    }

    /// A name that is not a key, or one GLFW does not number, is unknown rather than a panic or a zero —
    /// and zero is `GLFW_KEY_SPACE`, so a wrong answer here would type a space.
    #[test]
    fn what_is_not_a_key_is_unknown() {
        assert_eq!(code_of("key.keyboard.unknown"), UNKNOWN);
        assert_eq!(code_of("key.keyboard.ac.home"), UNKNOWN);
        assert_eq!(code_of("key.keyboard.media.play"), UNKNOWN);
        assert_eq!(code_of("mouse.button.left"), UNKNOWN);
        assert_eq!(code_of(""), UNKNOWN);
        // A two-letter name is not a digit, and `ab` is not a key.
        assert_eq!(code_of("key.keyboard.ab"), UNKNOWN);
    }

    /// No two names share a number, or a keymap could not tell two chords apart.
    #[test]
    fn no_two_names_share_a_number() {
        let mut seen: Vec<(i32, String)> = Vec::new();
        let mut add = |names: Vec<String>| {
            for name in names {
                seen.push((code_of(&name), name));
            }
        };
        add((b'a'..=b'z').map(|letter| format!("key.keyboard.{}", letter as char)).collect());
        add((b'0'..=b'9').map(|digit| format!("key.keyboard.{}", digit as char)).collect());
        add((1..=25u8).map(|n| format!("key.keyboard.f{n}")).collect());
        add((0..=9u8).map(|d| format!("key.keyboard.keypad.{d}")).collect());
        add(
            [
                "key.keyboard.space",
                "key.keyboard.apostrophe",
                "key.keyboard.comma",
                "key.keyboard.minus",
                "key.keyboard.period",
                "key.keyboard.slash",
                "key.keyboard.semicolon",
                "key.keyboard.equal",
                "key.keyboard.left.bracket",
                "key.keyboard.backslash",
                "key.keyboard.right.bracket",
                "key.keyboard.grave.accent",
                "key.keyboard.world.1",
                "key.keyboard.world.2",
                "key.keyboard.escape",
                "key.keyboard.enter",
                "key.keyboard.tab",
                "key.keyboard.backspace",
                "key.keyboard.insert",
                "key.keyboard.delete",
                "key.keyboard.right",
                "key.keyboard.left",
                "key.keyboard.down",
                "key.keyboard.up",
                "key.keyboard.page.up",
                "key.keyboard.page.down",
                "key.keyboard.home",
                "key.keyboard.end",
                "key.keyboard.caps.lock",
                "key.keyboard.scroll.lock",
                "key.keyboard.num.lock",
                "key.keyboard.print.screen",
                "key.keyboard.pause",
                "key.keyboard.menu",
                "key.keyboard.left.shift",
                "key.keyboard.left.control",
                "key.keyboard.left.alt",
                "key.keyboard.left.command",
                "key.keyboard.right.shift",
                "key.keyboard.right.control",
                "key.keyboard.right.alt",
                "key.keyboard.right.command",
                "key.keyboard.keypad.decimal",
                "key.keyboard.keypad.divide",
                "key.keyboard.keypad.multiply",
                "key.keyboard.keypad.subtract",
                "key.keyboard.keypad.add",
                "key.keyboard.keypad.enter",
                "key.keyboard.keypad.equal",
            ]
            .map(str::to_owned)
            .to_vec(),
        );

        seen.sort_unstable();
        let mut clashes = Vec::new();
        for pair in seen.windows(2) {
            if pair[0].0 == pair[1].0 {
                clashes.push(format!("{} and {}", pair[0].1, pair[1].1));
            }
        }
        assert!(clashes.is_empty(), "two names share a number: {clashes:?}");
    }
}