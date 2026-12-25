//! `com.lowdragmc.lowdraglib2.misc` — what holds items and fluids: storages, lists of them, and lists of what
//! could be there.
//!
//! NeoForge has an interface for each, `IItemHandlerModifiable` and `IFluidHandler`, and the package is eleven
//! classes that implement one. They are the traits [`ItemHandler`] and [`FluidHandler`] here. A host asks what a
//! machine has by them, for the game's hoppers and pipes, and implements them for the game's own chests and tanks.
//!
//! | Java | Here |
//! |---|---|
//! | `IFluidHandlerModifiable` | [`FluidHandler`], with the `IFluidHandler` that it extends |
//! | `ItemStackTransfer` | [`ItemStackTransfer`], with the `ItemStackHandler` that it extends |
//! | `FluidStorage` | [`FluidStorage`], with the `FluidTank` that it extends |
//! | `ItemTransferList`, `FluidTransferList` | [`TransferList`], for either |
//! | `CycleItemStackHandler`, `CycleFluidTransfer`, `CycleFluidStorage` | [`Cycle`], for either |
//! | `TagOrCycleItemStackTransfer`, `TagOrCycleFluidTransfer` | the same, with a [`Choice::Tags`] in it |
//! | `PlayerInventoryTransfer` | nothing. It makes a handler of the player's inventory that leaves out the armour. The inventory is the game's, and so is its [`ItemHandler`], which says that it has 36 slots |
//!
//! An [`ItemStack`] and a [`FluidStack`] are plain values, and no stack is `None`, as in
//! [`stacks`](crate::gui::ui::elements::stacks). So nothing is copied for fear that somebody changes it, which is
//! what half the lines of the Java are about.
//!
//! # Sharing
//!
//! A machine has its storage, and a list that it shows to others has it as well. So a handler is an `Rc`, and every
//! method takes `&self`. The callback for a change, a [`ContentChangeAware`]'s, runs when the change is done and
//! nothing is borrowed. It may look at the storage, and may change it.
//!
//! # What was dropped
//!
//! - `validateSlotIndex`, which throws. What is not there is empty, takes nothing, and answers false.
//! - The type of the NBT list, which is saved next to it.
//!
//! # Deviations
//!
//! - A list saves a null for a handler that cannot be saved. Java leaves it out, and then reads what is behind it
//!   into the wrong ones.
//! - Which stack a [`Cycle`] shows is up to the clock that it is given, and not the system's. The tags are looked up
//!   when it is given them, and not when it is first asked. Once the game has other tags, [`Cycle::update`] it.
//! - `CycleItemStackHandler` says that it has room for 64 of an item, and the one with tags for any number. Here both
//!   do, unless they have a [limit](Cycle::with_limit).
//! - `TagOrCycleFluidTransfer` says that any fluid may be in it, and the two others that none may. None can be put
//!   into any of them, so all say that none may.
//! - A tank with more in it than it holds takes nothing. In Java it takes less than nothing, and loses it.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use serde_json::{Map, Value, json};

use crate::gui::ui::elements::stacks::{fluid_from_json, fluid_to_json, some_fluid, some_item};
use crate::syncdata::content_version::ContentsChangedCallback;
use crate::syncdata::{ContentChangeAware, encode};
use crate::utils::data::ItemStack;
use crate::utils::xml::FluidStack;

/// `Item.ABSOLUTE_MAX_STACK_SIZE` — what an [`ItemStackTransfer`] has room for in a slot.
const SLOT_LIMIT: i32 = 99;
/// `Item.DEFAULT_MAX_STACK_SIZE`.
const STACK_SIZE: i32 = 64;
/// How many slots a file may ask for.
const MAX_SLOTS: usize = 1 << 16;

/// `Predicate<ItemStack>` and `Predicate<FluidStack>`.
pub type Filter<S> = Rc<dyn Fn(&S) -> bool>;

/// What an [`ItemStack`] and a [`FluidStack`] have in common.
pub trait Stack: Clone + 'static {
    /// What a [`TransferList`] saves its handlers as.
    const SAVED_AS: &'static str;

    /// `new ItemStack(item, count)`, `new FluidStack(fluid, amount)`.
    fn new(id: &str, amount: i32) -> Self;

    /// `getCount`, `getAmount`.
    fn amount(&self) -> i32;

    /// `copyWithCount`, `copyWithAmount`. `None` for one that is empty then.
    fn with_amount(&self, amount: i32) -> Option<Self>;

    /// `isSameItemSameComponents`, `isSameFluidSameComponents`.
    fn is_same(&self, other: &Self) -> bool;
}

impl Stack for ItemStack {
    const SAVED_AS: &'static str = "slots";

    fn new(id: &str, amount: i32) -> Self {
        Self::of(id, amount)
    }

    fn amount(&self) -> i32 {
        self.count
    }

    fn with_amount(&self, count: i32) -> Option<Self> {
        let stack = Self {
            count,
            ..self.clone()
        };
        some_item(Some(stack))
    }

    fn is_same(&self, other: &Self) -> bool {
        self.id == other.id && self.components == other.components
    }
}

impl Stack for FluidStack {
    const SAVED_AS: &'static str = "tanks";

    fn new(id: &str, amount: i32) -> Self {
        Self {
            id: id.to_owned(),
            amount,
            components: Map::new(),
        }
    }

    fn amount(&self) -> i32 {
        self.amount
    }

    fn with_amount(&self, amount: i32) -> Option<Self> {
        let stack = Self {
            amount,
            ..self.clone()
        };
        some_fluid(Some(stack))
    }

    fn is_same(&self, other: &Self) -> bool {
        self.id == other.id && self.components == other.components
    }
}

/// `isEmpty` — the stack, unless there is nothing in it.
fn some<S: Stack>(stack: &S) -> Option<S> {
    stack.with_amount(stack.amount())
}

fn amount_of<S: Stack>(stack: Option<&S>) -> i32 {
    stack.map_or(0, S::amount)
}

// ---- the interfaces ----

/// What handlers of items and of fluids have in common.
pub trait Handler {
    /// `getSlots`, `getTanks`.
    fn size(&self) -> usize;

    /// `INBTSerializable.serializeNBT`. `None` for one that is not saved.
    fn save(&self) -> Option<Value> {
        None
    }

    /// `INBTSerializable.deserializeNBT`. False for what cannot be read.
    fn load(&self, _saved: &Value) -> bool {
        false
    }
}

/// `IItemHandlerModifiable`.
pub trait ItemHandler: Handler {
    /// `getStackInSlot`.
    fn stack(&self, slot: usize) -> Option<ItemStack>;

    /// `setStackInSlot` — whatever it is, and whatever was there. False when there is no such slot.
    fn set_stack(&self, slot: usize, stack: Option<ItemStack>) -> bool;

    /// `insertItem`. Returns what did not fit. With `simulate` nothing changes.
    fn insert(&self, slot: usize, stack: ItemStack, simulate: bool) -> Option<ItemStack>;

    /// `extractItem` — up to so many. With `simulate` nothing changes.
    fn extract(&self, slot: usize, amount: i32, simulate: bool) -> Option<ItemStack>;

    /// `getSlotLimit` — how many of any item it has room for.
    fn slot_limit(&self, slot: usize) -> i32;

    /// `isItemValid`.
    fn is_valid(&self, slot: usize, stack: &ItemStack) -> bool;
}

/// `IFluidHandler`, and `IFluidHandlerModifiable`. All amounts are in millibuckets.
pub trait FluidHandler: Handler {
    /// `getFluidInTank`.
    fn fluid(&self, tank: usize) -> Option<FluidStack>;

    /// `setFluidInTank` — whatever it is, and whatever was there. False when there is no such tank.
    fn set_fluid(&self, tank: usize, stack: Option<FluidStack>) -> bool;

    /// `getTankCapacity`.
    fn capacity(&self, tank: usize) -> i32;

    /// `isFluidValid`.
    fn is_valid(&self, tank: usize, stack: &FluidStack) -> bool;

    /// `fill`. Returns how much went in. With `simulate` nothing changes.
    fn fill(&self, stack: &FluidStack, simulate: bool) -> i32;

    /// `drain(FluidStack)` — as much of it as there is, up to its amount. With `simulate` nothing changes.
    fn drain(&self, stack: &FluidStack, simulate: bool) -> Option<FluidStack>;

    /// `drain(int)` — whatever there is, up to so much of it.
    fn drain_any(&self, amount: i32, simulate: bool) -> Option<FluidStack>;

    /// `supportsFill`.
    fn supports_fill(&self, _tank: usize) -> bool {
        true
    }

    /// `supportsDrain`.
    fn supports_drain(&self, _tank: usize) -> bool {
        true
    }
}

// ---- storages ----

/// `ItemStackTransfer` — slots with items in them.
pub struct ItemStackTransfer {
    stacks: RefCell<Vec<Option<ItemStack>>>,
    filter: Option<Filter<ItemStack>>,
    stack_size: Rc<dyn Fn(&ItemStack) -> i32>,
    changed: ContentsChangedCallback,
}

/// As far as it can be known without the game: what the stack says of itself.
fn own_stack_size(stack: &ItemStack) -> i32 {
    let size = stack.components.get("minecraft:max_stack_size");
    let size = size.and_then(Value::as_i64);
    size.and_then(|size| i32::try_from(size).ok())
        .unwrap_or(STACK_SIZE)
}

impl ItemStackTransfer {
    /// So many slots, all empty.
    pub fn new(size: usize) -> Self {
        Self::of(vec![None; size])
    }

    /// With these in it.
    pub fn of(stacks: Vec<Option<ItemStack>>) -> Self {
        Self {
            stacks: RefCell::new(stacks.into_iter().map(some_item).collect()),
            filter: None,
            stack_size: Rc::new(own_stack_size),
            changed: ContentsChangedCallback::default(),
        }
    }

    /// `setFilter` — what may be inserted.
    pub fn with_filter(mut self, filter: impl Fn(&ItemStack) -> bool + 'static) -> Self {
        self.filter = Some(Rc::new(filter));
        self
    }

    /// `ItemStack.getMaxStackSize` — how many of an item go together. Only the game knows that a sword goes alone.
    /// Unless it says so here, it is 64 for whatever does not say it of itself.
    pub fn with_stack_size(mut self, size: impl Fn(&ItemStack) -> i32 + 'static) -> Self {
        self.stack_size = Rc::new(size);
        self
    }

    /// What is in the slots.
    pub fn stacks(&self) -> Vec<Option<ItemStack>> {
        self.stacks.borrow().clone()
    }

    /// `setStackInSlot(slot, stack, notify)`.
    pub fn replace(&self, slot: usize, stack: Option<ItemStack>, notify: bool) -> bool {
        let is_there = match self.stacks.borrow_mut().get_mut(slot) {
            Some(own) => {
                *own = some_item(stack);
                true
            }
            None => false,
        };
        if is_there && notify {
            self.changed.fire();
        }
        is_there
    }

    /// `copy` — one with the same in it, and the same filter. Nobody is told of its changes.
    pub fn copy(&self) -> Self {
        Self {
            stacks: self.stacks.clone(),
            filter: self.filter.clone(),
            stack_size: Rc::clone(&self.stack_size),
            changed: ContentsChangedCallback::default(),
        }
    }
}

impl ContentChangeAware for ItemStackTransfer {
    fn set_on_contents_changed(&mut self, listener: Rc<dyn Fn()>) {
        self.changed.set_on_contents_changed(listener);
    }

    fn on_contents_changed(&self) -> Option<&Rc<dyn Fn()>> {
        self.changed.on_contents_changed()
    }
}

impl Handler for ItemStackTransfer {
    fn size(&self) -> usize {
        self.stacks.borrow().len()
    }

    /// `{"Size": 2, "Items": [{"Slot": 1, "id": …, "count": …}]}`, with only the slots that have something.
    fn save(&self) -> Option<Value> {
        let stacks = self.stacks.borrow();
        let items = stacks.iter().enumerate().filter_map(|(slot, stack)| {
            let mut saved = encode(stack.as_ref()?);
            saved["Slot"] = json!(slot);
            Some(saved)
        });
        let items: Vec<_> = items.collect();
        Some(json!({ "Size": stacks.len(), "Items": items }))
    }

    /// Nobody is told, as in Java. What makes no sense is left out, and what is no compound changes nothing.
    fn load(&self, saved: &Value) -> bool {
        if !saved.is_object() {
            return false;
        }
        let size = saved.get("Size").map(Value::as_u64);
        let size = size.map_or(Some(self.size()), |size| usize::try_from(size?).ok());
        let Some(size) = size.filter(|size| *size <= MAX_SLOTS) else {
            return false;
        };
        let mut stacks = vec![None; size];
        let mut is_read = true;
        for item in saved["Items"].as_array().into_iter().flatten() {
            let slot = item["Slot"].as_u64().and_then(|slot| slot.try_into().ok());
            let slot = slot.and_then(|slot: usize| stacks.get_mut(slot));
            let stack = serde_json::from_value::<ItemStack>(item.clone());
            match (slot, stack) {
                (Some(slot), Ok(stack)) => *slot = some_item(Some(stack)),
                _ => is_read = false,
            }
        }
        self.stacks.replace(stacks);
        is_read
    }
}

impl ItemHandler for ItemStackTransfer {
    fn stack(&self, slot: usize) -> Option<ItemStack> {
        self.stacks.borrow().get(slot)?.clone()
    }

    fn set_stack(&self, slot: usize, stack: Option<ItemStack>) -> bool {
        self.replace(slot, stack, true)
    }

    fn insert(&self, slot: usize, stack: ItemStack, simulate: bool) -> Option<ItemStack> {
        let stack = some(&stack)?;
        if slot >= self.size() || !self.is_valid(slot, &stack) {
            return Some(stack);
        }
        let own = self.stack(slot);
        if own.as_ref().is_some_and(|own| !own.is_same(&stack)) {
            return Some(stack);
        }
        let has = amount_of(own.as_ref());
        let limit = self.slot_limit(slot).min((self.stack_size)(&stack));
        let room = limit.saturating_sub(has);
        let added = stack.count.min(room);
        if added <= 0 {
            return Some(stack);
        }
        if !simulate {
            self.replace(slot, stack.with_amount(has + added), true);
        }
        stack.with_amount(stack.count - added)
    }

    fn extract(&self, slot: usize, amount: i32, simulate: bool) -> Option<ItemStack> {
        let own = self.stack(slot)?;
        let taken = amount.min((self.stack_size)(&own)).min(own.count);
        let stack = own.with_amount(taken)?;
        if !simulate {
            self.replace(slot, own.with_amount(own.count - taken), true);
        }
        Some(stack)
    }

    fn slot_limit(&self, _slot: usize) -> i32 {
        SLOT_LIMIT
    }

    fn is_valid(&self, _slot: usize, stack: &ItemStack) -> bool {
        self.filter.as_ref().is_none_or(|filter| filter(stack))
    }
}

/// `FluidStorage` — one tank.
pub struct FluidStorage {
    fluid: RefCell<Option<FluidStack>>,
    capacity: Cell<i32>,
    validator: Option<Filter<FluidStack>>,
    changed: ContentsChangedCallback,
}

impl FluidStorage {
    /// An empty one that holds so much.
    pub fn new(capacity: i32) -> Self {
        Self {
            fluid: RefCell::default(),
            capacity: Cell::new(capacity),
            validator: None,
            changed: ContentsChangedCallback::default(),
        }
    }

    /// `validator` — what may be filled in.
    pub fn with_validator(mut self, validator: impl Fn(&FluidStack) -> bool + 'static) -> Self {
        self.validator = Some(Rc::new(validator));
        self
    }

    /// `setCapacity`. What is in it stays.
    pub fn set_capacity(&self, capacity: i32) {
        self.capacity.set(capacity);
    }

    /// `setFluidInTank(fluid, notify)`, and without `notify` also `setFluid`.
    pub fn replace(&self, stack: Option<FluidStack>, notify: bool) {
        self.fluid.replace(some_fluid(stack));
        if notify {
            self.changed.fire();
        }
    }

    /// `copy` — one with the same in it, and the same validator. Nobody is told of its changes.
    pub fn copy(&self) -> Self {
        Self {
            fluid: self.fluid.clone(),
            capacity: self.capacity.clone(),
            validator: self.validator.clone(),
            changed: ContentsChangedCallback::default(),
        }
    }
}

impl ContentChangeAware for FluidStorage {
    fn set_on_contents_changed(&mut self, listener: Rc<dyn Fn()>) {
        self.changed.set_on_contents_changed(listener);
    }

    fn on_contents_changed(&self) -> Option<&Rc<dyn Fn()>> {
        self.changed.on_contents_changed()
    }
}

impl Handler for FluidStorage {
    fn size(&self) -> usize {
        1
    }

    /// `{"capacity": …, "fluid": {"id": …, "amount": …}}`, and no `fluid` for none.
    fn save(&self) -> Option<Value> {
        let mut saved = json!({ "capacity": self.capacity.get() });
        if let Some(fluid) = &*self.fluid.borrow() {
            saved["fluid"] = fluid_to_json(Some(fluid));
        }
        Some(saved)
    }

    /// Nobody is told, as in Java. One that says nothing of its capacity is none, and changes nothing.
    fn load(&self, saved: &Value) -> bool {
        let capacity = saved["capacity"].as_i64();
        let Some(capacity) = capacity.and_then(|capacity| i32::try_from(capacity).ok()) else {
            return false;
        };
        self.capacity.set(capacity);
        let fluid = saved.get("fluid");
        let loaded = fluid.and_then(fluid_from_json);
        let is_read = fluid.is_none() || loaded.is_some();
        self.replace(loaded, false);
        is_read
    }
}

impl FluidHandler for FluidStorage {
    fn fluid(&self, tank: usize) -> Option<FluidStack> {
        self.fluid.borrow().clone().filter(|_| tank == 0)
    }

    fn set_fluid(&self, tank: usize, stack: Option<FluidStack>) -> bool {
        if tank == 0 {
            self.replace(stack, true);
        }
        tank == 0
    }

    fn capacity(&self, tank: usize) -> i32 {
        if tank == 0 { self.capacity.get() } else { 0 }
    }

    fn is_valid(&self, tank: usize, stack: &FluidStack) -> bool {
        let is_valid = |validator: &Filter<_>| validator(stack);
        tank == 0 && self.validator.as_ref().is_none_or(is_valid)
    }

    fn fill(&self, stack: &FluidStack, simulate: bool) -> i32 {
        let own = self.fluid(0);
        let is_other = own.as_ref().is_some_and(|own| !own.is_same(stack));
        if some(stack).is_none() || is_other || !self.is_valid(0, stack) {
            return 0;
        }
        let has = amount_of(own.as_ref());
        let filled = stack.amount.min(self.capacity.get().saturating_sub(has));
        if filled <= 0 {
            return 0;
        }
        if !simulate {
            self.replace(stack.with_amount(has + filled), true);
        }
        filled
    }

    fn drain(&self, stack: &FluidStack, simulate: bool) -> Option<FluidStack> {
        self.fluid(0).filter(|own| own.is_same(stack))?;
        self.drain_any(stack.amount, simulate)
    }

    fn drain_any(&self, amount: i32, simulate: bool) -> Option<FluidStack> {
        let own = self.fluid(0)?;
        let stack = own.with_amount(amount.min(own.amount))?;
        if !simulate {
            self.replace(own.with_amount(own.amount - stack.amount), true);
        }
        Some(stack)
    }
}

// ---- lists ----

/// `ItemTransferList` and `FluidTransferList` — several handlers as one. Their slots, or tanks, are counted from the
/// first to the last. One may be a list itself.
pub struct TransferList<H: ?Sized, S> {
    /// `transfers`.
    pub transfers: Vec<Rc<H>>,
    filter: Option<Filter<S>>,
}

/// `ItemTransferList`.
pub type ItemTransferList = TransferList<dyn ItemHandler, ItemStack>;

/// `FluidTransferList`.
pub type FluidTransferList = TransferList<dyn FluidHandler, FluidStack>;

impl<H: Handler + ?Sized, S: Stack> TransferList<H, S> {
    /// Of these.
    pub fn new(transfers: Vec<Rc<H>>) -> Self {
        Self {
            transfers,
            filter: None,
        }
    }

    /// `setFilter` — what may be put in, if a handler takes it too.
    pub fn with_filter(mut self, filter: impl Fn(&S) -> bool + 'static) -> Self {
        self.filter = Some(Rc::new(filter));
        self
    }

    /// The handler that has this slot, and which one it is there.
    fn at(&self, mut slot: usize) -> Option<(&H, usize)> {
        for transfer in &self.transfers {
            let size = transfer.size();
            if slot < size {
                return Some((transfer, slot));
            }
            slot -= size;
        }
        None
    }

    fn lets_in(&self, stack: &S) -> bool {
        self.filter.as_ref().is_none_or(|filter| filter(stack))
    }
}

impl<H: Handler + ?Sized, S: Stack> Handler for TransferList<H, S> {
    fn size(&self) -> usize {
        self.transfers.iter().map(|transfer| transfer.size()).sum()
    }

    fn save(&self) -> Option<Value> {
        let saved = self.transfers.iter().map(|transfer| transfer.save());
        Some(json!({ S::SAVED_AS: saved.collect::<Vec<_>>() }))
    }

    /// Each handler reads what it saved. True when all of them could, and there was nothing else.
    fn load(&self, saved: &Value) -> bool {
        let Some(saved) = saved[S::SAVED_AS].as_array() else {
            return false;
        };
        let mut is_read = saved.len() == self.transfers.len();
        for (transfer, saved) in self.transfers.iter().zip(saved) {
            is_read &= saved.is_null() || transfer.load(saved);
        }
        is_read
    }
}

impl ItemHandler for ItemTransferList {
    fn stack(&self, slot: usize) -> Option<ItemStack> {
        let (transfer, slot) = self.at(slot)?;
        transfer.stack(slot)
    }

    fn set_stack(&self, slot: usize, stack: Option<ItemStack>) -> bool {
        let at = self.at(slot);
        at.is_some_and(|(transfer, slot)| transfer.set_stack(slot, stack))
    }

    fn insert(&self, slot: usize, stack: ItemStack, simulate: bool) -> Option<ItemStack> {
        match self.at(slot) {
            Some((transfer, slot)) if self.lets_in(&stack) => {
                transfer.insert(slot, stack, simulate)
            }
            _ => some(&stack),
        }
    }

    fn extract(&self, slot: usize, amount: i32, simulate: bool) -> Option<ItemStack> {
        let (transfer, slot) = self.at(slot)?;
        transfer.extract(slot, amount, simulate)
    }

    fn slot_limit(&self, slot: usize) -> i32 {
        let at = self.at(slot);
        at.map_or(0, |(transfer, slot)| transfer.slot_limit(slot))
    }

    fn is_valid(&self, slot: usize, stack: &ItemStack) -> bool {
        let at = self.at(slot).filter(|_| self.lets_in(stack));
        at.is_some_and(|(transfer, slot)| transfer.is_valid(slot, stack))
    }
}

impl FluidHandler for FluidTransferList {
    fn fluid(&self, tank: usize) -> Option<FluidStack> {
        let (transfer, tank) = self.at(tank)?;
        transfer.fluid(tank)
    }

    fn set_fluid(&self, tank: usize, stack: Option<FluidStack>) -> bool {
        let at = self.at(tank);
        at.is_some_and(|(transfer, tank)| transfer.set_fluid(tank, stack))
    }

    fn capacity(&self, tank: usize) -> i32 {
        let at = self.at(tank);
        at.map_or(0, |(transfer, tank)| transfer.capacity(tank))
    }

    fn is_valid(&self, tank: usize, stack: &FluidStack) -> bool {
        let at = self.at(tank).filter(|_| self.lets_in(stack));
        at.is_some_and(|(transfer, tank)| transfer.is_valid(tank, stack))
    }

    /// The first one first, and what does not fit into it into the next.
    fn fill(&self, stack: &FluidStack, simulate: bool) -> i32 {
        if !self.lets_in(stack) {
            return 0;
        }
        let mut filled = 0;
        for transfer in &self.transfers {
            let Some(left) = stack.with_amount(stack.amount.saturating_sub(filled)) else {
                break;
            };
            filled += transfer.fill(&left, simulate);
        }
        filled
    }

    fn drain(&self, stack: &FluidStack, simulate: bool) -> Option<FluidStack> {
        if !self.lets_in(stack) {
            return None;
        }
        let mut drained = 0;
        for transfer in &self.transfers {
            let Some(left) = stack.with_amount(stack.amount.saturating_sub(drained)) else {
                break;
            };
            drained += amount_of(transfer.drain(&left, simulate).as_ref());
        }
        stack.with_amount(drained)
    }

    /// The first fluid there is, and then more of the same.
    fn drain_any(&self, amount: i32, simulate: bool) -> Option<FluidStack> {
        let mut total: Option<FluidStack> = None;
        for transfer in &self.transfers {
            let left = amount.saturating_sub(amount_of(total.as_ref()));
            if left <= 0 {
                break;
            }
            match &mut total {
                None => total = transfer.drain_any(left, simulate),
                Some(total) => {
                    let more = total.with_amount(left);
                    let more = more.and_then(|more| transfer.drain(&more, simulate));
                    total.amount += amount_of(more.as_ref());
                }
            }
        }
        total
    }

    fn supports_fill(&self, tank: usize) -> bool {
        let at = self.at(tank);
        at.is_none_or(|(transfer, tank)| transfer.supports_fill(tank))
    }

    fn supports_drain(&self, tank: usize) -> bool {
        let at = self.at(tank);
        at.is_none_or(|(transfer, tank)| transfer.supports_drain(tank))
    }
}

// ---- what could be there ----

/// `Either<List<Pair<TagKey, Integer>>, List<Stack>>` — what a recipe takes in one place: any of these.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Choice<S> {
    /// These stacks.
    Stacks(Vec<S>),
    /// So much of whatever has the tag.
    Tags(Vec<(String, i32)>),
}

impl<S: Stack> Choice<S> {
    /// `getUnwrapped`, of one.
    fn stacks(&self, tags: &dyn Fn(&str) -> Vec<String>) -> Vec<S> {
        match self {
            Self::Stacks(stacks) => stacks.clone(),
            Self::Tags(wanted) => {
                let of_tag = |(tag, amount): &(String, i32)| {
                    let amount = *amount;
                    let ids = tags(tag).into_iter();
                    ids.map(move |id| S::new(&id, amount))
                };
                wanted.iter().flat_map(of_tag).collect()
            }
        }
    }
}

/// `CycleItemStackHandler`, `CycleFluidTransfer`, `CycleFluidStorage` and the two `TagOrCycle…Transfer`s — places
/// with more than one possible stack each, which are shown in turn, a second each. Nothing can be put in or taken out.
pub struct Cycle<S> {
    choices: RefCell<Vec<Choice<S>>>,
    /// The stacks that are meant by those.
    unwrapped: RefCell<Vec<Vec<S>>>,
    clock: Rc<dyn Fn() -> u64>,
    limit: Option<i32>,
}

impl<S: Stack> Cycle<S> {
    /// With a list of stacks for each place. `clock` says which second it is.
    pub fn new(stacks: Vec<Vec<S>>, clock: impl Fn() -> u64 + 'static) -> Self {
        let choices = stacks.into_iter().map(Choice::Stacks).collect();
        Self::with_tags(choices, &|_| Vec::new(), clock)
    }

    /// `new TagOrCycleItemStackTransfer(stacks)`. `tags` says what has a tag: the ids of a
    /// [registry](crate::gui::ui::elements::Game::registry).
    pub fn with_tags(
        choices: Vec<Choice<S>>,
        tags: &dyn Fn(&str) -> Vec<String>,
        clock: impl Fn() -> u64 + 'static,
    ) -> Self {
        let cycle = Self {
            choices: RefCell::default(),
            unwrapped: RefCell::default(),
            clock: Rc::new(clock),
            limit: None,
        };
        cycle.update(choices, tags);
        cycle
    }

    /// `setCapacity` — how much each place says it holds. Otherwise that is as much as is shown, of a fluid, and any
    /// number of an item.
    pub fn with_limit(mut self, limit: i32) -> Self {
        self.limit = Some(limit);
        self
    }

    /// `updateStacks`.
    pub fn update(&self, choices: Vec<Choice<S>>, tags: &dyn Fn(&str) -> Vec<String>) {
        let unwrapped = choices.iter().map(|choice| choice.stacks(tags)).collect();
        self.unwrapped.replace(unwrapped);
        self.choices.replace(choices);
    }

    /// `getStacks` — what was given, with the tags, for a recipe viewer to say their names.
    pub fn choices(&self) -> Vec<Choice<S>> {
        self.choices.borrow().clone()
    }

    /// `getStackList` — everything that is shown in one place.
    pub fn stack_list(&self, slot: usize) -> Vec<S> {
        let unwrapped = self.unwrapped.borrow();
        unwrapped.get(slot).cloned().unwrap_or_default()
    }

    /// What is shown there now.
    fn shown(&self, slot: usize) -> Option<S> {
        let second = (self.clock)();
        let unwrapped = self.unwrapped.borrow();
        let stacks = unwrapped.get(slot)?;
        let turn = second.checked_rem(stacks.len() as u64)?;
        some(stacks.get(usize::try_from(turn).ok()?)?)
    }

    /// Shows only this one there.
    fn set(&self, slot: usize, stack: Option<S>) -> bool {
        let stacks: Vec<_> = stack.into_iter().collect();
        let mut unwrapped = self.unwrapped.borrow_mut();
        let mut choices = self.choices.borrow_mut();
        let (Some(own), Some(choice)) = (unwrapped.get_mut(slot), choices.get_mut(slot)) else {
            return false;
        };
        own.clone_from(&stacks);
        *choice = Choice::Stacks(stacks);
        true
    }
}

impl<S: Stack> Handler for Cycle<S> {
    fn size(&self) -> usize {
        self.unwrapped.borrow().len()
    }
}

impl ItemHandler for Cycle<ItemStack> {
    fn stack(&self, slot: usize) -> Option<ItemStack> {
        self.shown(slot)
    }

    fn set_stack(&self, slot: usize, stack: Option<ItemStack>) -> bool {
        self.set(slot, stack)
    }

    fn insert(&self, _slot: usize, stack: ItemStack, _simulate: bool) -> Option<ItemStack> {
        some(&stack)
    }

    fn extract(&self, _slot: usize, _amount: i32, _simulate: bool) -> Option<ItemStack> {
        None
    }

    fn slot_limit(&self, _slot: usize) -> i32 {
        self.limit.unwrap_or(i32::MAX)
    }

    fn is_valid(&self, _slot: usize, _stack: &ItemStack) -> bool {
        true
    }
}

impl FluidHandler for Cycle<FluidStack> {
    fn fluid(&self, tank: usize) -> Option<FluidStack> {
        self.shown(tank)
    }

    fn set_fluid(&self, tank: usize, stack: Option<FluidStack>) -> bool {
        self.set(tank, stack)
    }

    fn capacity(&self, tank: usize) -> i32 {
        let shown = || amount_of(self.shown(tank).as_ref());
        self.limit.unwrap_or_else(shown)
    }

    fn is_valid(&self, _tank: usize, _stack: &FluidStack) -> bool {
        false
    }

    fn fill(&self, _stack: &FluidStack, _simulate: bool) -> i32 {
        0
    }

    fn drain(&self, _stack: &FluidStack, _simulate: bool) -> Option<FluidStack> {
        None
    }

    fn drain_any(&self, _amount: i32, _simulate: bool) -> Option<FluidStack> {
        None
    }

    fn supports_fill(&self, _tank: usize) -> bool {
        false
    }

    fn supports_drain(&self, _tank: usize) -> bool {
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(id: &str, count: i32) -> ItemStack {
        ItemStack::of(id, count)
    }

    fn fluid(id: &str, amount: i32) -> FluidStack {
        FluidStack::new(id, amount)
    }

    /// The amounts in a handler, in order.
    fn levels(handler: &dyn FluidHandler) -> Vec<i32> {
        let tanks = 0..handler.size();
        tanks
            .map(|tank| amount_of(handler.fluid(tank).as_ref()))
            .collect()
    }

    /// Has `storage` count its changes.
    fn count_changes(storage: &mut impl ContentChangeAware) -> Rc<Cell<i32>> {
        let count = Rc::new(Cell::new(0));
        let own = Rc::clone(&count);
        storage.set_on_contents_changed(Rc::new(move || own.set(own.get() + 1)));
        count
    }

    #[test]
    fn a_slot_takes_what_goes_together_up_to_its_limit() {
        let mut slots = ItemStackTransfer::new(2);
        let changes = count_changes(&mut slots);
        assert_eq!(slots.insert(0, item("dirt", 40), true), None);
        assert_eq!(
            (slots.stack(0), changes.get()),
            (None, 0),
            "it was only simulated"
        );
        assert_eq!(slots.insert(0, item("dirt", 40), false), None);
        assert_eq!(
            slots.insert(0, item("dirt", 40), false),
            Some(item("dirt", 16))
        );
        assert_eq!(slots.stack(0), Some(item("dirt", 64)));
        assert_eq!(
            slots.insert(0, item("dirt", 1), false),
            Some(item("dirt", 1))
        );
        assert_eq!(
            slots.insert(0, item("sand", 1), false),
            Some(item("sand", 1))
        );
        assert_eq!(
            slots.insert(2, item("sand", 1), false),
            Some(item("sand", 1))
        );
        assert_eq!(slots.insert(1, item("sand", 0), false), None);
        assert_eq!(changes.get(), 2);

        let mut named = item("dirt", 1);
        let name = json!("mud");
        named
            .components
            .insert("minecraft:custom_name".to_owned(), name);
        assert_eq!(slots.insert(0, named.clone(), true), Some(named));
    }

    #[test]
    fn a_stack_is_as_large_as_the_item_allows() {
        let mut egg = item("egg", 30);
        let size = "minecraft:max_stack_size".to_owned();
        egg.components.insert(size, json!(16));
        let slots = ItemStackTransfer::new(1);
        let left = slots.insert(0, egg, false).unwrap();
        assert_eq!(left.count, 14);
        // One that makes no sense keeps it out.
        let mut bad = item("egg", 1);
        let size = "minecraft:max_stack_size".to_owned();
        bad.components.insert(size, json!(i32::MIN));
        slots.set_stack(0, Some(bad.clone()));
        assert_eq!(slots.insert(0, bad.clone(), false), Some(bad));
        // The game knows more.
        let slots = ItemStackTransfer::new(1).with_stack_size(|_| 1);
        assert_eq!(
            slots.insert(0, item("sword", 3), false),
            Some(item("sword", 2))
        );
        slots.set_stack(0, Some(item("sword", 3)));
        assert_eq!(slots.extract(0, 3, false), Some(item("sword", 1)));
        // And no more than a slot has room for, whatever the item allows.
        let slots = ItemStackTransfer::new(1).with_stack_size(|_| 1_000);
        assert_eq!(
            slots.insert(0, item("dust", 100), false),
            Some(item("dust", 1))
        );
    }

    #[test]
    fn what_is_taken_out_is_gone() {
        let mut slots = ItemStackTransfer::of(vec![Some(item("dirt", 10)), Some(item("dirt", 0))]);
        let changes = count_changes(&mut slots);
        assert_eq!(slots.stack(1), None);
        assert_eq!(slots.extract(0, 4, true), Some(item("dirt", 4)));
        assert_eq!(slots.extract(0, 4, false), Some(item("dirt", 4)));
        assert_eq!(slots.extract(0, 40, false), Some(item("dirt", 6)));
        assert_eq!(changes.get(), 2);
        for (slot, amount) in [(0, 1), (1, 1), (2, 1), (0, 0), (0, -5)] {
            assert_eq!(slots.extract(slot, amount, false), None);
        }
        assert_eq!(changes.get(), 2);
    }

    #[test]
    fn a_listener_may_use_the_storage_it_listens_to() {
        let seen = Rc::new(RefCell::new(Vec::new()));
        let slots = Rc::new_cyclic(|own: &std::rc::Weak<ItemStackTransfer>| {
            let mut slots = ItemStackTransfer::new(1);
            let (own, seen) = (own.clone(), Rc::clone(&seen));
            slots.set_on_contents_changed(Rc::new(move || {
                let own = own.upgrade().unwrap();
                seen.borrow_mut().push(own.stack(0));
                own.replace(0, None, false);
            }));
            slots
        });
        slots.insert(0, item("dirt", 3), false);
        assert_eq!(*seen.borrow(), [Some(item("dirt", 3))]);
        assert_eq!(slots.stacks(), [None]);
    }

    #[test]
    fn a_filter_keeps_out_what_is_inserted_and_not_what_is_set() {
        let slots = ItemStackTransfer::new(1).with_filter(|stack| stack.id == "coal");
        assert_eq!(
            slots.insert(0, item("dirt", 1), false),
            Some(item("dirt", 1))
        );
        assert_eq!(slots.insert(0, item("coal", 1), false), None);
        assert!(slots.set_stack(0, Some(item("dirt", 1))));
        assert!(!slots.set_stack(1, None));
        let copy = slots.copy();
        assert!(!copy.is_valid(0, &item("dirt", 1)));
        copy.set_stack(0, None);
        assert_eq!(slots.stack(0), Some(item("dirt", 1)), "the copy is another");
    }

    #[test]
    fn slots_are_saved_with_their_numbers() {
        let slots = ItemStackTransfer::of(vec![None, Some(item("dirt", 3)), None]);
        let saved = slots.save().unwrap();
        let expected = json!({ "Size": 3, "Items": [{ "Slot": 1, "id": "dirt", "count": 3 }] });
        assert_eq!(saved, expected);
        let mut other = ItemStackTransfer::new(1);
        let changes = count_changes(&mut other);
        assert!(other.load(&saved));
        assert_eq!((other.stacks(), changes.get()), (slots.stacks(), 0));

        let bad = json!({ "Items": [
            { "Slot": 0, "id": "sand" }, { "Slot": 9, "id": "sand" }, { "Slot": 2 }, 5,
        ] });
        assert!(!other.load(&bad));
        assert_eq!(other.stacks(), [Some(item("sand", 1)), None, None]);
        for size in [json!(u64::MAX), json!(1 << 30), json!(-1), json!("3")] {
            assert!(!other.load(&json!({ "Size": size })));
        }
        for junk in [json!(null), json!(5), json!("x"), json!([])] {
            assert!(!other.load(&junk));
        }
        assert_eq!((other.size(), other.stack(0)), (3, Some(item("sand", 1))));
    }

    #[test]
    fn a_tank_is_filled_and_drained_up_to_what_it_holds() {
        let mut tank = FluidStorage::new(1000);
        let changes = count_changes(&mut tank);
        assert_eq!(tank.fill(&fluid("water", 1500), true), 1000);
        assert_eq!((tank.fluid(0), changes.get()), (None, 0));
        assert_eq!(tank.fill(&fluid("water", 700), false), 700);
        assert_eq!(tank.fill(&fluid("lava", 100), false), 0);
        assert_eq!(tank.fill(&fluid("water", 700), false), 300);
        assert_eq!(tank.fill(&fluid("water", 1), false), 0, "it is full");
        assert_eq!(changes.get(), 2);
        assert_eq!(tank.drain(&fluid("lava", 100), false), None);
        assert_eq!(
            tank.drain(&fluid("water", 400), false),
            Some(fluid("water", 400))
        );
        assert_eq!(tank.drain_any(5000, true), Some(fluid("water", 600)));
        assert_eq!(tank.drain_any(5000, false), Some(fluid("water", 600)));
        assert_eq!((tank.drain_any(1, false), changes.get()), (None, 4));
        // More than fits, by force.
        assert!(tank.set_fluid(0, Some(fluid("water", 1200))));
        assert_eq!(tank.fill(&fluid("water", 100), false), 0);
        assert_eq!(levels(&tank), [1200]);
        assert!(!tank.set_fluid(1, None));
        assert_eq!((tank.fluid(1), tank.capacity(1)), (None, 0));
    }

    #[test]
    fn a_tank_is_saved_with_its_capacity() {
        let tank = FluidStorage::new(500).with_validator(|stack| stack.id == "water");
        assert_eq!(tank.save(), Some(json!({ "capacity": 500 })));
        assert_eq!(tank.fill(&fluid("lava", 10), false), 0);
        tank.fill(&fluid("water", 10), false);
        let saved = tank.save().unwrap();
        let expected = json!({ "capacity": 500, "fluid": { "id": "water", "amount": 10 } });
        assert_eq!(saved, expected);
        let other = FluidStorage::new(1);
        assert!(other.load(&saved));
        assert_eq!((other.capacity(0), other.fluid(0)), (500, tank.fluid(0)));
        for bad in [json!(null), json!({}), json!({ "capacity": 1_u64 << 40 })] {
            assert!(!other.load(&bad));
        }
        assert_eq!(levels(&other), [10]);
        assert!(!other.load(&json!({ "capacity": 5, "fluid": 3 })));
        assert_eq!((other.capacity(0), other.fluid(0)), (5, None));
        assert!(!tank.copy().is_valid(0, &fluid("lava", 1)));
    }

    #[test]
    fn a_list_without_anything_in_it_is_empty() {
        let items = ItemTransferList::new(Vec::new());
        assert_eq!(
            (items.size(), items.stack(0), items.slot_limit(0)),
            (0, None, 0)
        );
        assert_eq!(
            items.insert(0, item("dirt", 1), false),
            Some(item("dirt", 1))
        );
        assert_eq!(items.extract(0, 1, false), None);
        assert!(!items.set_stack(0, None) && !items.is_valid(0, &item("dirt", 1)));
        let saved = items.save().unwrap();
        assert_eq!(saved, json!({ "slots": [] }));
        assert!(items.load(&saved) && !items.load(&json!({})));

        let fluids = FluidTransferList::new(Vec::new());
        assert_eq!(
            (fluids.size(), fluids.fluid(0), fluids.capacity(0)),
            (0, None, 0)
        );
        assert_eq!(fluids.fill(&fluid("water", 1), false), 0);
        assert_eq!(fluids.drain(&fluid("water", 1), false), None);
        assert_eq!(fluids.drain_any(1, false), None);
        assert!(!fluids.set_fluid(0, None) && !fluids.is_valid(0, &fluid("water", 1)));
        assert!(fluids.supports_fill(0) && fluids.supports_drain(0));
        assert_eq!(fluids.save(), Some(json!({ "tanks": [] })));
    }

    #[test]
    fn the_slots_of_a_list_are_counted_through() {
        let first = Rc::new(ItemStackTransfer::new(2));
        let last = Rc::new(ItemStackTransfer::new(1));
        let none = Rc::new(ItemStackTransfer::new(0));
        let inner = ItemTransferList::new(vec![none, last.clone()]);
        let list = ItemTransferList::new(vec![first.clone(), Rc::new(inner)]);
        let list = list.with_filter(|stack| stack.id != "sand");
        assert_eq!(
            (list.size(), list.slot_limit(2), list.slot_limit(3)),
            (3, 99, 0)
        );
        assert_eq!(
            list.insert(2, item("dirt", 70), false),
            Some(item("dirt", 6))
        );
        assert_eq!(last.stack(0), Some(item("dirt", 64)));
        assert_eq!(first.stacks(), [None, None]);
        assert_eq!(
            list.insert(1, item("sand", 1), false),
            Some(item("sand", 1))
        );
        assert!(!list.is_valid(1, &item("sand", 1)) && list.is_valid(1, &item("dirt", 1)));
        assert!(
            list.set_stack(1, Some(item("sand", 1))),
            "that asks no filter"
        );
        assert_eq!(first.stack(1), Some(item("sand", 1)));
        assert_eq!(list.extract(2, 4, false), Some(item("dirt", 4)));
        assert_eq!(list.stack(2), Some(item("dirt", 60)));
    }

    #[test]
    fn a_fluid_goes_from_tank_to_tank() {
        let tanks = [300, 0, 500].map(|capacity| Rc::new(FluidStorage::new(capacity)));
        let transfers = tanks.iter().map(|tank| Rc::clone(tank) as _).collect();
        let list = FluidTransferList::new(transfers).with_filter(|stack| stack.id != "lava");
        let water = |amount| fluid("water", amount);
        assert_eq!(list.fill(&fluid("lava", 1), false), 0);
        assert_eq!(list.fill(&water(1000), true), 800);
        assert_eq!(levels(&list), [0, 0, 0]);
        assert_eq!(list.fill(&water(400), false), 400);
        assert_eq!(levels(&list), [300, 0, 100]);
        assert_eq!(list.drain(&water(350), false), Some(water(350)));
        assert_eq!(levels(&list), [0, 0, 50]);
        assert_eq!(list.drain(&fluid("oil", 5), false), None);

        // Of two fluids it is the first, and what there is of it further on.
        list.set_fluid(0, Some(fluid("oil", 20)));
        list.set_fluid(1, Some(water(30)));
        assert_eq!(list.drain_any(100, true), Some(fluid("oil", 20)));
        list.set_fluid(0, None);
        assert_eq!(list.drain_any(60, false), Some(water(60)));
        assert_eq!(levels(&list), [0, 0, 20]);
        assert_eq!(list.drain_any(0, false), None);
    }

    /// A handler that is not saved.
    struct Trash;

    impl Handler for Trash {
        fn size(&self) -> usize {
            1
        }
    }

    impl FluidHandler for Trash {
        fn fluid(&self, _: usize) -> Option<FluidStack> {
            None
        }

        fn set_fluid(&self, _: usize, _: Option<FluidStack>) -> bool {
            true
        }

        fn capacity(&self, _: usize) -> i32 {
            i32::MAX
        }

        fn is_valid(&self, _: usize, _: &FluidStack) -> bool {
            true
        }

        fn fill(&self, stack: &FluidStack, _: bool) -> i32 {
            stack.amount
        }

        fn drain(&self, _: &FluidStack, _: bool) -> Option<FluidStack> {
            None
        }

        fn drain_any(&self, _: i32, _: bool) -> Option<FluidStack> {
            None
        }

        fn supports_drain(&self, _: usize) -> bool {
            false
        }
    }

    #[test]
    fn a_list_reads_into_each_what_that_one_saved() {
        let list = || {
            let tank = Rc::new(FluidStorage::new(100));
            FluidTransferList::new(vec![Rc::new(Trash), tank])
        };
        let full = list();
        assert_eq!(
            full.fill(&fluid("water", 40), false),
            40,
            "the first takes it all"
        );
        full.set_fluid(1, Some(fluid("water", 40)));
        let saved = full.save().unwrap();
        assert_eq!(saved["tanks"][0], Value::Null);
        let other = list();
        assert!(other.load(&saved));
        assert_eq!(levels(&other), [0, 40]);
        assert!(!other.supports_drain(0) && other.supports_drain(1));
        let short = json!({ "tanks": [null] });
        assert!(!other.load(&short));
        assert_eq!(levels(&other), [0, 40]);
    }

    /// A clock to be set.
    fn clock() -> (Rc<Cell<u64>>, impl Fn() -> u64 + 'static) {
        let time = Rc::new(Cell::new(0));
        let own = Rc::clone(&time);
        (time, move || own.get())
    }

    #[test]
    fn every_stack_is_shown_for_a_second() {
        let (time, clock) = clock();
        let stacks = vec![vec![item("a", 1), item("b", 2), item("c", 0)], Vec::new()];
        let cycle = Cycle::new(stacks, clock);
        let shown = |second| {
            time.set(second);
            cycle.stack(0)
        };
        assert_eq!(shown(0), Some(item("a", 1)));
        assert_eq!(shown(1), Some(item("b", 2)));
        assert_eq!(shown(2), None, "there is nothing in that one");
        assert_eq!(shown(3), Some(item("a", 1)));
        assert_eq!(shown(u64::MAX), Some(item("a", 1)));
        assert_eq!(
            (cycle.size(), cycle.stack(1), cycle.stack(2)),
            (2, None, None)
        );
        assert_eq!(cycle.insert(0, item("a", 1), false), Some(item("a", 1)));
        assert_eq!(cycle.extract(0, 1, false), None);
        assert_eq!(cycle.slot_limit(0), i32::MAX);
        assert_eq!(cycle.save(), None);

        assert!(cycle.set_stack(1, Some(item("d", 4))) && !cycle.set_stack(2, None));
        assert_eq!(cycle.stack(1), Some(item("d", 4)));
        assert_eq!(cycle.stack_list(1), [item("d", 4)]);
        assert_eq!(cycle.stack_list(7), []);
    }

    #[test]
    fn a_cycle_at_its_capacity_takes_nothing_and_neither_does_one_below_it() {
        let cycle = Cycle::new(vec![vec![fluid("water", 1000)]], || 0).with_limit(1000);
        assert_eq!((cycle.capacity(0), levels(&cycle)), (1000, vec![1000]));
        assert_eq!(cycle.fill(&fluid("water", 1), false), 0);
        cycle.set_fluid(0, Some(fluid("water", 10)));
        assert_eq!((cycle.capacity(0), levels(&cycle)), (1000, vec![10]));
        assert_eq!(cycle.fill(&fluid("water", 1), false), 0);
        assert_eq!(cycle.drain_any(1, false), None);
        assert_eq!(cycle.drain(&fluid("water", 1), false), None);
        assert!(!cycle.supports_fill(0) && !cycle.supports_drain(0));
        assert!(!cycle.is_valid(0, &fluid("water", 1)));
        // Without a limit it is always full.
        let cycle = Cycle::new(vec![vec![fluid("water", 250)]], || 0);
        assert_eq!((cycle.capacity(0), cycle.capacity(1)), (250, 0));
    }

    #[test]
    fn a_tag_stands_for_everything_that_has_it() {
        let tags = |tag: &str| match tag {
            "ores" => vec!["iron".to_owned(), "gold".to_owned()],
            "gems" => vec!["ruby".to_owned()],
            _ => Vec::new(),
        };
        let wanted = |tags: &[(&str, i32)]| {
            let tags = tags
                .iter()
                .map(|(tag, amount)| ((*tag).to_owned(), *amount));
            Choice::Tags(tags.collect())
        };
        let choices = vec![
            wanted(&[("ores", 2), ("gems", 1)]),
            wanted(&[("nothing", 1)]),
            Choice::Stacks(vec![item("dirt", 1)]),
        ];
        let (time, clock) = clock();
        let cycle = Cycle::with_tags(choices.clone(), &tags, clock);
        let all = [item("iron", 2), item("gold", 2), item("ruby", 1)];
        assert_eq!(cycle.stack_list(0), all);
        time.set(2);
        assert_eq!(cycle.stack(0), Some(item("ruby", 1)));
        assert_eq!(cycle.stack(1), None);
        assert_eq!(cycle.choices(), choices);
        // A stack takes the place of a tag.
        cycle.set_stack(0, Some(item("dirt", 5)));
        assert_eq!(cycle.choices()[0], Choice::Stacks(vec![item("dirt", 5)]));
        cycle.update(vec![wanted(&[("gems", 3)])], &tags);
        assert_eq!((cycle.size(), cycle.stack(0)), (1, Some(item("ruby", 3))));
    }
}
