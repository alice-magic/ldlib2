use std::cell::{Cell, RefCell};

use super::*;
use crate::misc::ItemStackTransfer;

/// Somebody with an inventory, a block at 1, 2, 3 and something in each hand.
pub struct TestPlayer {
    pub is_remote: bool,
    pub items: Rc<ItemStackTransfer>,
    pub block: RefCell<Option<BlockState>>,
    pub hands: RefCell<[Option<ItemStack>; 2]>,
    /// Whether they can be given something.
    pub is_alive: Cell<bool>,
}

impl TestPlayer {
    pub const ID: Uuid = Uuid::from_u128(7);

    pub fn new(is_remote: bool) -> Rc<Self> {
        Rc::new(Self {
            is_remote,
            items: Rc::new(ItemStackTransfer::new(36)),
            block: RefCell::default(),
            hands: RefCell::default(),
            is_alive: Cell::new(true),
        })
    }

    /// As the library sees them.
    pub fn of(player: &Rc<Self>) -> Rc<dyn MenuPlayer> {
        Rc::<Self>::clone(player)
    }
}

impl MenuPlayer for TestPlayer {
    fn id(&self) -> Uuid {
        Self::ID
    }

    fn is_remote(&self) -> bool {
        self.is_remote
    }

    fn inventory(&self) -> Rc<dyn ItemHandler> {
        Rc::<ItemStackTransfer>::clone(&self.items)
    }

    fn held_item(&self, hand: Hand) -> Option<ItemStack> {
        self.hands.borrow()[hand as usize].clone()
    }

    fn set_held_item(&self, hand: Hand, stack: Option<ItemStack>) -> bool {
        if self.is_alive.get() {
            self.hands.borrow_mut()[hand as usize] = stack;
        }
        self.is_alive.get()
    }

    fn block_state(&self, pos: BlockPos) -> Option<BlockState> {
        let block = self.block.borrow().clone();
        block.filter(|_| pos == BlockPos::new(1, 2, 3))
    }
}
