//! `com.lowdragmc.lowdraglib2.gui.factory` — what opens a menu: a block, an item somebody holds, or a name.
//!
//! # A menu type is a value
//!
//! `MenuType` is a name in a registry of the game, and a function that makes a menu of what is in the packet that
//! opens it. The three of the library read something each, look up who makes a UI for it, and then all do the same.
//! So a [`MenuType`] is that one function, from what was read to a [`ContainerUIHolder`], and [`LDMenuTypes`] does the
//! rest. A trait would have one method, and one implementation that is a closure.
//!
//! [`LDMenuTypes`] is four [`LDLRegistry`]s: the types, and who makes the UIs. In Java the class of a block or an item
//! implements `BlockUI` or `HeldItemUI`, and `instanceof` finds out. A block is an id here, and what it says is
//! registered under it. A name is taken once in any of them, and a host that is done freezes them.
//!
//! Each side has one, with the same in it. The host keeps it next to its [`Server`](crate::core::Server) or
//! [`Client`](crate::client::Client).
//!
//! # The way of a menu
//!
//! | | Server | Client |
//! |---|---|---|
//! | 1 | [`block_ui`](LDMenuTypes::block_ui), [`held_item_ui`](LDMenuTypes::held_item_ui) or [`player_ui`](LDMenuTypes::player_ui) finds a [`MenuProvider`] | |
//! | 2 | [`open`](LDMenuTypes::open) makes the menu, tells [who listens](LDMenuTypes::on_create), and writes an [`OpenMenu`] | |
//! | 3 | the host connects and sends it | [`read`](LDMenuTypes::read) makes the same menu, tells who listens, and reads the values |
//!
//! [`holder`](super::holder) has what comes after.
//!
//! # What the three read
//!
//! | Java | Read from the [player](MenuPlayer) | In the packet | Valid as long as |
//! |---|---|---|---|
//! | `BlockUIMenuType` | the block at a position | both | the block has the same id |
//! | `HeldItemUIMenuType` | the item in a hand | both | the hand has the same stack |
//! | `PlayerUIMenuType` | nothing | the name | always |
//!
//! None of them asks how far away the block is, and neither does the Java. A [`BlockUI`] that minds does.
//!
//! # `LDMenuTypes.init`
//!
//! Registers the three, as [`LDMenuTypes::new`] does, and the [UI editor](crate::gui::editor) as
//! [`WINDOW_ID`](crate::gui::editor::WINDOW_ID). The editor is an
//! [`EditorWindow`](crate::editor::ui::window::EditorWindow) on a client, which takes an `EditorHost`, and an empty
//! element on a server, so the host registers it in [`LDMenuTypes::players`]. The types for KubeJS are that mod's.
//!
//! # What was dropped
//!
//! - `createUIHolder`, there to have a subclass of the holder. What it would have in it a [`BlockUI`] can keep itself.
//! - `unregister`, which is [`LDLRegistry::remove`].
//!
//! # Deviations
//!
//! - A packet for which there is no UI is an error and not an exception. For a name that is not registered Java
//!   fails with a null pointer.
//! - Registering a player's UI twice is an error, as for the others. In Java the second is taken.
//! - What an item's UI does to the item goes through [`HeldItemUIHolder::set_stack`]. In Java the holder has the very
//!   object that is in the hand, so what is done to one is done to the other. A stack is a value here, and one that
//!   is changed elsewhere is another, which closes the menu.
//! - An item that was used up closes its UI. In Java an empty stack still matches itself.

use std::cell::RefCell;
use std::fmt;
use std::rc::Rc;

use serde::de::DeserializeOwned;
use serde_json::Value;

use super::holder::{ContainerUIHolder, Hand, MenuPlayer, ModularUIContainerMenu};
use super::sync::value::Hooks;
use super::sync::{SyncError, UISyncManagerHolder};
use super::ui::elements::stacks::some_item;
use super::ui::widget::UI;
use crate::registry::{LDLRegister, LDLRegistry};
use crate::syncdata::{Reader, Subscription, Writer, encode};
use crate::utils::data::{BlockPos, BlockState, ItemStack};

/// `LDMenuTypes.BLOCK_UI`.
pub const BLOCK_UI: &str = "ldlib2:block_ui";
/// `LDMenuTypes.HELD_ITEM_UI`.
pub const HELD_ITEM_UI: &str = "ldlib2:held_item_ui";
/// `LDMenuTypes.PLAYER_UI`.
pub const PLAYER_UI: &str = "ldlib2:player_ui";

/// `Util.makeDescriptionId` — `block.minecraft.stone`.
fn description_id(kind: &str, id: &str) -> String {
    let (namespace, path) = id.split_once(':').unwrap_or(("minecraft", id));
    format!("{kind}.{namespace}.{}", path.replace('/', "."))
}

// ---- blocks ----

/// `BlockUIMenuType.BlockUI` — a block that has a UI. A closure that makes one is one.
pub trait BlockUI {
    /// `createUI`.
    fn create_ui(&self, holder: &BlockUIHolder) -> UI;

    /// `stillValid` — whether the same block is still there.
    fn is_still_valid(&self, holder: &BlockUIHolder) -> bool {
        let now = holder.player.block_state(holder.pos);
        now.is_some_and(|now| now.name == holder.block_state.name)
    }

    /// `getUIDisplayName`, as a translation key.
    fn title(&self, holder: &BlockUIHolder) -> String {
        description_id("block", &holder.block_state.name)
    }
}

impl<F: Fn(&BlockUIHolder) -> UI> BlockUI for F {
    fn create_ui(&self, holder: &BlockUIHolder) -> UI {
        self(holder)
    }
}

/// `BlockUIMenuType.BlockUIHolder` — a block somebody has the UI of.
pub struct BlockUIHolder {
    ui: Rc<dyn BlockUI>,
    /// `player`.
    pub player: Rc<dyn MenuPlayer>,
    /// `pos`.
    pub pos: BlockPos,
    /// `blockState`, as it was when the UI was opened.
    pub block_state: BlockState,
}

impl ContainerUIHolder for BlockUIHolder {
    fn create_ui(&self, _: &Rc<dyn MenuPlayer>) -> UI {
        self.ui.create_ui(self)
    }

    fn is_still_valid(&self, _: &dyn MenuPlayer) -> bool {
        self.ui.is_still_valid(self)
    }
}

// ---- items ----

/// `HeldItemUIMenuType.HeldItemUI` — an item that has a UI. A closure that makes one is one.
pub trait HeldItemUI {
    /// `createUI`.
    fn create_ui(&self, holder: &HeldItemUIHolder) -> UI;

    /// `stillValid` — whether the same stack is still in the hand.
    fn is_still_valid(&self, holder: &HeldItemUIHolder) -> bool {
        holder.is_held()
    }

    /// `getUIDisplayName`, as a translation key.
    fn title(&self, holder: &HeldItemUIHolder) -> String {
        description_id("item", &holder.stack().id)
    }
}

impl<F: Fn(&HeldItemUIHolder) -> UI> HeldItemUI for F {
    fn create_ui(&self, holder: &HeldItemUIHolder) -> UI {
        self(holder)
    }
}

/// `HeldItemUIMenuType.HeldItemUIHolder` — an item somebody has the UI of. A clone is about the same one, for what is
/// in the UI to keep.
#[derive(Clone)]
pub struct HeldItemUIHolder {
    ui: Rc<dyn HeldItemUI>,
    /// `player`.
    pub player: Rc<dyn MenuPlayer>,
    /// `hand`.
    pub hand: Hand,
    stack: Rc<RefCell<ItemStack>>,
}

impl HeldItemUIHolder {
    /// `itemStack`.
    pub fn stack(&self) -> ItemStack {
        self.stack.borrow().clone()
    }

    /// Whether that is what is in the hand.
    fn is_held(&self) -> bool {
        self.player.held_item(self.hand).as_ref() == Some(&*self.stack.borrow())
    }

    /// Changes the item in the hand, as a UI does that sets something of it, and is about what it is then. With a
    /// count of 0 it is used up. False, with nothing changed, when it is no longer there.
    pub fn set_stack(&self, stack: ItemStack) -> bool {
        // Or what the player has put there meanwhile would be gone.
        let left = some_item(Some(stack.clone()));
        let is_set = self.is_held() && self.player.set_held_item(self.hand, left);
        if is_set {
            self.stack.replace(stack);
        }
        is_set
    }
}

impl ContainerUIHolder for HeldItemUIHolder {
    fn create_ui(&self, _: &Rc<dyn MenuPlayer>) -> UI {
        self.ui.create_ui(self)
    }

    fn is_still_valid(&self, _: &dyn MenuPlayer) -> bool {
        self.ui.is_still_valid(self)
    }
}

// ---- names ----

/// `Function<Player, PlayerUIHolder>` — makes what a menu is about, each time it is opened. `None` when that player
/// is not to have it.
pub type PlayerUI = Rc<dyn Fn(&Rc<dyn MenuPlayer>) -> Option<Rc<dyn ContainerUIHolder>>>;

// ---- menu types ----

type ReadHolder =
    dyn Fn(&LDMenuTypes, &Rc<dyn MenuPlayer>, Value) -> Option<Rc<dyn ContainerUIHolder>>;

/// `MenuType` — what a menu is about, from what [`MenuProvider::data`] had in it on the server. See
/// [the module](self).
#[derive(Clone)]
pub struct MenuType(Rc<ReadHolder>);

impl MenuType {
    /// `IMenuTypeExtension.create`. `read` gives `None` when there is no UI for it.
    pub fn new(
        read: impl Fn(&LDMenuTypes, &Rc<dyn MenuPlayer>, Value) -> Option<Rc<dyn ContainerUIHolder>>
        + 'static,
    ) -> Self {
        Self(Rc::new(read))
    }
}

/// `MenuProvider` — a menu that can be [opened](LDMenuTypes::open).
#[derive(Clone)]
pub struct MenuProvider {
    /// The name of its [`MenuType`].
    pub menu_type: String,
    /// `getDisplayName`, as a translation key.
    pub title: String,
    /// `writeClientSideData` — what a client has to know to come to the same.
    pub data: Value,
    /// What it is about, on this side.
    pub holder: Rc<dyn ContainerUIHolder>,
}

/// `ClientboundOpenScreenPacket`, and what NeoForge sends with it — for the host to send.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OpenMenu {
    /// `containerId`.
    pub container_id: i32,
    /// The name of its [`MenuType`].
    pub menu_type: String,
    /// `title`, as a translation key.
    pub title: String,
    /// `extraData`: what [`MenuProvider::data`] is, and every value of the UI.
    pub data: Vec<u8>,
}

/// Why there is no menu, for which Java throws.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MenuError {
    /// Nothing has registered this menu type.
    UnknownType(String),
    /// The packet for a menu of this type cannot be read.
    Malformed(String),
    /// `No held item ui found` — there is no UI for what the packet for a menu of this type says.
    NoUI(String),
}

impl fmt::Display for MenuError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnknownType(menu) => write!(f, "no menu type {menu:?}"),
            Self::Malformed(menu) => write!(f, "the packet for a {menu:?} cannot be read"),
            Self::NoUI(menu) => write!(f, "no UI found for a {menu:?}"),
        }
    }
}

impl std::error::Error for MenuError {}

fn parse<T: DeserializeOwned>(data: Value) -> Option<T> {
    serde_json::from_value(data).ok()
}

/// `LDMenuTypes`, and the maps of the three. See [the module](self).
pub struct LDMenuTypes {
    /// `MENUS`. A mod adds its own.
    pub types: LDLRegistry<MenuType>,
    /// `instanceof BlockUI`, by the id of the block.
    pub blocks: LDLRegistry<Rc<dyn BlockUI>>,
    /// `instanceof HeldItemUI`, by the id of the item.
    pub items: LDLRegistry<Rc<dyn HeldItemUI>>,
    /// `UI_HOLDERS`, by any id.
    pub players: LDLRegistry<PlayerUI>,
    created: Hooks<ModularUIContainerMenu>,
}

impl Default for LDMenuTypes {
    fn default() -> Self {
        Self::new()
    }
}

impl LDMenuTypes {
    /// The three menu types, and no UI.
    pub fn new() -> Self {
        let mut types = LDLRegistry::new("minecraft:menu");
        let block = MenuType::new(|own, player, data| {
            let (pos, block_state) = parse(data)?;
            Some(Rc::new(own.block_holder(player, pos, block_state)?))
        });
        let item = MenuType::new(|own, player, data| {
            let (hand, stack) = parse(data)?;
            Some(Rc::new(own.item_holder(player, hand, stack)?))
        });
        let player = MenuType::new(|own, player, id| own.players.get(id.as_str()?)?(player));
        for (name, menu) in [(BLOCK_UI, block), (HELD_ITEM_UI, item), (PLAYER_UI, player)] {
            let is_new = types.register(LDLRegister::new(name), menu).is_ok();
            debug_assert!(is_new, "{name}");
        }
        Self {
            types,
            blocks: LDLRegistry::new("ldlib2:block_ui"),
            items: LDLRegistry::new("ldlib2:held_item_ui"),
            players: LDLRegistry::new("ldlib2:player_ui"),
            created: Hooks::default(),
        }
    }

    /// `ContainerMenuEvent.Create` — called with every menu that is made here, before its values are written or read.
    /// What a listener adds to the UI is synced like the rest of it, if one on the other side adds the same.
    pub fn on_create(&self, listener: impl Fn(&ModularUIContainerMenu) + 'static) -> Subscription {
        self.created.add(listener)
    }

    // ---- what there is to open ----

    fn block_holder(
        &self,
        player: &Rc<dyn MenuPlayer>,
        pos: BlockPos,
        block_state: BlockState,
    ) -> Option<BlockUIHolder> {
        let ui = Rc::clone(self.blocks.get(&block_state.name)?);
        let player = Rc::clone(player);
        Some(BlockUIHolder {
            ui,
            player,
            pos,
            block_state,
        })
    }

    fn item_holder(
        &self,
        player: &Rc<dyn MenuPlayer>,
        hand: Hand,
        stack: ItemStack,
    ) -> Option<HeldItemUIHolder> {
        let ui = Rc::clone(self.items.get(&stack.id)?);
        let player = Rc::clone(player);
        Some(HeldItemUIHolder {
            ui,
            player,
            hand,
            stack: Rc::new(RefCell::new(stack)),
        })
    }

    /// `BlockUIMenuType.openUI` — the UI of the block at `pos`. `None` when it has none, or is not loaded.
    pub fn block_ui(&self, player: &Rc<dyn MenuPlayer>, pos: BlockPos) -> Option<MenuProvider> {
        let holder = self.block_holder(player, pos, player.block_state(pos)?)?;
        Some(MenuProvider {
            menu_type: BLOCK_UI.to_owned(),
            title: holder.ui.title(&holder),
            data: encode(&(pos, &holder.block_state)),
            holder: Rc::new(holder),
        })
    }

    /// `HeldItemUIMenuType.openUI` — the UI of the item in that hand. `None` when it has none, or the hand is empty.
    pub fn held_item_ui(&self, player: &Rc<dyn MenuPlayer>, hand: Hand) -> Option<MenuProvider> {
        let holder = self.item_holder(player, hand, player.held_item(hand)?)?;
        Some(MenuProvider {
            menu_type: HELD_ITEM_UI.to_owned(),
            title: holder.ui.title(&holder),
            data: encode(&(hand, holder.stack())),
            holder: Rc::new(holder),
        })
    }

    /// `PlayerUIMenuType.openUI` — the UI of that name, which is what
    /// [`ServerHost::open_ui`](crate::core::ServerHost::open_ui) asks for. `None` when there is none for that player.
    pub fn player_ui(&self, player: &Rc<dyn MenuPlayer>, id: &str) -> Option<MenuProvider> {
        Some(MenuProvider {
            menu_type: PLAYER_UI.to_owned(),
            // `toLanguageKey`.
            title: id.replacen(':', ".", 1),
            data: Value::from(id),
            holder: self.players.get(id)?(player)?,
        })
    }

    // ---- opening it ----

    fn create(
        &self,
        player: &Rc<dyn MenuPlayer>,
        holder: Rc<dyn ContainerUIHolder>,
        container_id: i32,
    ) -> ModularUIContainerMenu {
        let menu = ModularUIContainerMenu::new(container_id, player, holder);
        self.created.call(&menu);
        menu
    }

    /// `ServerPlayer.openMenu` — the menu, for the host to keep, and what the client has to be sent. `container_id` is
    /// `nextContainerCounter`: the last menu of that player had another.
    ///
    /// # Errors
    ///
    /// When there is no such menu type, for then the client could not read it either.
    pub fn open(
        &self,
        player: &Rc<dyn MenuPlayer>,
        provider: MenuProvider,
        container_id: i32,
    ) -> Result<(ModularUIContainerMenu, OpenMenu), MenuError> {
        if self.types.get(&provider.menu_type).is_none() {
            return Err(MenuError::UnknownType(provider.menu_type));
        }
        let menu = self.create(player, provider.holder, container_id);
        let mut writer = Writer::new();
        writer.write_value(&provider.data);
        menu.write_initial_data(&mut writer);
        let packet = OpenMenu {
            container_id,
            menu_type: provider.menu_type,
            title: provider.title,
            data: writer.into_bytes(),
        };
        Ok((menu, packet))
    }

    /// `MenuType.create` — the client's half of what [`open`](Self::open) made, and what of its values could not be
    /// used.
    ///
    /// # Errors
    ///
    /// When there is no menu.
    pub fn read(
        &self,
        player: &Rc<dyn MenuPlayer>,
        packet: &OpenMenu,
    ) -> Result<(ModularUIContainerMenu, Vec<SyncError>), MenuError> {
        let menu_type = || packet.menu_type.clone();
        let known = self.types.get(&packet.menu_type);
        let known = known.ok_or_else(|| MenuError::UnknownType(menu_type()))?;
        let mut reader = Reader::new(&packet.data);
        let data = reader.read_value();
        if reader.has_failed() {
            return Err(MenuError::Malformed(menu_type()));
        }
        let holder = known.0(self, player, data);
        let holder = holder.ok_or_else(|| MenuError::NoUI(menu_type()))?;
        let menu = self.create(player, holder, packet.container_id);
        let mut errors = menu.read_initial_data(&mut reader);
        if !reader.has_failed() && reader.remaining() > 0 {
            errors.push(SyncError::Malformed);
        }
        Ok((menu, errors))
    }
}

#[cfg(test)]
mod tests;
