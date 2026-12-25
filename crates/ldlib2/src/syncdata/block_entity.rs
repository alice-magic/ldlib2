//! `com.lowdragmc.lowdraglib2.syncdata.holder.blockentity` — a block in the world with managed fields.
//!
//! Java has five interfaces here, to be put on a `BlockEntity` in one combination or another. They add
//! no logic of their own, only what the holders in [`holder`](crate::syncdata::holder) ask for, taken
//! from the block entity: where it is, which level it is in, and how to say that it changed. There is
//! no block entity in this crate, so whoever has one hands those over, with the state that is to be
//! synced. The result is a [`BlockEntityHolder`], which is all five:
//!
//! | Java | Here |
//! |---|---|
//! | `IBlockEntityManagedHolder` | [`BlockEntityHolder::tracking_pos`]. The level is only needed to send |
//! | `IBlockEntityManaged` | `set_changed` for `notifyPersistence`, and `render_update` for `scheduleRenderUpdate`, which `@RequireRerender` calls |
//! | `ISyncBlockEntity` `IRPCBlockEntity` | [`SyncHolder`] and [`RpcManagedHolder`]. The position and the type that their packets begin with are the caller's to write |
//! | `ISyncPersistRPCBlockEntity` | [`ManagedHolder`]. `useAsyncThread` and `isAsyncValid` are gone, for it is [not on another thread](crate::async) |
//!
//! A block entity that also sends or saves something that is not a field implements the traits itself,
//! as `writeCustomSyncData` is overridden in Java, and can still have one of these to do the rest.

use glam::IVec3;
use std::cell::RefCell;
use std::rc::Rc;

use crate::syncdata::field::FieldHolder;
use crate::syncdata::holder::{
    ChunkPos, ManagedHolder, PersistManagedHolder, RpcManagedHolder, SyncHolder,
};
use crate::syncdata::storage::{FieldManagedStorage, ManagedStorage};

/// `ISyncPersistRPCBlockEntity` — the state of a block, and what it takes to sync, save and call it.
pub struct BlockEntityHolder<S> {
    state: Rc<RefCell<S>>,
    storage: Rc<FieldManagedStorage>,
    pos: IVec3,
}

impl<S: 'static> BlockEntityHolder<S> {
    /// The block at `pos`.
    ///
    /// `set_changed` is `BlockEntity.setChanged`: something is not in the save as it is now.
    /// `render_update` is `scheduleRenderUpdate`: a sync changed how the block looks. Neither is called
    /// with the state borrowed.
    pub fn new(
        state: Rc<RefCell<S>>,
        fields: &FieldHolder<S>,
        pos: IVec3,
        set_changed: impl Fn() + 'static,
        render_update: impl Fn() + 'static,
    ) -> Self {
        let storage = FieldManagedStorage::new(fields.create_refs(&state));
        storage.notify_persistence(set_changed);
        // `initBlockEntityManagedFeature`.
        let render_update = Rc::new(render_update);
        for field in storage.sync_fields() {
            if field.flags().rerender {
                let render_update = Rc::clone(&render_update);
                storage.listen(&field, Rc::new(move |_, _, _| render_update()));
            }
        }
        Self {
            state,
            storage: Rc::new(storage),
            pos,
        }
    }

    /// `getSelf`, or what there is of it.
    pub fn state(&self) -> &Rc<RefCell<S>> {
        &self.state
    }

    /// `getSyncStorage`.
    pub fn storage(&self) -> &Rc<FieldManagedStorage> {
        &self.storage
    }

    /// `getBlockPos`.
    pub fn pos(&self) -> IVec3 {
        self.pos
    }

    /// `getTrackingPos` — the chunk whose watchers are sent the updates.
    pub fn tracking_pos(&self) -> ChunkPos {
        (self.pos.x >> 4, self.pos.z >> 4)
    }
}

impl<S> ManagedHolder for BlockEntityHolder<S> {
    fn root_storage(&self) -> Rc<dyn ManagedStorage> {
        Rc::clone(&self.storage) as _
    }
}

impl<S> SyncHolder for BlockEntityHolder<S> {}

impl<S> PersistManagedHolder for BlockEntityHolder<S> {}

impl<S> RpcManagedHolder for BlockEntityHolder<S> {}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::syncdata::accessor::Accessor;
    use crate::syncdata::field::ManagedKey;
    use crate::syncdata::holder::SyncPacketBatch;
    use std::cell::Cell;

    #[derive(Default)]
    struct Lamp {
        level: i32,
        is_on: bool,
    }

    /// How often a block was told to be saved, and to be drawn again.
    type Told = Rc<Cell<(i32, i32)>>;

    fn lamp(pos: IVec3) -> (BlockEntityHolder<Lamp>, Told) {
        type Shared = Rc<RefCell<Lamp>>;
        let mut fields = FieldHolder::new("Lamp");
        let level = ManagedKey::new(
            "level",
            |l: &Shared| l.borrow().level,
            Some(|l: &Shared, v| l.borrow_mut().level = v),
            Accessor::unique(),
        );
        fields.push(Rc::new(level.dest_sync().persisted()));
        let is_on = ManagedKey::new(
            "on",
            |l: &Shared| l.borrow().is_on,
            Some(|l: &Shared, v| l.borrow_mut().is_on = v),
            Accessor::unique(),
        );
        fields.push(Rc::new(is_on.dest_sync().require_rerender()));
        let told = Told::default();
        let (saves, draws) = (Rc::clone(&told), Rc::clone(&told));
        let holder = BlockEntityHolder::new(
            Shared::default(),
            &fields,
            pos,
            move || saves.set((saves.get().0 + 1, saves.get().1)),
            move || draws.set((draws.get().0, draws.get().1 + 1)),
        );
        (holder, told)
    }

    #[test]
    fn a_block_belongs_to_the_chunk_it_is_in() {
        for (pos, chunk) in [
            ((0, 5, 15), (0, 0)),
            ((-1, 5, 16), (-1, 1)),
            ((-16, 0, -17), (-1, -2)),
        ] {
            assert_eq!(lamp(IVec3::from(pos)).0.tracking_pos(), chunk);
        }
    }

    #[test]
    fn a_change_goes_from_the_server_to_the_client_and_into_the_save() {
        let pos = IVec3::new(20, 64, -5);
        let ((server, on_server), (client, on_client)) = (lamp(pos), lamp(pos));
        let mut batch = SyncPacketBatch::new();
        let mut tick = || {
            batch.sync(&server, server.pos(), server.tracking_pos(), false);
            let mut arrived = 0;
            batch.send(
                |chunk| chunk == (1, -1),
                |_, packets| {
                    for (at, update) in packets.concat() {
                        assert_eq!(at, client.pos());
                        assert!(client.handle_sync_packet(&update));
                        arrived += 1;
                    }
                },
            );
            arrived
        };
        assert_eq!(tick(), 0);
        server.state().borrow_mut().level = 3;
        assert_eq!(tick(), 1);
        assert_eq!(client.state().borrow().level, 3);
        assert_eq!(on_server.get(), (1, 0));
        assert_eq!(on_client.get(), (0, 1), "the first sync has all of it");

        server.state().borrow_mut().level = 4;
        assert_eq!(
            (tick(), on_client.get()),
            (1, (0, 1)),
            "a level is not seen"
        );
        server.state().borrow_mut().is_on = true;
        assert_eq!((tick(), on_client.get()), (1, (0, 2)));
        assert_eq!(on_server.get(), (2, 0), "whether it is on is not saved");
        assert!(!server.storage().has_dirty_persisted_fields());

        let mut saved = serde_json::Map::new();
        server.save_managed_persistent_data(&mut saved, false);
        let (loaded, _) = lamp(pos);
        assert!(loaded.load_managed_persistent_data(&saved));
        assert_eq!(loaded.state().borrow().level, 4);
        assert!(!loaded.state().borrow().is_on);
    }
}
