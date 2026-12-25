//! The root of `com.lowdragmc.lowdraglib2`, and what is around it — the half of the library that a server has.
//!
//! # A server is made like a client
//!
//! [`client`](crate::client) has the game in one trait and the library in one value. So has this:
//!
//! | | A client | A server |
//! |---|---|---|
//! | what is asked of the game | [`ClientHost`](crate::client::ClientHost) | [`ServerHost`] |
//! | what the game asks for | [`Client`](crate::client::Client) | [`Server`] |
//! | what can be typed | [`Commands`] | the same, over a [`CommandSource`] |
//!
//! `LDLib2` is the class a loader makes, and `Platform` the one that knows the loader. There is none here, so the
//! first is [`Server::new`] and [`Client::new`](crate::client::Client::new), whichever there is to be. The second is
//! what both hosts have to say, whatever they are: the trait [`Platform`].
//!
//! It does *not* say which side it is. `LDLib2.isClient` asks for the program, and `isServer` and `isRemote` for the
//! thread, since a game somebody plays alone is both at once, and any class of it may be called from either. Here
//! who has a [`Server`] is on the server. A game that is both has one of each, and one host can answer for the two.
//!
//! A [`Server`] is there from when the game's server starts until it stops. So `SERVER_REGISTRY_ACCESS`, which is
//! set and cleared then, and `serverSafe`, which asks whether there is still time, have nothing to do.
//!
//! # What `mod-ldlib2` implements
//!
//! [`ServerHost`], and a call for each of these:
//!
//! | When | Call | In Java |
//! |---|---|---|
//! | a server is about to start | [`Server::new`] | `CommonProxy`, `ServerAboutToStartEvent` |
//! | every tick | [`Server::tick`], and [`SyncPacketBatch`](crate::syncdata::SyncPacketBatch) for what is synced | the clock of `AsyncThreadData` |
//! | a command is typed | [`Server::run`], [`Server::suggest`] | `RegisterCommandsEvent` |
//! | a call of a client arrives | [`RpcPackets::receive`] of [`Server::packets`] | `RegisterPayloadHandlersEvent` |
//! | a level is unloaded | [`Server::unload_level`] | `LevelEvent.Unload` |
//! | the server stops | [`Server::close`] | `ServerStoppingEvent`, `ServerStoppedEvent` |
//!
//! # What is where
//!
//! | File | Java |
//! |---|---|
//! | here | `LDLib2`, `Platform`, `CommonProxy`, `CommonListeners`, `ServerCommands`; and of `LDLib2Registries`, `core`, `plugin` and `integration` what became of them |
//! | [`registry`](crate::registry) | `registry/` |
//! | [`misc`](crate::misc) | `misc/` |
//! | [`async`](crate::async) | `async/` |
//!
//! One for each package, since none knows of another, but for this one. It knows all of them, as a root does. The
//! packages without a file are lists of what the game or another mod is told, and there is no code to them here.
//!
//! # `LDLib2Registries`
//!
//! Is a list of static maps. Each is a field of what uses it:
//!
//! | Java | Here |
//! |---|---|
//! | `UI_ELEMENTS` | [`ElementRegistry`](crate::gui::ui::widget::ElementRegistry) |
//! | `RENDERERS` | [`RendererRegistry`](crate::client::renderer::RendererRegistry) |
//! | `GUI_TEXTURES` | the shapes a [`Texture`](crate::gui::ui::style::values::Texture) can have, and [`ResourceKind`](crate::editor::resource::kind::ResourceKind) for a menu of them |
//! | `CONFIGURATOR_ACCESSORS` | [`configurator`](crate::configurator) |
//! | `RESOURCE_PROVIDER_TYPES` | the two there are: [`ResourcePath`](crate::editor::resource::path::ResourcePath) |
//! | `SCREEN_TESTS`, `MENU_TESTS` | [`Client::add_screen_test`](crate::client::Client::add_screen_test), [`Server::add_menu_test`] |
//! | `UI_SCENARIOS`, `UI_RECORDINGS`, `MP_SCENARIOS` | whatever is given to [`uitest::run`](crate::uitest::run) |
//! | and what `CommonProxy.init` fills: `AccessorRegistries`, `RPCPacketDistributor` | [`Server::accessors`], [`Server::packets`] |
//! | `PropertyRegistry`, `TypeHandles` | [`PropertyRegistry`](crate::gui::ui::style::properties::PropertyRegistry), [`TypeHandles`](crate::nodegraph::types::TypeHandles) |
//!
//! A client that has joined somebody else's server has no [`Server`], and accessors and packets of its own.
//!
//! # `core.mixins`
//!
//! Is 61 files that change classes of Minecraft, for want of an event. A host that is asked for something, and calls
//! when something happens, needs none of them:
//!
//! | Mixins | What they are for | Here |
//! |---|---|---|
//! | `BlockEntityMixin` | has a block entity sync and save its fields | [`SyncHolder`](crate::syncdata::SyncHolder), [`PersistManagedHolder`](crate::syncdata::PersistManagedHolder) |
//! | nine that are about blocks, items, models and sprites | draw an `IRenderer` where a model would be | [`BlockRenderers`](crate::client::renderer::BlockRenderers), which the host asks |
//! | `shader/` | geometry shaders, and `#define`s | [`client::shader`](crate::client::shader) |
//! | `ui/render/` | notice whoever draws in between, and count it | [`DrawList`](crate::gui::ui::rendering::batch::DrawList). Nobody can |
//! | `ui/GuiGraphicsMixin` | the size of a window that is not the game's | [`Surface`](crate::gui::ui::rendering::Surface) |
//! | `ui/`, screens and menus | have a UI in the game's screens, and tell of a menu that is made | [`Client`](crate::client::Client) for a screen of its own, and [`gui::holder`](crate::gui::holder) for a menu. One in the game's own is the host's to put there |
//! | `ui/`, mouse, keyboard and clipboard | keep the user out of a test | [`uitest::Input`](crate::uitest::Input), [`HarnessGame`](crate::uitest::HarnessGame) |
//! | `SimpleTextureMixin` | the size of an image | [`GuiHost::image_size`](crate::gui::ui::rendering::GuiHost::image_size) |
//! | `PackConfigMixin`, `ReloadableResourceManagerMixin` | have the `ldlib2` folder as a pack | [`utils::assets`](crate::utils::assets) |
//! | `WorldLoaderMixin`, `ReloadableServerResourcesMixin` | keep the registries and files of a server that is not there yet | nothing asks for them |
//! | `FluidTankMixin` | make NeoForge's tank an `IFluidHandlerModifiable` | [`FluidHandler`](crate::misc::FluidHandler), for the host's own |
//! | `LDLib2MixinPlugin`, `MixinPluginShared` | which other mods there are | [`Platform::is_mod_loaded`] |
//! | `accessor/`, `ParticleEngineAccessor` | read what is private | nothing is |
//! | `ParticleEngineMixin` | forgets the kinds of particles there are none of | nothing. That is the game's |
//! | `ObjModelMixin` | has NeoForge read faces with more than four corners | nothing. The host reads the models |
//! | `emi/`, `kjs/` | those mods | see below |
//!
//! # `integration` and `plugin`
//!
//! Have no module. A [`ClientHost`](crate::client::ClientHost) does not change that, for it is not the game that was
//! missing. Each class in `integration` implements an interface of JEI, REI, EMI or KubeJS, which are mods for the
//! JVM:
//!
//! - `xei`. A viewer needs to know what is under the pointer, and to put something there. That is
//!   [`ItemSlot::lookup`](crate::gui::ui::elements::stacks::ItemSlot::lookup) and
//!   [`Bindable::set_value`](crate::gui::ui::elements::Bindable::set_value), and `XEITooltipContext` is the argument of
//!   [`ItemSlot::tooltips`](crate::gui::ui::elements::stacks::ItemSlot::tooltips). What a recipe takes is a
//!   [`Cycle`](crate::misc::Cycle). A viewer finds the slots of a UI by going through its elements, and a trait for
//!   one can be written when there is one.
//! - `kjs`. Lets a script use the classes, by reflection, and open a UI by a name. Without either a script would need
//!   every method declared to it, and there is no script.
//! - `moddevmcp`. All of it is commented out in Java.
//!
//! `plugin` finds classes that want to be called once the library is there. Whoever makes a [`Server`] or a
//! `Client` has it on the next line.
//!
//! # Menus
//!
//! A UI on both sides, and the slots in it, is a [`ModularUIContainerMenu`](crate::gui::holder::ModularUIContainerMenu).
//! A host has one [`LDMenuTypes`](crate::gui::factory::LDMenuTypes) for each side next to what is here, and answers
//! [`ServerHost::open_ui`] with [`LDMenuTypes::player_ui`](crate::gui::factory::LDMenuTypes::player_ui). What the two
//! then tell each other is [`gui::sync`](crate::gui::sync).
//!
//! # What was dropped
//!
//! - `BLOCKS`, `ITEMS`, `BLOCK_ENTITY_TYPES` and the creative tab. They are the `test` package's, but for the
//!   renderer block, which the host registers and [`BlockRenderers`](crate::client::renderer::BlockRenderers) draws.
//! - `PackResourceManager`, which [`editor::resource`](crate::editor::resource) does without.
//! - `platformName`, `isForge`, `isDatagen` and `isJeiLoaded` with those like it, which are
//!   [`Platform::is_mod_loaded`] with a name. `LOGGER`, `GSON` and `RANDOM`.
//! - `isValidResourceLocation`. What reads a location says itself when it is none.
//!
//! # Deviations
//!
//! - What a command found is given as JSON, which is nearly all of it NBT's own notation too.
//! - `/ldlib2_utils copy_block_tag` takes no `^`, for which one has to know where the player looks.
//!
//! As in Java, `/ldlib2_utils` asks for no permission: whoever can type can read what is in any block or entity. A
//! host that minds does not register it.

use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::path::PathBuf;
use std::rc::Rc;

use glam::DVec3;
use serde_json::Value;
use uuid::Uuid;

use crate::r#async::{AsyncThreadData, PeriodTask, contained};
use crate::client::commands::{Command, CommandError, Commands};
use crate::gui::editor::WINDOW_ID;
use crate::networking::RpcPackets;
use crate::registry::{LDLRegister, LDLRegistry, RegistryError};
use crate::syncdata::AccessorRegistries;
use crate::utils::assets::AssetMounts;
use crate::utils::data::{BlockPos, CompoundTag};

/// `LDLib2.MOD_ID`.
pub const MOD_ID: &str = "ldlib2";

/// `LDLib2.id`.
pub fn id(path: &str) -> String {
    format!("{MOD_ID}:{path}")
}

/// `LDLib2.getAssetsDir` — the folder with a folder for each namespace. Makes it, and the library's own in it.
///
/// # Errors
///
/// When it is not there and cannot be made.
pub fn assets_dir(mounts: &AssetMounts) -> io::Result<PathBuf> {
    let folder = mounts.game().join(MOD_ID).join("assets");
    fs::create_dir_all(folder.join(MOD_ID))?;
    Ok(folder)
}

/// `Platform` — what both sides ask of the game they are in. See [the module](self).
pub trait Platform {
    /// `isDevEnv` — whether whoever plays works on a mod.
    fn is_developing(&self) -> bool {
        false
    }

    /// `isModLoaded`.
    fn is_mod_loaded(&self, _mod_id: &str) -> bool {
        false
    }
}

/// `CommandSourceStack` — who typed a command, and where.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Caller {
    /// `None` for the console, or a block.
    pub player: Option<Uuid>,
    /// `minecraft:overworld`.
    pub level: String,
    /// What a `~` is counted from.
    pub position: DVec3,
}

/// What a server asks of the game. Each method has an answer for a game that cannot do it. See
/// [the module](self).
pub trait ServerHost: Platform {
    /// `isSingleplayer`.
    fn is_singleplayer(&self) -> bool {
        false
    }

    /// `PlayerUIMenuType.openUI` — has the client of that player open the UI with that id. False when there is
    /// none.
    fn open_ui(&self, _player: Uuid, _id: &str) -> bool {
        false
    }

    /// `BlockEntity.saveWithoutMetadata`. `None` when there is nothing in the block, or it is not loaded.
    fn block_entity(&self, _level: &str, _pos: BlockPos) -> Option<CompoundTag> {
        None
    }

    /// `EntityArgument.getEntity` and `saveWithoutId`. `None` unless exactly one entity is meant by `selector`.
    fn entity(&self, _caller: &Caller, _selector: &str) -> Option<CompoundTag> {
        None
    }

    /// `ClickEvent.Action.COPY_TO_CLIPBOARD` — shows them a text that a click copies. False when it can only be
    /// shown, as it can to the console.
    fn offer_text(&self, _caller: &Caller, _text: &str) -> bool {
        false
    }

    /// `BlockEntity.setChanged`. Nothing, when there is no longer anything in that block.
    fn set_changed(&self, _level: &str, _pos: BlockPos) {}
}

/// What a [`Command`] of a server is run with. One of a mod's keeps in its closure what else it needs.
pub struct CommandSource {
    /// The game.
    pub host: Rc<dyn ServerHost>,
    /// Who typed it.
    pub caller: Caller,
}

impl CommandSource {
    /// Has whoever typed it see a UI.
    fn open_ui(&self, id: &str) -> Result<String, String> {
        let player = self.caller.player.ok_or("Only a player can open a UI")?;
        let is_open = self.host.open_ui(player, id);
        let gone = || format!("No UI {id:?}");
        is_open.then(String::new).ok_or_else(gone)
    }

    /// Lets them copy it, or shows it.
    fn offer(&self, tag: CompoundTag) -> String {
        let text = Value::Object(tag).to_string();
        if self.host.offer_text(&self.caller, &text) {
            String::new()
        } else {
            text
        }
    }
}

/// `BlockPosArgument` — three whole numbers. With a `~` one is counted from `from`, and need not be whole.
fn block_pos(text: &str, from: DVec3) -> Option<BlockPos> {
    let mut words = text.split_whitespace();
    let mut axis = |from: f64| {
        let word = words.next()?;
        let Some(offset) = word.strip_prefix('~') else {
            return word.parse().ok();
        };
        let offset = if offset.is_empty() {
            0.0
        } else {
            offset.parse().ok()?
        };
        let at: f64 = from + offset;
        at.is_finite().then_some(at.floor() as i32)
    };
    let pos = BlockPos::new(axis(from.x)?, axis(from.y)?, axis(from.z)?);
    words.next().is_none().then_some(pos)
}

/// `ServerCommands.createServerCommands`, but for the menu tests, of which there are none yet.
fn standard_commands(host: &dyn ServerHost) -> Commands<CommandSource> {
    let commands = Commands::default();
    let block = Command::with_text(
        "copy_block_tag",
        |_| vec!["~ ~ ~".to_owned()],
        |source: &mut CommandSource, text| {
            let pos = block_pos(text, source.caller.position);
            let pos = pos.ok_or_else(|| format!("{text:?} is not a position"))?;
            let tag = source.host.block_entity(&source.caller.level, pos);
            let none = || format!("No block entity at {}, {}, {}", pos.x, pos.y, pos.z);
            tag.map(|tag| source.offer(tag)).ok_or_else(none)
        },
    );
    let entity = Command::with_text(
        "copy_entity_tag",
        |_| ["@s", "@p", "@n"].map(str::to_owned).to_vec(),
        |source: &mut CommandSource, selector| {
            let tag = source.host.entity(&source.caller, selector);
            let none = || format!("{selector:?} is not one entity");
            tag.map(|tag| source.offer(tag)).ok_or_else(none)
        },
    );
    commands.add(Command::new("ldlib2_utils", vec![block, entity]));
    if host.is_singleplayer() {
        let open = |source: &mut CommandSource| source.open_ui(WINDOW_ID);
        commands.add(Command::leaf("ldlib2_ui_editor", open));
    }
    commands
}

/// The server: `CommonProxy`, `CommonListeners`, and every static map they fill. See [the module](self).
pub struct Server {
    host: Rc<dyn ServerHost>,
    /// `AccessorRegistries` — how fields are compared. A mod adds its own.
    pub accessors: AccessorRegistries,
    /// `RPCPacketDistributor` — what a client can call. A mod adds its own.
    pub packets: RpcPackets,
    /// `ServerCommands`.
    pub commands: Commands<CommandSource>,
    menu_tests: LDLRegistry<()>,
    levels: BTreeMap<String, AsyncThreadData>,
}

impl Server {
    /// `new CommonProxy` — with everything of this crate registered.
    pub fn new(host: impl ServerHost + 'static) -> Self {
        Self {
            commands: standard_commands(&host),
            host: Rc::new(host),
            accessors: AccessorRegistries::with_builtins(),
            packets: RpcPackets::default(),
            menu_tests: LDLRegistry::new(id("menu_test")),
            levels: BTreeMap::new(),
        }
    }

    /// The game, for a [`PeriodTask`].
    pub fn host(&self) -> &dyn ServerHost {
        &*self.host
    }

    /// `LDLib2Registries.MENU_TESTS` — a UI to be opened with `/ldlib2_menu_test`. Its id is its name, and the
    /// host's [`open_ui`](ServerHost::open_ui) has to know it. False when it is not for this game, as none is for
    /// one that nobody works on.
    ///
    /// # Errors
    ///
    /// When the name is taken.
    pub fn add_menu_test(&mut self, test: LDLRegister) -> Result<bool, RegistryError> {
        let is_added =
            self.host.is_developing() && self.menu_tests.auto_register(&*self.host, test, ())?;
        if is_added {
            let open = |name: &str| {
                let id = id(name);
                Command::leaf(name, move |source: &mut CommandSource| source.open_ui(&id))
            };
            let tests = self.menu_tests.names().map(open).collect();
            self.commands.add(Command::new("ldlib2_menu_test", tests));
        }
        Ok(is_added)
    }

    // ---- the game's events ----

    /// Every tick — does what the [periods](crate::async) that ended have for this thread, and begins the next.
    pub fn tick(&mut self) {
        self.levels.values_mut().for_each(AsyncThreadData::begin);
        let levels = self.levels.iter_mut();
        let ended = levels.map(|(level, data)| (level.clone(), data.take_ended()));
        for (level, tasks) in ended.collect::<Vec<_>>() {
            self.run_tasks(&level, tasks);
        }
    }

    /// `runOnServer`.
    pub(crate) fn run_tasks(&mut self, level: &str, tasks: Vec<Box<dyn PeriodTask>>) {
        for task in tasks {
            contained(|| task.run(self, level));
        }
    }

    /// `AsyncThreadData.getOrCreate`.
    pub fn level(&mut self, level: &str) -> &mut AsyncThreadData {
        let create = || AsyncThreadData::new(level);
        self.levels.entry(level.to_owned()).or_insert_with(create)
    }

    /// `onWorldUnLoad` — ends what runs next to the level, and does what that still has for this thread. Call it
    /// before the level is saved. False when nothing ran there.
    pub fn unload_level(&mut self, level: &str) -> bool {
        let Some(mut data) = self.levels.remove(level) else {
            return false;
        };
        self.run_tasks(level, data.take_ended());
        true
    }

    /// `onServerStopping` — [`unload_level`](Self::unload_level), for all of them.
    pub fn close(&mut self) {
        for level in self.levels.keys().cloned().collect::<Vec<_>>() {
            self.unload_level(&level);
        }
    }

    fn source(&self, caller: Caller) -> CommandSource {
        let host = Rc::clone(&self.host);
        CommandSource { host, caller }
    }

    /// Runs a line that somebody typed, without the slash. What it says may be nothing.
    ///
    /// # Errors
    ///
    /// When there is no such command, or it did not work.
    pub fn run(&self, caller: Caller, line: &str) -> Result<String, CommandError> {
        self.commands.run(&mut self.source(caller), line)
    }

    /// What the last word of a line could be.
    pub fn suggest(&self, caller: Caller, line: &str) -> Vec<String> {
        self.commands.suggest(&self.source(caller), line)
    }
}

/// A game to try things with, for the tests of this package.
#[cfg(test)]
pub(crate) mod fixture {
    use std::cell::{Cell, RefCell};

    use serde_json::json;

    use super::*;

    /// A game with one chest, at 1, 2, 3 of the `overworld`, and one UI, `ldlib2:lamp`. A clone is the same one.
    #[derive(Clone, Default)]
    pub struct TestServerHost {
        pub is_developing: bool,
        pub is_singleplayer: bool,
        pub has_chat: Rc<Cell<bool>>,
        pub offered: Rc<RefCell<Vec<String>>>,
        pub opened: Rc<RefCell<Vec<(Uuid, String)>>>,
        pub changed: Rc<RefCell<Vec<(String, BlockPos)>>>,
    }

    impl Platform for TestServerHost {
        fn is_developing(&self) -> bool {
            self.is_developing
        }

        fn is_mod_loaded(&self, mod_id: &str) -> bool {
            mod_id == "lamps"
        }
    }

    impl ServerHost for TestServerHost {
        fn is_singleplayer(&self) -> bool {
            self.is_singleplayer
        }

        fn open_ui(&self, player: Uuid, id: &str) -> bool {
            let is_known = [WINDOW_ID, "ldlib2:lamp"].contains(&id);
            if is_known {
                self.opened.borrow_mut().push((player, id.to_owned()));
            }
            is_known
        }

        fn block_entity(&self, level: &str, pos: BlockPos) -> Option<CompoundTag> {
            let is_chest = (level, pos) == ("overworld", BlockPos::new(1, 2, 3));
            is_chest.then(|| CompoundTag::from_iter([("Items".to_owned(), json!([1]))]))
        }

        fn entity(&self, caller: &Caller, selector: &str) -> Option<CompoundTag> {
            let player = caller.player.filter(|_| selector == "@s")?;
            Some(CompoundTag::from_iter([("UUID".to_owned(), json!(player))]))
        }

        fn offer_text(&self, _: &Caller, text: &str) -> bool {
            if self.has_chat.get() {
                self.offered.borrow_mut().push(text.to_owned());
            }
            self.has_chat.get()
        }

        fn set_changed(&self, level: &str, pos: BlockPos) {
            self.changed.borrow_mut().push((level.to_owned(), pos));
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    use super::fixture::TestServerHost;
    use super::*;
    use crate::r#async::Period;
    use crate::syncdata::{RpcSender, TypeDesc};

    const STEVE: Uuid = Uuid::from_u128(7);

    /// Somebody at 1.5, 2, 3.9 of the overworld.
    fn steve() -> Caller {
        Caller {
            player: Some(STEVE),
            level: "overworld".to_owned(),
            position: DVec3::new(1.5, 2.0, 3.9),
        }
    }

    fn console() -> Caller {
        Caller {
            player: None,
            ..steve()
        }
    }

    fn failed(why: &str) -> Result<String, CommandError> {
        Err(CommandError::Failed(why.to_owned()))
    }

    fn unknown(rest: &str) -> Result<String, CommandError> {
        Err(CommandError::Unknown(rest.to_owned()))
    }

    #[test]
    fn a_game_that_answers_nothing_has_a_server_all_the_same() {
        struct Bare;
        impl Platform for Bare {}
        impl ServerHost for Bare {}
        let mut server = Server::new(Bare);
        assert!(!server.host().is_developing() && !server.host().is_mod_loaded("jei"));
        assert_eq!(server.commands.names(), ["ldlib2_utils"]);
        let said = server.run(steve(), "ldlib2_utils copy_block_tag 1 2 3");
        assert_eq!(said, failed("No block entity at 1, 2, 3"));
        let said = server.run(steve(), "ldlib2_utils copy_entity_tag @s");
        assert_eq!(said, failed("\"@s\" is not one entity"));
        server.tick();
        assert!(!server.unload_level("overworld"));
        server.close();
    }

    #[test]
    fn a_tag_is_copied_by_who_can_and_shown_to_who_cannot() {
        let host = TestServerHost::default();
        let server = Server::new(host.clone());
        let text = r#"{"Items":[1]}"#;
        for line in ["1 2 3", "~ ~ ~", " ~-0.5  ~0 3", "~.4 2 ~-.9"] {
            let line = format!("ldlib2_utils copy_block_tag {line}");
            assert_eq!(server.run(console(), &line), Ok(text.to_owned()), "{line}");
        }
        host.has_chat.set(true);
        let said = server.run(steve(), "ldlib2_utils copy_block_tag 1 2 3");
        assert_eq!(
            (said, &**host.offered.borrow()),
            (Ok(String::new()), &[text.to_owned()][..])
        );
        server
            .run(steve(), "ldlib2_utils copy_entity_tag @s")
            .unwrap();
        assert!(host.offered.borrow()[1].contains(&STEVE.to_string()));
        let said = server.run(console(), "ldlib2_utils copy_entity_tag @s");
        assert_eq!(said, failed("\"@s\" is not one entity"));
    }

    #[test]
    fn a_position_is_three_numbers_and_nothing_else() {
        let from = DVec3::new(-0.5, 64.0, 0.0);
        assert_eq!(block_pos("~ ~1 -7", from), Some(BlockPos::new(-1, 65, -7)));
        for text in [
            "",
            "1 2",
            "1 2 3 4",
            "1.5 2 3",
            "~x 2 3",
            "~nan 2 3",
            "~inf 2 3",
            "^ ^ ^",
            "99999999999 0 0",
        ] {
            assert_eq!(block_pos(text, from), None, "{text:?}");
        }
    }

    #[test]
    fn the_editor_opens_where_somebody_plays_alone() {
        let alone = TestServerHost {
            is_singleplayer: true,
            ..TestServerHost::default()
        };
        let server = Server::new(alone.clone());
        assert_eq!(server.run(steve(), "ldlib2_ui_editor"), Ok(String::new()));
        assert_eq!(*alone.opened.borrow(), [(STEVE, WINDOW_ID.to_owned())]);
        let said = server.run(console(), "ldlib2_ui_editor");
        assert_eq!(said, failed("Only a player can open a UI"));
        let server = Server::new(TestServerHost::default());
        let line = "ldlib2_ui_editor";
        assert_eq!(server.run(steve(), line), unknown(line));
    }

    #[test]
    fn a_menu_test_is_registered_through_the_platform_and_opened_by_its_name() {
        let host = TestServerHost {
            is_developing: true,
            ..TestServerHost::default()
        };
        let mut server = Server::new(host.clone());
        assert_eq!(
            server.run(steve(), "ldlib2_menu_test"),
            unknown("ldlib2_menu_test")
        );
        let test = |name: &str, mod_id: &str, priority| LDLRegister {
            mod_id: mod_id.to_owned(),
            priority,
            ..LDLRegister::new(name)
        };
        assert_eq!(server.add_menu_test(test("gone", "", 0)), Ok(true));
        assert_eq!(server.add_menu_test(test("lamp", "lamps", 1)), Ok(true));
        assert_eq!(server.add_menu_test(test("other", "jei", 2)), Ok(false));
        let taken = RegistryError::Taken("ldlib2:menu_test".to_owned(), "lamp".to_owned());
        assert_eq!(server.add_menu_test(test("lamp", "", 0)), Err(taken));

        assert_eq!(
            server.suggest(steve(), "ldlib2_menu_test "),
            ["lamp", "gone"]
        );
        assert_eq!(
            server.suggest(steve(), "ldlib2_utils copy_block_tag "),
            ["~ ~ ~"]
        );
        assert_eq!(
            server.run(steve(), "ldlib2_menu_test lamp"),
            Ok(String::new())
        );
        assert_eq!(*host.opened.borrow(), [(STEVE, "ldlib2:lamp".to_owned())]);
        let said = server.run(steve(), "ldlib2_menu_test gone");
        assert_eq!(said, failed("No UI \"ldlib2:gone\""));
        assert_eq!(
            server.run(steve(), "ldlib2_menu_test other"),
            unknown("other")
        );

        let mut server = Server::new(TestServerHost::default());
        assert_eq!(server.add_menu_test(test("lamp", "", 0)), Ok(false));
        assert_eq!(server.commands.names(), ["ldlib2_utils"]);
    }

    #[test]
    fn a_mod_adds_a_command_an_accessor_and_a_packet() {
        let mut server = Server::new(TestServerHost::default());
        let greet = |source: &mut CommandSource| Ok(format!("hello {}", source.caller.level));
        server.commands.add(Command::leaf("greet", greet));
        assert_eq!(
            server.run(steve(), "greet"),
            Ok("hello overworld".to_owned())
        );

        let stacks = TypeDesc::List(Box::new(TypeDesc::Named("ItemStack")));
        assert!(server.accessors.find(&stacks).is_some());
        assert!(server.packets.register("greet", 0, |_, _| {}));
        // Nobody is there to be sent it, and it is still a call.
        let bytes = server.packets.call("greet", &[]).unwrap();
        let sender = RpcSender::Client { player: STEVE };
        assert_eq!(server.packets.receive(sender, &bytes), Ok(()));
    }

    #[test]
    fn a_server_nobody_plays_on_ticks_and_what_ran_next_to_a_level_ends_with_it() {
        let host = TestServerHost::default();
        let mut server = Server::new(host.clone());
        server.tick();
        let logic = Arc::new(|period: &mut Period| period.defer_set_changed(BlockPos::ZERO));
        let alive = Arc::downgrade(&logic);
        server.level("overworld").add(logic).unwrap();
        // Long enough for any machine.
        let end = Instant::now() + Duration::from_secs(20);
        while host.changed.borrow().is_empty() && Instant::now() < end {
            server.tick();
            std::thread::sleep(Duration::from_millis(1));
        }
        let changed = ("overworld".to_owned(), BlockPos::ZERO);
        assert_eq!(host.changed.borrow().first(), Some(&changed));

        assert!(server.unload_level("overworld") && !server.unload_level("overworld"));
        while alive.strong_count() > 0 && Instant::now() < end {
            std::thread::sleep(Duration::from_millis(1));
        }
        assert_eq!(alive.strong_count(), 0, "the thread is gone");
        let count = host.changed.borrow().len();
        server.tick();
        assert_eq!(host.changed.borrow().len(), count);
        server.level("nether");
        server.close();
        assert!(!server.unload_level("nether"));
    }

    #[test]
    fn the_folder_for_assets_is_made_once() {
        let game = std::env::temp_dir().join(format!("ldlib2-core-{}", Uuid::new_v4()));
        let mounts = AssetMounts::new(&game);
        let folder = assets_dir(&mounts).unwrap();
        assert!(folder.join("ldlib2").is_dir());
        assert_eq!(mounts.directory_of("ldlib2"), Some(folder.join("ldlib2")));
        assert_eq!(assets_dir(&mounts).unwrap(), folder);
        fs::remove_dir_all(&game).unwrap();
        assert_eq!(id("lamp"), "ldlib2:lamp");
    }
}
