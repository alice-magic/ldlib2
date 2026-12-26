//! `test.ui` — a UI to see that the library works: a panel with a label, a slider, a button and a text
//! field, styled by `assets/ldlib2/lss/dusk.lss`, one of the themes LDLib2 ships.
//!
//! It is there twice, over one [`Values`]: as a layer of the HUD, where it cannot be clicked, and as the screen
//! `/ldlib2_screen_test panel` opens, where it can.
//!
//! The text field is there for the keyboard. A field can be clicked without one, so nothing else on the panel
//! would show whether typing arrived.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use ldlib2::client::Client;
use ldlib2::gui::ui::elements::controls::Button;
use ldlib2::gui::ui::elements::range::RangeBar;
use ldlib2::gui::ui::elements::text::{Text, TextElement};
use ldlib2::gui::ui::elements::text_field::TextField;
use ldlib2::gui::ui::elements::{Bindable, bind_source};
use ldlib2::gui::ui::widget::UI;

/// What the screen test is called.
pub const NAME: &str = "panel";

/// Where in the window the panel is.
#[derive(Clone, Copy)]
pub enum Place {
    /// In the corner up left, out of the way.
    Corner,
    /// In the middle.
    Middle,
}

/// What the panel shows, and changes.
#[derive(Clone, Default)]
pub struct Values {
    volume: Rc<Cell<f32>>,
    presses: Rc<Cell<u32>>,
    typed: Rc<RefCell<String>>,
}

/// The document of the panel.
fn document(place: Place) -> String {
    let at = match place {
        Place::Corner => "align-items: flex-start",
        Place::Middle => "align-items: center; justify-content: center",
    };
    format!(
        r#"<ui>
            <stylesheet location="ldlib2:lss/dusk.lss"/>
            <root style="width: 100%; height: 100%; padding-all: 6; {at}">
                <element class="panel_bg" style="width: 150">
                    <label>LDLib2 in Rust</label>
                    <label id="volume"/>
                    <slider-horizontal id="slider" min-value="0" max-value="100"/>
                    <button id="button" text="Press me"/>
                    <label id="presses"/>
                    <text-field id="field" style="width: 130"/>
                    <label id="typed"/>
                </element>
            </root>
        </ui>"#
    )
}

/// Makes the panel. `None` when the document does not have what it should, which the test below rules out.
pub fn make(client: &Client, values: &Values, place: Place) -> Option<UI> {
    let ui = client.load_ui(&document(place))?;
    let find = |id| ui.root.find(id);
    let Values {
        volume,
        presses,
        typed,
    } = values.clone();
    let shown = Rc::clone(&volume);
    bind_source::<TextElement>(&find("volume")?, move || {
        Text::literal(format!("Volume: {:.0}", shown.get()))
    })?;
    let count = Rc::clone(&presses);
    bind_source::<TextElement>(&find("presses")?, move || {
        Text::literal(format!("Pressed {} times", count.get()))
    })?;
    let slider = find("slider")?;
    let shown = Rc::clone(&volume);
    bind_source::<RangeBar>(&slider, move || shown.get())?;
    let slider = slider.widget::<RangeBar>()?;
    slider.on_change(move |value| volume.set(*value));
    let button = find("button")?;
    button
        .widget::<Button>()?
        .on_click(move |_| presses.set(presses.get() + 1));
    // The field writes into `typed`, and the label under it reads that back. A field's own text would do
    // for the screen, but the HUD copy cannot be clicked, so the label is what proves typing arrived.
    let heard = Rc::clone(&typed);
    find("field")?.widget::<TextField>()?.on_change(move |text| {
        *heard.borrow_mut() = text.clone();
    });
    let said = Rc::clone(&typed);
    bind_source::<TextElement>(&find("typed")?, move || {
        Text::literal(format!("Typed: {}", said.borrow()))
    })?;
    Some(ui)
}
