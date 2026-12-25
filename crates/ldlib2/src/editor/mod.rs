//! `com.lowdragmc.lowdraglib2.editor` — the parts of the in-game editor that are not its windows.
//!
//! | Module | Java |
//! |---|---|
//! | [`keymap`] | `editor.keymap` and `editor.keymap.ui` — what the editor can do, and the keys for it |
//! | [`settings`] | `editor.settings` — what the user has set, the file it is in, and the pages to set it on |
//! | [`project`] | `editor.project` — what is being edited, and the file that is in |
//! | [`resource`] | `editor.resource` and `editor.ui.resource` — what is kept for later, by kinds, and the panel it is in |
//! | [`browser`] | `editor.ui.browser` — the files of the game, and what the editor can do with them |
//!
//! The first two are packages of their own, as in Java: each has a part that is only data and one that
//! is widgets. A project is one file, for it is two interfaces.
//!
//! # Without an `Editor`
//!
//! `editor.ui` is not ported, and `Editor` is the root of it. Nearly everything here is handed one in
//! Java, and uses little of it. So each takes the little it uses: a [`Keymap`](keymap::Keymap), the
//! element the editor is, or a trait with what it asks of the window it is in. A handler or a page that
//! needs more has it from where it is made. That is what Java's own keymap does, to be free of the UI.
//!
//! `ClipboardManager` is [`Game::clipboard`](crate::gui::ui::elements::Game::clipboard).

pub mod browser;
pub mod keymap;
pub mod project;
pub mod resource;
pub mod settings;

/// `ResourceLocation.toLanguageKey(type)` — `keymap.ldlib2.editor.save` for `ldlib2:editor.save`.
pub fn language_key(kind: &str, id: &str) -> String {
    format!("{kind}.{}", id.replacen(':', ".", 1))
}
