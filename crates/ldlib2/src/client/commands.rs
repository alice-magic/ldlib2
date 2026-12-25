//! `ClientCommands` — what can be typed into the chat to look after the client.
//!
//! In Java it builds the tree of Mojang's Brigadier. Here a [`Command`] is that tree with nothing but words in
//! it, and one text at the end where a command takes one. `mod-ldlib2` registers the first word of each with the
//! game, hands on whatever follows it to [`Commands::run`], and asks [`Commands::suggest`] what could come next.
//!
//! | Command | |
//! |---|---|
//! | `ldlib2_client reload_shader` | [`Client::reload_shaders`] |
//! | `ldlib2_font mode`, `ldlib2_font stats` | the next [`FontRenderMode`](super::config::FontRenderMode), and the readout. While developing |
//! | `ldlib2_screen_test <name>` | opens a UI that was added with [`Client::add_screen_test`] |
//!
//! A command does something to a [`Client`], unless it says to what else. Those of a server are the same tree, over
//! a [`CommandSource`](crate::core::CommandSource).
//!
//! # What was dropped
//!
//! - `ldlib2_autotest`, which is the UI tests'. They add it themselves, with [`Commands::add`].

use std::cell::RefCell;
use std::error::Error;
use std::fmt;
use std::rc::Rc;

use super::Client;

/// What a command does: with the text after it, and saying what came of it, a text to show. An error is one to
/// show in red.
pub type RunCommand<S = Client> = Rc<dyn Fn(&mut S, &str) -> Result<String, String>>;

/// What could be typed after a command.
pub type Suggest<S = Client> = Rc<dyn Fn(&S) -> Vec<String>>;

/// `LiteralArgumentBuilder` — a word, and what can follow it.
pub struct Command<S = Client> {
    /// The word.
    pub name: String,
    /// `then`.
    pub children: Vec<Command<S>>,
    /// `executes`. With [`Self::suggest`] it takes a text, and without it none.
    pub run: Option<RunCommand<S>>,
    /// `argument` and `suggests`.
    pub suggest: Option<Suggest<S>>,
}

impl<S> Clone for Command<S> {
    fn clone(&self) -> Self {
        Self {
            name: self.name.clone(),
            children: self.children.clone(),
            run: self.run.clone(),
            suggest: self.suggest.clone(),
        }
    }
}

impl<S> Command<S> {
    /// One that only begins others.
    pub fn new(name: &str, children: Vec<Self>) -> Self {
        Self {
            name: name.to_owned(),
            children,
            run: None,
            suggest: None,
        }
    }

    /// One that does something.
    pub fn leaf(name: &str, run: impl Fn(&mut S) -> Result<String, String> + 'static) -> Self {
        Self {
            run: Some(Rc::new(move |source, _| run(source))),
            ..Self::new(name, Vec::new())
        }
    }

    /// One that takes a text: the rest of the line.
    pub fn with_text(
        name: &str,
        suggest: impl Fn(&S) -> Vec<String> + 'static,
        run: impl Fn(&mut S, &str) -> Result<String, String> + 'static,
    ) -> Self {
        Self {
            run: Some(Rc::new(run)),
            suggest: Some(Rc::new(suggest)),
            ..Self::new(name, Vec::new())
        }
    }
}

/// Why a command did nothing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CommandError {
    /// There is none like that. What was not understood is in it, or nothing when something is missing.
    Unknown(String),
    /// It could not do it, and says why.
    Failed(String),
}

impl fmt::Display for CommandError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unknown(rest) if rest.is_empty() => write!(f, "the command is not complete"),
            Self::Unknown(rest) => write!(f, "unknown command at {rest:?}"),
            Self::Failed(why) => f.write_str(why),
        }
    }
}

impl Error for CommandError {}

/// All of them. A clone has the same ones.
pub struct Commands<S = Client>(Rc<RefCell<Vec<Command<S>>>>);

impl<S> Clone for Commands<S> {
    fn clone(&self) -> Self {
        Self(Rc::clone(&self.0))
    }
}

impl<S> Default for Commands<S> {
    fn default() -> Self {
        Self(Rc::default())
    }
}

/// The first word of a line, and what is after it.
fn first_word(line: &str) -> (&str, &str) {
    let line = line.trim_start();
    let (word, rest) = line.split_once(char::is_whitespace).unwrap_or((line, ""));
    (word, rest.trim_start())
}

impl Commands {
    /// `createClientCommands`. The ones for fonts are only for who works on them.
    pub fn standard(is_developing: bool) -> Self {
        let commands = Self::default();
        commands.add(Command::new(
            "ldlib2_client",
            vec![Command::leaf("reload_shader", |client: &mut Client| {
                client.reload_shaders();
                Ok("Shaders reloaded".to_owned())
            })],
        ));
        if is_developing {
            commands.add(Command::new(
                "ldlib2_font",
                vec![
                    Command::leaf("mode", |client: &mut Client| {
                        let mut font = client.config.font();
                        font.font_render_mode = font.font_render_mode.next();
                        client.config.set_font(&font);
                        Ok(format!("LDLib text: {}", font.font_render_mode.name()))
                    }),
                    Command::leaf("stats", |client: &mut Client| {
                        let is_shown = client.toggle_font_overlay();
                        let state = if is_shown { "enabled" } else { "disabled" };
                        Ok(format!("LDLib font stats overlay {state}"))
                    }),
                ],
            ));
        }
        commands.add(Command::with_text(
            "ldlib2_screen_test",
            Client::screen_tests,
            |client, name| {
                let is_open = client.open_screen_test(name);
                let gone = || format!("no screen test {name:?}");
                is_open.then(String::new).ok_or_else(gone)
            },
        ));
        commands
    }
}

impl<S> Commands<S> {
    /// `dispatcher.register` — a command with this first word takes the place of another.
    pub fn add(&self, command: Command<S>) {
        let mut all = self.0.borrow_mut();
        all.retain(|known| known.name != command.name);
        all.push(command);
    }

    /// The first words, to register with the game.
    pub fn names(&self) -> Vec<String> {
        let all = self.0.borrow();
        all.iter().map(|command| command.name.clone()).collect()
    }

    /// Follows a line as far as it is words of commands: the last of those, and what comes after.
    fn find<'l>(&self, line: &'l str) -> Option<(Command<S>, &'l str)> {
        let (word, mut rest) = first_word(line);
        let all = self.0.borrow();
        let mut command = all.iter().find(|command| command.name == word)?;
        loop {
            let (word, after) = first_word(rest);
            let next = command.children.iter().find(|child| child.name == word);
            let Some(next) = next else {
                return Some((command.clone(), rest));
            };
            (command, rest) = (next, after);
        }
    }

    /// Runs a line, without the slash. What it says may be nothing.
    ///
    /// # Errors
    ///
    /// When there is no such command, or it did not work.
    pub fn run(&self, source: &mut S, line: &str) -> Result<String, CommandError> {
        let line = line.trim();
        let unknown = |rest: &str| CommandError::Unknown(rest.to_owned());
        let (command, rest) = self.find(line).ok_or_else(|| unknown(line))?;
        let takes_text = command.suggest.is_some();
        // A text where none is wanted, and none where one is.
        if takes_text == rest.is_empty() {
            return Err(unknown(rest));
        }
        let run = command.run.ok_or_else(|| unknown(rest))?;
        run(source, rest).map_err(CommandError::Failed)
    }

    /// `suggests` — what the last word of a line could be.
    pub fn suggest(&self, source: &S, line: &str) -> Vec<String> {
        let is_new = line.ends_with(char::is_whitespace);
        let begun = if is_new {
            ""
        } else {
            line.rsplit(char::is_whitespace).next().unwrap_or("")
        };
        let before = line[..line.len() - begun.len()].trim();
        let words = if before.is_empty() {
            self.names()
        } else {
            match self.find(before) {
                Some((command, "")) => {
                    let children = command.children.iter().map(|child| child.name.clone());
                    let texts = command
                        .suggest
                        .map_or(Vec::new(), |suggest| suggest(source));
                    children.chain(texts).collect()
                }
                _ => Vec::new(),
            }
        };
        let is_begun = |word: &String| word.starts_with(begun);
        words.into_iter().filter(is_begun).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::super::fixture::client;
    use super::*;
    use crate::client::config::FontRenderMode;
    use crate::gui::ui::elements::text::TextElement;

    fn run(client: &mut Client, line: &str) -> Result<String, CommandError> {
        client.commands.clone().run(client, line)
    }

    #[test]
    fn a_line_is_followed_word_by_word() {
        let mut client = client();
        let said = run(&mut client, " ldlib2_client   reload_shader ");
        assert_eq!(said, Ok("Shaders reloaded".to_owned()));
        for (line, rest) in [
            ("", ""),
            ("ldlib2_client", ""),
            ("ldlib2_client reload", "reload"),
            ("ldlib2_client reload_shader now", "now"),
            ("ldlib2_screen_test", ""),
            ("help", "help"),
        ] {
            let error = CommandError::Unknown(rest.to_owned());
            assert_eq!(run(&mut client, line), Err(error), "{line:?}");
        }
    }

    #[test]
    fn the_font_can_be_looked_at_in_every_mode() {
        let mut client = client();
        let said = run(&mut client, "ldlib2_font mode");
        assert_eq!(said, Ok("LDLib text: VANILLA".to_owned()));
        assert_eq!(
            client.config.font().font_render_mode,
            FontRenderMode::Vanilla
        );
        let said = run(&mut client, "ldlib2_font stats").unwrap();
        assert_eq!(said, "LDLib font stats overlay enabled");
        let said = run(&mut client, "ldlib2_font stats").unwrap();
        assert_eq!(said, "LDLib font stats overlay disabled");
        assert_eq!(
            Commands::standard(false).names(),
            ["ldlib2_client", "ldlib2_screen_test"]
        );
    }

    #[test]
    fn a_screen_test_is_opened_by_its_name() {
        let mut client = client();
        for name in ["test button", "text"] {
            client.add_screen_test(name, |client| {
                client.kit.element(TextElement::label(&client.kit))
            });
        }
        let suggest = |line: &str| client.commands.suggest(&client, line);
        assert_eq!(suggest("ldlib2_s"), ["ldlib2_screen_test"]);
        assert_eq!(suggest("ldlib2_screen_test "), ["test button", "text"]);
        assert_eq!(suggest("ldlib2_screen_test tex"), ["text"]);
        assert_eq!(suggest("ldlib2_font "), ["mode", "stats"]);
        assert_eq!(suggest("nowhere "), [""; 0]);
        assert_eq!(
            run(&mut client, "ldlib2_screen_test test button"),
            Ok(String::new())
        );
        assert_eq!(&*client.screen().unwrap().root().element_name(), "label");
        let gone = run(&mut client, "ldlib2_screen_test gone").unwrap_err();
        assert_eq!(gone.to_string(), "no screen test \"gone\"");
    }

    #[test]
    fn a_command_can_be_added_and_replaced() {
        let mut client = client();
        for word in ["one", "two"] {
            let say = move |_: &mut Client| Ok(word.to_owned());
            client.commands.add(Command::leaf("say", say));
        }
        assert_eq!(run(&mut client, "say"), Ok("two".to_owned()));
        client
            .commands
            .add(Command::leaf("fail", |_| Err("no".to_owned())));
        assert_eq!(
            run(&mut client, "fail"),
            Err(CommandError::Failed("no".into()))
        );
    }
}
