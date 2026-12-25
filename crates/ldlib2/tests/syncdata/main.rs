//! `test/syncdata/` — Java's own tests of the package that keeps an object the same on two sides and in
//! a save, and with them the scenarios of `test/uitest/mp/`, which are about the same package.
//!
//! # How it is split
//!
//! By what is claimed, and not by class. Java has a class per feature it added, and so asks whether a list
//! is noticed when it changes in three of them.
//!
//! | File | Java |
//! |---|---|
//! | [`changes`] | `SyncChangeDetectionTest`, `MarkStrategyTest`: what counts as a change, and when it goes out |
//! | [`storages`] | the containers of the first, with the ones that [`ldlib2::misc`] has |
//! | [`shapes`] | `ManagedCodecTest`, `MapSerializationTest`: what a field looks like on the way, and what comes back |
//! | [`saves`] | `PersistedCustomDataTest`, `SyncTestBlockEntityTest`, `AsyncPersistenceTest` |
//! | [`packets`] | `SyncPacketBatchTest`, `RPCManagedHolderTest` |
//! | [`sides`] | `MPSyncSmokeScenario` and the three `MPBlockEntity…SyncScenario`s, through [`ldlib2::uitest`] |
//! | [`probe`] | `SyncProbeHolder`, the holder that keeps what it sends |
//! | [`machine`] | `SyncTestBlockEntity`, a block with one field of each kind |
//!
//! # What became of the game in it
//!
//! Java runs these inside of a server, and needs one for less than it seems. A `ServerLevel` is asked for its
//! registries, which are not here, and for who watches a chunk, which is an argument here. A block entity is
//! a [`BlockEntityHolder`](ldlib2::syncdata::BlockEntityHolder), and `BlockPos.asLong` is
//! [written out](probe::as_long). What only a fake decides is not asserted: who is sent a call, or whether a
//! block that was removed is gone.
//!
//! Every update in these tests is written to bytes and read again before it is applied. Java does that in
//! some of them.
//!
//! # What is not here
//!
//! | Java | Why, and what it would have caught |
//! |---|---|
//! | `ManagedCodecTest.badReferenceFailsLoudly` | `@ManagedCodec` names a method, and the name can be wrong in seven ways. A key is given the closures, and none of the seven compiles |
//! | `ManagedCodecTest.codecMethodMayResolveAnotherCodec` | a deadlock in the cache of the accessors, of which there is none |
//! | `MarkStrategyTest.builtInStrategiesTakeOnlyContainersSavedTheBaseWay` | a quick comparison of the slots being used for a container that saves more than its slots. There is no such comparison: see [`mark`](ldlib2::syncdata::mark). That the state next to the slots is noticed is one of the cases in [`changes`] |
//! | `MarkStrategyTest.aValueTurningIntoAnotherClassCountsAsChanged` | a mark of one class being given to the comparison of another. A field holds its type and no other |
//! | `SyncPacketBatchTest.serverSendsWhatEachPlayerSupports` | a packet sent to a client that has no channel for it. What clients can take is NeoForge's to know and the host's to ask |
//! | `AsyncThreadDataTest`, both | a logic that runs too often or after it was removed, and one that fails taking the others with it. They are in `async.rs`, as `a_logic_runs_once_per_add_until_it_is_removed_as_often` and `a_task_is_one_per_period_and_a_failing_one_leaves_the_others` |
//! | `SyncBenchmark`, all four | nothing. They measure, assert nothing, and are off unless asked for |
//!
//! `SyncHookScenario` is in the package `test.uitest`, and about `gui.sync`: whether each hook of a
//! `DataBindingBuilder` runs on its side, and whether a value that is only for the server is left out of the
//! first packet, for all that comes after it is misread otherwise. Both are asked where that package is
//! tested, in [`ldlib2::gui::sync`], for it takes a UI and no block.

mod changes;
mod machine;
mod packets;
mod probe;
mod saves;
mod shapes;
mod sides;
mod storages;
