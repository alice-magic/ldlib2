//! `com.lowdragmc.lowdraglib2.gui.sync` — one UI on two sides, and what goes between them.
//!
//! The server and a client each build the same tree, from the same code. A [`SyncValue`] in it is a value that
//! one side sends whenever it changed, and an [`RpcEvent`] is a function that one side has the other call. Every
//! [`ModularUI`](crate::gui::ui::widget::ModularUI) has a [`UISyncManager`], which knows all of either, and an
//! element that enters or leaves the UI takes its own along.
//!
//! | Java | Here |
//! |---|---|
//! | `SyncValue` | [`value`] |
//! | `UISyncManager` | [`manager`], which says how a value is named on the wire |
//! | `IUISyncManagerHolder` | [`holder`] |
//! | `bindings/` | [`binding`] |
//! | `bindings/impl/` | [`binding_impl`] |
//! | `rpc/` | [`rpc`] |
//! | the part of `UIElement` between `addSyncValue` and `sendEvent`, and `serverTick` | [`element`] |
//!
//! # What the host does
//!
//! 1. Builds the UI on both sides, and calls [`UISyncManager::connect`] with a closure that sends a
//!    [`UiPacket`](crate::networking::UiPacket). Until then nothing is sent. That is Java's UI without a player.
//! 2. Lets the server [write the opening snapshot](UISyncManagerHolder::write_initial_data) into the packet that
//!    opens the screen, and the client read it.
//! 3. Ticks: [`ModularUI::tick`](crate::gui::ui::widget::ModularUI::tick) on the client,
//!    [`ModularUI::tick_server`](crate::gui::ui::widget::ModularUI::tick_server) on the server.
//! 4. Gives a packet that arrives to [`UiPacket::execute`](crate::networking::UiPacket::execute), with the UI
//!    that the player has open.
//!
//! For a UI that a player opens on a server, [`LDMenuTypes`](crate::gui::factory::LDMenuTypes) builds both and has the
//! snapshot in the packet, and a [menu](crate::gui::holder) is what is ticked and given the packets.
//!
//! # No registry
//!
//! `ByteBufUtil.writeCustomData(buf, registryAccess())` hands every codec the registries of the world, to turn an
//! item into a number and back. Nothing takes its place. What goes over this wire is a [`serde_json::Value`],
//! and a thing from a registry is in one by its id, as text: that is what an
//! [`ItemStack`](crate::utils::data::ItemStack) is in this crate, on the wire or not. An id that the other side does
//! not have arrives all the same, and whoever looks it up finds out. It costs some bytes. A value that does need
//! the world to be read has it in the closures it is bound to.
//!
//! # What does not throw
//!
//! Java logs what is wrong with a packet and goes on. This crate has no log, so what would be in it is
//! returned, as [`SyncError`]s, and going on is the same.

pub mod binding;
pub mod binding_impl;
pub mod element;
pub mod holder;
pub mod manager;
pub mod rpc;
pub mod value;

pub use binding::{DataProvider, DataSource, SyncStrategy, bind, bind_data_source, unbind};
pub use binding_impl::{DataBindingBuilder, ScrollDataSource, SimpleBinding, SupplierDataSource};
pub use holder::UISyncManagerHolder;
pub use manager::{SyncError, UISyncManager};
pub use rpc::{RpcEmitter, RpcEvent};
pub use value::{SyncData, SyncValue, WeakSyncValue};
