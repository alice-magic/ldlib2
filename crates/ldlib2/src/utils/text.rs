//! `utils.TextUtilities` and `utils.LocalizationUtils` — measuring styled text, and translating it.
//!
//! The Java works on Minecraft's `Font` and `Component`. Neither is here, so the caller brings both:
//! a font is the two functions these helpers call on it, and a styled text is a list of runs, each a
//! string with a style of whatever type the caller uses.
//!
//! # What was dropped
//!
//! `withFont`, both overloads. It sets one field of a `Style`, and the style is the caller's type
//! here, so the caller sets the field. Its check for the default font only spares a `Component` copy.
//!
//! # `LocalizationUtils`
//!
//! The Java keeps a static `DYNAMIC_LANG` map, and asks `I18n` for everything else. [`Localization`]
//! is that map as a value, for the reason `LDLib2.RANDOM` became an argument.
//!
//! **Deviation.** There is no `I18n` behind it, so the one table serves both. In the Java nothing
//! reads the dynamic map back: a key appended there is still unknown to `format` and `exist`. Here
//! [`Localization::append`] is how the game's own language gets in as well, and it does take effect.
//!
//! The Java also branches on client or server. A server has no translations, so it formats the key
//! itself and `exist` is false. An empty [`Localization`] does exactly that, and the branch is gone.

use std::collections::HashMap;
use std::fmt::{Display, Write};

/// `TextUtilities`.
pub struct TextUtilities;

impl TextUtilities {
    /// `computeFormattedLines` — wrap text drawn at `line_height` into `max_width`, and give each
    /// line its width as drawn.
    ///
    /// The font measures at its own size, `font_line_height`, so the limit is scaled down on the way
    /// in and the widths scaled up on the way out. `split` is `font.split(text, width)` and
    /// `string_width` is `font.getSplitter().stringWidth(line)`. The scaled limit is truncated to a
    /// whole pixel, as in Java.
    pub fn compute_formatted_lines<L>(
        font_line_height: f32,
        line_height: f32,
        max_width: f32,
        split: impl FnOnce(i32) -> Vec<L>,
        string_width: impl Fn(&L) -> f32,
    ) -> Vec<(L, f32)> {
        let scale = line_height / font_line_height;
        split((max_width / scale) as i32)
            .into_iter()
            .map(|line| {
                let width = string_width(&line) * scale;
                (line, width)
            })
            .collect()
    }

    /// `truncateStyled` — the first `char_count` characters, each run keeping its own style, so that
    /// measuring the result accounts for bold and the like.
    ///
    /// **Deviation.** A character is a `char`. Java counts UTF-16 units, where an emoji is two and a
    /// cut can fall in the middle of it.
    pub fn truncate_styled<S>(styled: &[(String, S)], char_count: usize) -> Vec<(&str, &S)> {
        let mut remaining = char_count;
        let mut result = Vec::new();
        for (content, style) in styled {
            if remaining == 0 {
                break;
            }
            let end = content
                .char_indices()
                .nth(remaining)
                .map_or(content.len(), |(index, _)| index);
            let taken = &content[..end];
            remaining -= taken.chars().count();
            result.push((taken, style));
        }
        result
    }
}

/// `LocalizationUtils` — translations by key.
#[derive(Clone, Debug, Default)]
pub struct Localization {
    entries: HashMap<String, String>,
}

impl Localization {
    /// `appendDynamicLang` — add translations. A key that is already there is replaced.
    pub fn append(&mut self, entries: impl IntoIterator<Item = (String, String)>) {
        self.entries.extend(entries);
    }

    /// `getDynamicLang` — the translation as written, with its placeholders still in it.
    pub fn get(&self, key: &str) -> Option<&str> {
        self.entries.get(key).map(String::as_str)
    }

    /// `exist` and `hasDynamicLang`.
    pub fn exists(&self, key: &str) -> bool {
        self.entries.contains_key(key)
    }

    /// `format` — the translation with its placeholders filled in. A key without one is its own
    /// translation.
    ///
    /// Knows `%s`, `%d`, the numbered `%1$s` and `%1$d`, and `%%`. Anything else, or a placeholder
    /// with no substitution to go in it, gives `"Format error: "` and the translation, as `I18n.get`
    /// does. That includes widths and precisions such as `%.2f`, which Java's `String.format` would
    /// take: format the number before passing it.
    pub fn format(&self, key: &str, substitutions: &[&dyn Display]) -> String {
        let template = self.get(key).unwrap_or(key);
        substitute(template, substitutions).unwrap_or_else(|| format!("Format error: {template}"))
    }
}

/// `String.format`, for the placeholders translations use.
fn substitute(template: &str, substitutions: &[&dyn Display]) -> Option<String> {
    let mut out = String::with_capacity(template.len());
    let mut rest = template;
    // Only a plain `%s` moves this on. A numbered one leaves it alone, as in Java.
    let mut next = 0;
    while let Some((literal, after)) = rest.split_once('%') {
        out.push_str(literal);
        let (explicit, after) = match after.split_once('$') {
            Some((digits, after))
                if !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()) =>
            {
                // Numbered from one, so `%0$s` is an error.
                (Some(digits.parse::<usize>().ok()?.checked_sub(1)?), after)
            }
            _ => (None, after),
        };
        let conversion = after.chars().next()?;
        rest = &after[conversion.len_utf8()..];
        match conversion {
            '%' => out.push('%'),
            's' | 'd' => {
                let index = explicit.unwrap_or_else(|| {
                    next += 1;
                    next - 1
                });
                write!(out, "{}", substitutions.get(index)?).ok()?;
            }
            _ => return None,
        }
    }
    out.push_str(rest);
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A font whose every character is six wide, wrapped by character count.
    fn split(text: &str, width: i32) -> Vec<String> {
        let per_line = (width / 6).max(1) as usize;
        let chars: Vec<char> = text.chars().collect();
        chars
            .chunks(per_line)
            .map(|line| line.iter().collect())
            .collect()
    }

    fn width(line: &str) -> f32 {
        line.chars().count() as f32 * 6.0
    }

    #[test]
    fn lines_wrap_at_the_fonts_size_and_measure_at_the_drawn_size() {
        // Drawn at twice the font's size, 48 pixels hold 24 of the font's own: four characters.
        let lines = TextUtilities::compute_formatted_lines(
            9.0,
            18.0,
            48.0,
            |limit| {
                assert_eq!(limit, 24);
                split("abcdef", limit)
            },
            |line| width(line),
        );
        assert_eq!(lines, [("abcd".to_owned(), 48.0), ("ef".to_owned(), 24.0)]);
    }

    #[test]
    fn the_scaled_limit_is_truncated_and_a_zero_size_does_not_panic() {
        let limit_for = |line_height, max_width| {
            let mut seen = 0;
            let lines = TextUtilities::compute_formatted_lines(
                9.0,
                line_height,
                max_width,
                |limit| {
                    seen = limit;
                    Vec::<String>::new()
                },
                |line| width(line),
            );
            assert!(lines.is_empty());
            seen
        };
        assert_eq!(limit_for(9.0, 23.9), 23);
        assert_eq!(limit_for(0.0, 10.0), i32::MAX);
        assert_eq!(limit_for(0.0, 0.0), 0);
    }

    #[test]
    fn truncating_keeps_each_runs_style() {
        let styled = [("ab".to_owned(), 'B'), ("cd".to_owned(), 'i')];
        let truncate = |count| TextUtilities::truncate_styled(&styled, count);
        assert_eq!(truncate(0), []);
        assert_eq!(truncate(1), [("a", &'B')]);
        // Exactly the first run: the second must not appear as an empty one.
        assert_eq!(truncate(2), [("ab", &'B')]);
        assert_eq!(truncate(3), [("ab", &'B'), ("c", &'i')]);
        assert_eq!(truncate(99), [("ab", &'B'), ("cd", &'i')]);
        assert_eq!(TextUtilities::truncate_styled::<char>(&[], 5), []);
    }

    #[test]
    fn truncating_counts_characters_not_bytes() {
        let styled = [("สวัสดี".to_owned(), ()), ("🦀x".to_owned(), ())];
        assert_eq!(TextUtilities::truncate_styled(&styled, 2), [("สว", &())]);
        assert_eq!(
            TextUtilities::truncate_styled(&styled, 7),
            [("สวัสดี", &()), ("🦀", &())]
        );
    }

    fn english() -> Localization {
        let mut lang = Localization::default();
        lang.append([
            ("greet".to_owned(), "Hello %s, you have %d%%".to_owned()),
            ("swap".to_owned(), "%2$s %s %1$s %s".to_owned()),
        ]);
        lang
    }

    #[test]
    fn translations_are_found_replaced_and_missed() {
        let mut lang = english();
        assert!(lang.exists("greet"));
        assert_eq!(lang.get("greet"), Some("Hello %s, you have %d%%"));
        assert!(!lang.exists("nope"));
        assert_eq!(lang.get("nope"), None);

        lang.append([("greet".to_owned(), "Hi".to_owned())]);
        assert_eq!(lang.format("greet", &[]), "Hi");
        assert!(lang.exists("swap"), "appending keeps what was there");
    }

    #[test]
    fn placeholders_are_filled_in_order_or_by_number() {
        let lang = english();
        assert_eq!(
            lang.format("greet", &[&"Rina", &50]),
            "Hello Rina, you have 50%"
        );
        // A numbered placeholder does not use up a plain one's turn.
        assert_eq!(lang.format("swap", &[&"a", &"b"]), "b a a b");
        // A spare substitution is ignored.
        assert_eq!(lang.format("greet", &[&1, &2, &3]), "Hello 1, you have 2%");
    }

    /// The server's half of the Java branch.
    #[test]
    fn a_key_without_a_translation_is_formatted_itself() {
        let lang = Localization::default();
        assert_eq!(
            lang.format("block.minecraft.stone", &[]),
            "block.minecraft.stone"
        );
        assert_eq!(lang.format("%s blocks", &[&3]), "3 blocks");
        assert_eq!(lang.format("", &[]), "");
        assert_eq!(lang.format("costs $5", &[]), "costs $5");
    }

    #[test]
    fn a_bad_template_says_so_instead_of_panicking() {
        let lang = Localization::default();
        for bad in [
            "%s",
            "%2$s",
            "%0$s",
            "100%",
            "%.2f",
            "%é",
            "%99999999999999999999$s",
        ] {
            let args: &[&dyn Display] = if bad == "%s" { &[] } else { &[&1] };
            assert_eq!(lang.format(bad, args), format!("Format error: {bad}"));
        }
    }
}
