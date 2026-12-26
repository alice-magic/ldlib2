//! `gui` — styles and layout of a tree, through [`ModularUI`], which is what a screen calls.
//!
//! No element here has a text in it. How wide one is comes from the font of a game.

mod harness;

use std::cell::Cell;
use std::rc::Rc;
use std::time::Instant;

use ldlib2::gui::ui::style::properties::PropertyRegistry;
use ldlib2::gui::ui::widget::{ModularUI, Plain, UI, UIElement};
use ldlib2::math::Size;

const CELLS: usize = 10;

/// A column of `rows` rows with [`CELLS`] cells each, that share the width. The first cell comes with it.
fn tree(properties: &Rc<PropertyRegistry>, rows: usize) -> (UIElement, UIElement) {
    let root = UIElement::new(properties, Plain);
    root.layout().width(400.0).padding_all(4.0).gap_all(2.0);
    assert!(root.layout().lss("flex-direction", "column"));
    for _ in 0..rows {
        let row = UIElement::new(properties, Plain);
        row.layout().height(12.0).gap_all(2.0);
        assert!(row.layout().lss("flex-direction", "row"));
        for _ in 0..CELLS {
            let cell = UIElement::new(properties, Plain);
            cell.layout().flex_grow(1.0);
            row.add_child(&cell);
        }
        root.add_child(&row);
    }
    let first = root.children()[0].children()[0].clone();
    (root, first)
}

fn open(root: UIElement, now: Instant) -> ModularUI {
    let ui = ModularUI::new(UI::new(root, Vec::new()), now);
    ui.init(Size { width: 854, height: 480 });
    ui
}

fn main() {
    let properties = Rc::new(PropertyRegistry::with_builtins());
    let now = Instant::now();
    harness::header("gui layout, per tree");
    for rows in [1, 10, 100] {
        let count = 1 + rows * (1 + CELLS);
        harness::case(&format!("{count} elements are built, styled and laid out"), 1, || {
            open(tree(&properties, rows).0, now)
        });

        let (root, cell) = tree(&properties, rows);
        let ui = open(root, now);
        assert_eq!(ui.elements().len(), count);
        // Back and forth, for a style that is the same again changes nothing.
        let is_wide = Cell::new(false);
        let turn = |narrow: f32, wide: f32| if is_wide.replace(!is_wide.get()) { narrow } else { wide };

        let before = cell.size();
        ui.root().layout().width(500.0);
        assert!(ui.settle() && cell.size() != before, "the cells follow the root");
        harness::case(&format!("The root of {count} elements changes its width, and all follow"), 1, || {
            ui.root().layout().width(turn(400.0, 500.0));
            ui.settle()
        });
        harness::case(&format!("One of {count} elements changes its width"), 1, || {
            cell.layout().width(turn(10.0, 20.0));
            ui.settle()
        });
        harness::case(&format!("A frame of {count} elements in which nothing changed"), 1, || ui.frame(now));
    }
}
