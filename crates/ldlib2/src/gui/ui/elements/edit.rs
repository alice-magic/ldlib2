//! What `TextField` and `TextArea` each do to their text — the caret, the selection, typing, and undo.
//!
//! Java has this twice, once over a string and once over a list of them. Over lines, a field is an area
//! that never gets a second one. Nothing here is drawn or measured, so that all of it holds without a
//! font. What needs one is which column the pointer is at, and how far to scroll.
//!
//! There is no input method in the Java, and none here: what is composed arrives as characters, by
//! [`ModularUI::char_typed`](super::super::widget::ModularUI::char_typed). Nor does `TextArea` wrap its
//! lines. It scrolls sideways.
//!
//! # Deviations
//!
//! - Columns count characters and not UTF-16 units, so that no caret is inside of an emoji.
//! - The caret is always at an end of the selection. In Java a double click selects a word and leaves
//!   the caret where the click was.
//! - Going a word on from the end of a line goes to the next line. Java stays where it is.
//! - Ctrl and backspace deletes a word in both. In a `TextArea`, Java deletes a character.
//! - Undo puts the caret back in both. In a `TextField`, Java puts it at the end.
//! - Copying nothing leaves the clipboard as it is.
//! - A line break that gets into a field becomes a space.

use super::super::widget::Modifiers;
use super::Game;
use crate::utils::history::HistoryStack;

/// The keys these react to, as GLFW numbers them.
pub mod keys {
    /// `GLFW_KEY_SPACE`.
    pub const SPACE: i32 = 32;
    /// `GLFW_KEY_SLASH`.
    pub const SLASH: i32 = 47;
    /// `GLFW_KEY_ESCAPE`.
    pub const ESCAPE: i32 = 256;
    /// `GLFW_KEY_ENTER`.
    pub const ENTER: i32 = 257;
    /// `GLFW_KEY_TAB`.
    pub const TAB: i32 = 258;
    /// `GLFW_KEY_BACKSPACE`.
    pub const BACKSPACE: i32 = 259;
    /// `GLFW_KEY_DELETE`.
    pub const DELETE: i32 = 261;
    /// `GLFW_KEY_RIGHT`.
    pub const RIGHT: i32 = 262;
    /// `GLFW_KEY_LEFT`.
    pub const LEFT: i32 = 263;
    /// `GLFW_KEY_DOWN`.
    pub const DOWN: i32 = 264;
    /// `GLFW_KEY_UP`.
    pub const UP: i32 = 265;
    /// `GLFW_KEY_PAGE_UP`.
    pub const PAGE_UP: i32 = 266;
    /// `GLFW_KEY_PAGE_DOWN`.
    pub const PAGE_DOWN: i32 = 267;
    /// `GLFW_KEY_HOME`.
    pub const HOME: i32 = 268;
    /// `GLFW_KEY_END`.
    pub const END: i32 = 269;
    /// `GLFW_KEY_KP_ENTER`.
    pub const KEYPAD_ENTER: i32 = 335;

    /// `KeyState.isTextKey` — whether a key is about to type a character, those of the number pad
    /// included.
    pub fn is_text(key: i32) -> bool {
        key == SPACE || matches!(key, 39..=96 | 320..=336)
    }
}

/// How many states there are to go back to.
const MAX_HISTORY: usize = 100;

/// `Cursor` — a place between two characters. Later ones are greater.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub struct Cursor {
    /// `line`.
    pub line: usize,
    /// `col` — how many characters of the line are before it.
    pub column: usize,
}

impl Cursor {
    /// `new Cursor(line, col)`.
    pub fn new(line: usize, column: usize) -> Self {
        Self { line, column }
    }
}

/// A way for the caret to go.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    /// `moveLeft`, from the start of a line to the end of the one before.
    Left,
    /// `moveRight`.
    Right,
    /// `moveWord(-1)` — to the start of a word. Words have spaces between them.
    WordLeft,
    /// `moveWord(1)`.
    WordRight,
    /// `moveUp` and `page(-1)`, by that many lines.
    Up(usize),
    /// `moveDown` and `page(1)`.
    Down(usize),
    /// Home.
    LineStart,
    /// End.
    LineEnd,
    /// Ctrl and home.
    Start,
    /// Ctrl and end.
    End,
}

/// What came of a key or a command.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// It is none of the ones there are.
    Ignored,
    /// The text is as it was.
    Kept,
    /// The text is another.
    Edited,
}

/// `StringUtil.isAllowedChatCharacter`.
pub fn is_typeable(c: char) -> bool {
    c != '§' && c != '\u{7f}' && c >= ' '
}

/// Where column `column` starts, in bytes. Past the end, the end.
fn byte_at(line: &str, column: usize) -> usize {
    let start = line.char_indices().nth(column);
    start.map_or(line.len(), |(byte, _)| byte)
}

fn length(line: &str) -> usize {
    line.chars().count()
}

/// The lines, the caret and the selection of a text while it is edited.
#[derive(Clone, Debug)]
pub struct EditState {
    /// Never empty.
    lines: Vec<String>,
    /// `selStart` — where the selection was started.
    anchor: Cursor,
    /// `cursor` and `selEnd`.
    caret: Cursor,
    /// `None` for none, which [`HistoryStack`] has no size for.
    history: Option<HistoryStack<(Vec<String>, Cursor)>>,
    has_lines: bool,
}

impl EditState {
    /// An empty text, of one line for good or of any number.
    pub fn new(has_lines: bool) -> Self {
        Self {
            lines: vec![String::new()],
            anchor: Cursor::default(),
            caret: Cursor::default(),
            history: HistoryStack::new(MAX_HISTORY),
            has_lines,
        }
    }

    /// `getLines`.
    pub fn lines(&self) -> &[String] {
        &self.lines
    }

    /// One of them. Nothing for one there is not.
    pub fn line(&self, index: usize) -> &str {
        self.lines.get(index).map_or("", String::as_str)
    }

    /// Replaces all of it from outside, which is not for an undo. The caret is at the start.
    pub fn set_lines(&mut self, lines: Vec<String>) {
        self.lines = lines;
        if self.lines.is_empty() {
            self.lines.push(String::new());
        }
        self.select(Cursor::default(), Cursor::default());
    }

    /// `cursorPos`.
    pub fn caret(&self) -> Cursor {
        self.caret
    }

    /// The end of the text.
    fn end(&self) -> Cursor {
        let line = self.lines.len() - 1;
        Cursor::new(line, length(self.line(line)))
    }

    /// The nearest place there is.
    fn fit(&self, cursor: Cursor) -> Cursor {
        let line = cursor.line.min(self.lines.len() - 1);
        Cursor::new(line, cursor.column.min(length(self.line(line))))
    }

    /// `selMin` and `selMax` — from where to where. `None` when nothing is selected.
    pub fn selection(&self) -> Option<(Cursor, Cursor)> {
        let (from, to) = (self.anchor.min(self.caret), self.anchor.max(self.caret));
        (from != to).then_some((from, to))
    }

    /// `setSelection`, with the caret at `to`.
    pub fn select(&mut self, from: Cursor, to: Cursor) {
        (self.anchor, self.caret) = (self.fit(from), self.fit(to));
    }

    /// `selectAll`.
    pub fn select_all(&mut self) {
        self.select(Cursor::default(), self.end());
    }

    /// `selectWord` — the letters, digits and underscores around `at`. Nothing where there are none.
    pub fn select_word(&mut self, at: Cursor) {
        let at = self.fit(at);
        let line: Vec<char> = self.line(at.line).chars().collect();
        let is_word = |c: &&char| c.is_alphanumeric() || **c == '_';
        let before = line[..at.column].iter().rev().take_while(is_word).count();
        let after = line[at.column..].iter().take_while(is_word).count();
        self.select(
            Cursor::new(at.line, at.column - before),
            Cursor::new(at.line, at.column + after),
        );
    }

    /// `collapseSelectionToCursor`.
    pub fn deselect(&mut self) {
        self.anchor = self.caret;
    }

    /// `setCursor`. With shift the selection goes along, and else it goes.
    pub fn place(&mut self, at: Cursor, does_extend: bool) {
        self.caret = self.fit(at);
        if !does_extend {
            self.deselect();
        }
    }

    /// Moves the caret, with or without the selection.
    pub fn go(&mut self, step: Step, does_extend: bool) {
        self.place(self.after(step), does_extend);
    }

    /// Where the caret is after `step`.
    fn after(&self, step: Step) -> Cursor {
        let Cursor { line, column } = self.caret;
        let text: Vec<char> = self.line(line).chars().collect();
        let start = Cursor::new(line, 0);
        let end = Cursor::new(line, text.len());
        let is_space = |c: &&char| **c == ' ';
        match step {
            Step::Left | Step::WordLeft if column == 0 => match line.checked_sub(1) {
                Some(line) => Cursor::new(line, usize::MAX),
                None => start,
            },
            Step::Right | Step::WordRight if column == text.len() => {
                if line + 1 < self.lines.len() {
                    Cursor::new(line + 1, 0)
                } else {
                    end
                }
            }
            Step::Left => Cursor::new(line, column - 1),
            Step::Right => Cursor::new(line, column + 1),
            Step::WordLeft => {
                let before = &text[..column];
                let spaces = before.iter().rev().take_while(is_space).count();
                let word = before[..column - spaces].iter().rev();
                let letters = word.take_while(|c| !is_space(c)).count();
                Cursor::new(line, column - spaces - letters)
            }
            Step::WordRight => {
                let after = &text[column..];
                let letters = after.iter().take_while(|c| !is_space(c)).count();
                let spaces = after[letters..].iter().take_while(is_space).count();
                Cursor::new(line, column + letters + spaces)
            }
            Step::Up(by) => Cursor::new(line.saturating_sub(by), column),
            Step::Down(by) => Cursor::new(line.saturating_add(by), column),
            Step::LineStart => start,
            Step::LineEnd => end,
            Step::Start => Cursor::default(),
            Step::End => self.end(),
        }
    }

    // ---- editing ----

    /// `getHighlighted` — the selected text, lines and all.
    pub fn selected_text(&self) -> String {
        let Some((from, to)) = self.selection() else {
            return String::new();
        };
        let (first, last) = (self.line(from.line), self.line(to.line));
        let (start, end) = (byte_at(first, from.column), byte_at(last, to.column));
        if from.line == to.line {
            return first[start..end].to_owned();
        }
        let mut text = first[start..].to_owned();
        for line in &self.lines[from.line + 1..to.line] {
            text.push('\n');
            text.push_str(line);
        }
        text.push('\n');
        text.push_str(&last[..end]);
        text
    }

    /// `pushHistory` — remembers the text as it is, to come back to.
    pub fn record(&mut self) {
        let state = (self.lines.clone(), self.caret);
        if let Some(history) = &mut self.history {
            history.record(state);
        }
    }

    /// `insertText` and `replaceSelectionWith` — puts `text` where the selection is, or else the caret.
    /// The caret is after it.
    pub fn insert(&mut self, text: &str) {
        self.record();
        let (from, to) = self.selection().unwrap_or((self.caret, self.caret));
        self.splice(from, to, text);
    }

    fn splice(&mut self, from: Cursor, to: Cursor, text: &str) {
        let text = text.replace("\r\n", "\n").replace('\r', "\n");
        let text = if self.has_lines {
            text
        } else {
            text.replace('\n', " ")
        };
        let (first, last) = (self.line(from.line), self.line(to.line));
        let head = &first[..byte_at(first, from.column)];
        let tail = &last[byte_at(last, to.column)..];
        let whole = format!("{head}{text}");
        let mut lines: Vec<_> = whole.split('\n').map(str::to_owned).collect();
        let line = from.line + lines.len() - 1;
        let caret = Cursor::new(line, lines.last().map_or(0, |line| length(line)));
        if let Some(line) = lines.last_mut() {
            line.push_str(tail);
        }
        self.lines.splice(from.line..=to.line, lines);
        self.select(caret, caret);
    }

    /// `deleteChars` and `deleteWords` — the selection, or else what is between the caret and where
    /// `step` goes. False when that is nothing.
    pub fn delete(&mut self, step: Step) -> bool {
        let to = self.after(step);
        let around = (self.caret.min(to), self.caret.max(to));
        let (from, to) = self.selection().unwrap_or(around);
        let has_any = from != to;
        if has_any {
            self.record();
            self.splice(from, to, "");
        }
        has_any
    }

    /// `toggleCommentAtBol` — takes `prefix` from the start of every line that has some of the selection,
    /// or puts it there when any is without. The selection stays on what it was on.
    pub fn toggle_prefix(&mut self, prefix: &str) {
        self.record();
        let (from, to) = self.selection().unwrap_or((self.caret, self.caret));
        let lines = &mut self.lines[from.line..=to.line];
        let have_it = lines.iter().all(|line| line.starts_with(prefix));
        for line in lines {
            if have_it {
                line.drain(..prefix.len());
            } else {
                line.insert_str(0, prefix);
            }
        }
        let width = length(prefix);
        let moved = |at: Cursor| match at.column {
            0 => at,
            column if have_it => Cursor::new(at.line, column.saturating_sub(width)),
            column => Cursor::new(at.line, column + width),
        };
        self.select(moved(self.anchor), moved(self.caret));
    }

    /// Back to what was before the last edit, or `forward` again. False when there is nothing there.
    pub fn travel(&mut self, forward: bool) -> bool {
        let is_new = |history: &HistoryStack<(Vec<String>, Cursor)>| {
            let current = history.current();
            current.is_none_or(|(lines, _)| *lines != self.lines)
        };
        if self.history.as_ref().is_some_and(is_new) {
            self.record();
        }
        let Some(history) = &mut self.history else {
            return false;
        };
        let has_moved = if forward {
            history.redo()
        } else {
            history.undo()
        };
        let state = history.current().filter(|_| has_moved).cloned();
        let Some((lines, caret)) = state else {
            return false;
        };
        self.set_lines(lines);
        self.place(caret, false);
        true
    }

    // ---- keys and commands ----

    /// `onKeyDown` — moves, deletes, or starts a line. A key that would change the text is ignored when
    /// that is not allowed. `page` is how many lines can be seen.
    pub fn press(
        &mut self,
        key: i32,
        modifiers: Modifiers,
        is_editable: bool,
        page: usize,
    ) -> Outcome {
        let or = |is_so: bool, step, other| if is_so { step } else { other };
        let ctrl = modifiers.ctrl;
        let step = match key {
            keys::LEFT | keys::BACKSPACE => or(ctrl, Step::WordLeft, Step::Left),
            keys::RIGHT | keys::DELETE => or(ctrl, Step::WordRight, Step::Right),
            keys::HOME => or(ctrl, Step::Start, Step::LineStart),
            keys::END => or(ctrl, Step::End, Step::LineEnd),
            keys::UP if self.has_lines => Step::Up(1),
            keys::DOWN if self.has_lines => Step::Down(1),
            keys::PAGE_UP if self.has_lines => Step::Up(page.max(1)),
            keys::PAGE_DOWN if self.has_lines => Step::Down(page.max(1)),
            keys::ENTER if self.has_lines && is_editable => {
                self.insert("\n");
                return Outcome::Edited;
            }
            _ => return Outcome::Ignored,
        };
        if matches!(key, keys::BACKSPACE | keys::DELETE) {
            if !is_editable {
                return Outcome::Ignored;
            }
            return if self.delete(step) {
                Outcome::Edited
            } else {
                Outcome::Kept
            };
        }
        self.go(step, modifiers.shift);
        Outcome::Kept
    }

    /// `isTextCommand`.
    pub fn takes(command: &str) -> bool {
        matches!(
            command,
            "copy" | "cut" | "paste" | "select-all" | "undo" | "redo"
        )
    }

    /// `onExecuteCommand`. When the text cannot be edited, it can still be copied.
    pub fn run(&mut self, command: &str, is_editable: bool, game: &dyn Game) -> Outcome {
        if !Self::takes(command) || !is_editable && command != "copy" {
            return Outcome::Ignored;
        }
        let has_edited = match command {
            "copy" | "cut" => {
                let has_any = self.selection().is_some();
                if has_any {
                    game.set_clipboard(&self.selected_text());
                }
                if has_any && command == "cut" {
                    self.insert("");
                }
                has_any && command == "cut"
            }
            "paste" => {
                let text = game.clipboard();
                let has_any = !text.is_empty() || self.selection().is_some();
                if has_any {
                    self.insert(&text);
                }
                has_any
            }
            "undo" => self.travel(false),
            "redo" => self.travel(true),
            _ => {
                self.select_all();
                false
            }
        };
        if has_edited {
            Outcome::Edited
        } else {
            Outcome::Kept
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::fixture::{CTRL, NONE, SHIFT, TestGame};
    use super::*;

    fn state(text: &str) -> EditState {
        let mut state = EditState::new(true);
        state.set_lines(text.split('\n').map(str::to_owned).collect());
        state
    }

    /// The text with a `|` at the caret, and a `^` where the selection started.
    fn shown(state: &EditState) -> String {
        let mut lines = state.lines().to_vec();
        let mut marks = vec![(state.caret, '|')];
        if state.selection().is_some() {
            marks.push((state.anchor, '^'));
        }
        marks.sort();
        for (at, mark) in marks.into_iter().rev() {
            let byte = byte_at(&lines[at.line], at.column);
            lines[at.line].insert(byte, mark);
        }
        lines.join("/")
    }

    fn press(state: &mut EditState, keys: &[i32], modifiers: Modifiers) -> String {
        for key in keys {
            state.press(*key, modifiers, true, 2);
        }
        shown(state)
    }

    #[test]
    fn the_caret_stops_at_both_ends() {
        use keys::*;
        let mut text = state("ab\nc");
        assert_eq!(press(&mut text, &[LEFT], NONE), "|ab/c");
        assert_eq!(press(&mut text, &[UP], NONE), "|ab/c");
        assert_eq!(press(&mut text, &[RIGHT; 3], NONE), "ab/|c");
        assert_eq!(press(&mut text, &[RIGHT; 3], NONE), "ab/c|");
        assert_eq!(press(&mut text, &[DOWN], NONE), "ab/c|");
        assert_eq!(press(&mut text, &[LEFT; 2], NONE), "ab|/c");
        assert_eq!(press(&mut text, &[DOWN], NONE), "ab/c|", "a shorter line");
        assert_eq!(press(&mut text, &[HOME], NONE), "ab/|c");
        assert_eq!(press(&mut text, &[HOME], CTRL), "|ab/c");
        assert_eq!(press(&mut text, &[END], NONE), "ab|/c");
        assert_eq!(press(&mut text, &[END], CTRL), "ab/c|");

        let mut empty = state("");
        for key in [LEFT, RIGHT, UP, DOWN, HOME, END, PAGE_UP, PAGE_DOWN] {
            assert_eq!(press(&mut empty, &[key], NONE), "|");
            assert_eq!(press(&mut empty, &[key], SHIFT), "|");
        }
        for key in [BACKSPACE, DELETE] {
            assert_eq!(empty.press(key, NONE, true, 1), Outcome::Kept);
        }
        assert_eq!(empty.press(TAB, NONE, true, 1), Outcome::Ignored);
        assert!(!empty.travel(false), "nothing was done");
    }

    #[test]
    fn a_page_is_what_can_be_seen() {
        use keys::*;
        let mut text = state("a\nb\nc\nd");
        assert_eq!(press(&mut text, &[PAGE_DOWN], NONE), "a/b/|c/d");
        assert_eq!(press(&mut text, &[PAGE_DOWN; 2], NONE), "a/b/c/|d");
        assert_eq!(press(&mut text, &[PAGE_UP; 5], SHIFT), "|a/b/c/^d");
        text.press(DOWN, NONE, true, 0);
        text.press(PAGE_DOWN, NONE, true, 0);
        assert_eq!(shown(&text), "a/b/|c/d", "one at least");
    }

    #[test]
    fn words_have_spaces_between_them() {
        use keys::*;
        let mut text = state("one  two\nx");
        assert_eq!(press(&mut text, &[RIGHT], CTRL), "one  |two/x");
        assert_eq!(press(&mut text, &[RIGHT], CTRL), "one  two|/x");
        assert_eq!(press(&mut text, &[RIGHT], CTRL), "one  two/|x");
        assert_eq!(press(&mut text, &[LEFT; 2], CTRL), "one  |two/x");
        assert_eq!(press(&mut text, &[LEFT; 3], CTRL), "|one  two/x");
        assert_eq!(press(&mut text, &[DELETE], CTRL), "|two/x");
        assert_eq!(press(&mut text, &[END, BACKSPACE], CTRL), "two/|");
        assert_eq!(press(&mut text, &[BACKSPACE], CTRL), "two|");
    }

    #[test]
    fn a_selection_over_a_line_break_is_replaced() {
        use keys::*;
        let mut text = state("abc\ndef\nghi");
        text.place(Cursor::new(0, 2), false);
        assert_eq!(
            press(&mut text, &[DOWN, DOWN, LEFT], SHIFT),
            "ab^c/def/g|hi"
        );
        assert_eq!(text.selected_text(), "c\ndef\ng");
        assert_eq!(
            text.selection(),
            Some((Cursor::new(0, 2), Cursor::new(2, 1)))
        );
        text.insert("X\r\nY\rZ");
        assert_eq!(shown(&text), "abX/Y/Z|hi");
        text.select(Cursor::new(2, 1), Cursor::new(0, 1));
        assert_eq!(shown(&text), "a|bX/Y/Z^hi", "backwards");
        assert_eq!(press(&mut text, &[BACKSPACE], NONE), "a|hi");
        assert_eq!(press(&mut text, &[ENTER], NONE), "a/|hi");
        assert_eq!(press(&mut text, &[BACKSPACE], NONE), "a|hi");
        assert_eq!(press(&mut text, &[END, DELETE], NONE), "ahi|");
        text.select(Cursor::new(9, 9), Cursor::new(0, 9));
        assert_eq!(shown(&text), "ahi|", "there is nothing out there");
    }

    #[test]
    fn a_column_is_a_character_of_any_size() {
        use keys::*;
        let mut text = state("ก🦀é");
        assert_eq!(press(&mut text, &[RIGHT, RIGHT], NONE), "ก🦀|é");
        assert_eq!(press(&mut text, &[BACKSPACE], NONE), "ก|é");
        text.insert("ส");
        assert_eq!((shown(&text).as_str(), text.caret().column), ("กส|é", 2));
    }

    #[test]
    fn a_word_is_selected_around_a_place() {
        let mut text = state("let foo_1 = 2");
        let mut word = |column| {
            text.select_word(Cursor::new(0, column));
            text.selected_text()
        };
        assert_eq!([word(4), word(6), word(9)], ["foo_1"; 3]);
        assert_eq!(word(10), "", "between two spaces is none");
        assert_eq!([word(12), word(99)], ["2"; 2]);
    }

    #[test]
    fn edits_are_undone_one_by_one() {
        let mut text = state("");
        for word in ["a", "b", "c"] {
            text.insert(word);
        }
        text.go(Step::Start, false);
        text.delete(Step::Right);
        let mut undone = Vec::new();
        while text.travel(false) {
            undone.push(shown(&text));
        }
        assert_eq!(undone, ["|abc", "ab|", "a|", "|"]);
        assert!(text.travel(true) && text.travel(true));
        assert_eq!(shown(&text), "ab|");
        text.insert("x");
        assert!(!text.travel(true), "that way is gone");
        assert_eq!(shown(&text), "abx|");
        assert!(text.travel(false));
        assert_eq!(shown(&text), "ab|");
    }

    #[test]
    fn commands_use_the_clipboard() {
        let game = TestGame::default();
        let mut text = state("ab\ncd");
        assert_eq!(text.run("copy", true, &game), Outcome::Kept);
        assert_eq!(game.clipboard(), "", "nothing is selected");
        assert_eq!(text.run("paste", true, &game), Outcome::Kept);
        assert_eq!(text.run("select-all", true, &game), Outcome::Kept);
        assert_eq!(shown(&text), "^ab/cd|");
        assert_eq!(text.run("cut", false, &game), Outcome::Ignored);
        assert_eq!(text.run("copy", false, &game), Outcome::Kept);
        assert_eq!(game.clipboard(), "ab\ncd");
        assert_eq!(text.run("cut", true, &game), Outcome::Edited);
        assert_eq!(shown(&text), "|");
        text.run("paste", true, &game);
        text.run("paste", true, &game);
        assert_eq!(shown(&text), "ab/cdab/cd|");
        assert_eq!(text.run("undo", true, &game), Outcome::Edited);
        assert_eq!(shown(&text), "ab/cd|");
        assert_eq!(text.run("redo", true, &game), Outcome::Edited);
        assert_eq!(text.run("redo", true, &game), Outcome::Kept);
        assert_eq!(text.run("save", true, &game), Outcome::Ignored);
    }

    #[test]
    fn a_field_stays_one_line() {
        let mut field = EditState::new(false);
        field.insert("a\r\nb\nc");
        assert_eq!(shown(&field), "a b c|");
        assert_eq!(field.press(keys::ENTER, NONE, true, 1), Outcome::Ignored);
        assert_eq!(field.press(keys::UP, NONE, true, 1), Outcome::Ignored);
    }

    #[test]
    fn lines_get_a_prefix_and_lose_it() {
        let mut text = state("a\n//b\nc");
        text.select(Cursor::new(0, 1), Cursor::new(1, 0));
        text.toggle_prefix("//");
        assert_eq!(shown(&text), "//a^/|////b/c");
        text.toggle_prefix("//");
        assert_eq!(shown(&text), "a^/|//b/c");
        text.place(Cursor::new(1, 1), false);
        text.toggle_prefix("//");
        assert_eq!(shown(&text), "a/|b/c", "the caret was in the middle of it");
        assert!(text.travel(false));
        assert_eq!(shown(&text), "a//|/b/c");
    }

    #[test]
    fn keys_that_type_are_told_from_those_that_do_not() {
        for key in [keys::SPACE, 39, 65, 96, 320, 336] {
            assert!(keys::is_text(key), "{key}");
        }
        for key in [0, 33, 97, keys::ENTER, keys::LEFT, 290, 340] {
            assert!(!keys::is_text(key), "{key}");
        }
        assert!(is_typeable('é') && !is_typeable('§') && !is_typeable('\n'));
    }
}
