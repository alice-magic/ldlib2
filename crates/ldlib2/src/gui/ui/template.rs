//! `gui.ui.UITemplate` — a screen as a file: its elements, its styles, and which stylesheets it uses.
//!
//! [`UITemplate`] is what the UI editor saves. The XML form, written by hand, is
//! [`UI::from_xml`](super::widget::UI::from_xml).
//!
//! # How deep a template may be
//!
//! `serde_json` stops reading text at 128 levels, and an element takes three of them, so a file with
//! more than 42 elements inside of each other is written and cannot be read again. Its
//! `unbounded_depth` feature lifts that, and [`MAX_DEPTH`](super::widget::MAX_DEPTH) then holds.
//!
//! # What was dropped
//!
//! - `STREAM_CODEC` sends the same fields but `hud`, which the client has no use for. There is one
//!   form here, and `hud` is left out of it when false.
//! - The `CreateUI` event let other mods change a UI that was just made. [`UITemplate::create_ui`]
//!   returns it, and whoever has listeners asks them.
//! - `missing()`, the word "Missing" in red. It is a `Label`, which comes with the elements.
//!
//! # Deviations
//!
//! - The parsed built-in styles are not kept. In Java `copyStylesFrom` forgets to drop them, and the
//!   copy goes on with its old ones.
//! - A location in `stylesheets` that is none makes the Java refuse the file. Here there is no sheet by
//!   that name, like for one that was deleted.

use serde::{Deserialize, Serialize};

use super::style::engine::{Stylesheet, StylesheetManager};
use super::widget::{ElementRegistry, Plain, UI, UIElement};
use crate::utils::data::CompoundTag;

/// `UITemplate`. Its serde form is the one of `CODEC`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct UITemplate {
    /// `data` — the root, as [`UIElement::save`] has it.
    #[serde(rename = "template")]
    pub data: CompoundTag,
    /// `builtinStyles` — LSS of its own. Blank is none.
    #[serde(default, skip_serializing_if = "is_blank")]
    pub builtin_styles: String,
    /// `stylesheets`, by location.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub stylesheets: Vec<String>,
    /// `hud` — edited as a HUD: the editor shows it over the game, at the size of the screen.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub hud: bool,
}

fn is_blank(text: &str) -> bool {
    text.trim().is_empty()
}

impl UITemplate {
    /// `UITemplate.of(root, stylesheets)` — what is in `root` now.
    pub fn of(root: &UIElement, stylesheets: Vec<String>) -> Self {
        Self {
            data: root.save(),
            stylesheets,
            ..Self::default()
        }
    }

    /// `copyStylesFrom`.
    pub fn copy_styles_from(&mut self, other: &Self) {
        self.builtin_styles.clone_from(&other.builtin_styles);
        self.stylesheets.clone_from(&other.stylesheets);
    }

    /// `getAllStylesheets` — its own, then those `sheets` has. Between two rules that match as well, the
    /// one read last wins, and its own are read here.
    pub fn all_stylesheets(
        &self,
        elements: &ElementRegistry,
        sheets: &StylesheetManager,
    ) -> Vec<Stylesheet> {
        let builtin = (!is_blank(&self.builtin_styles)).then(|| {
            let sheet = Stylesheet::parse(elements.properties(), &self.builtin_styles);
            sheet.set_name("builtin");
            sheet
        });
        let named = self.stylesheets.iter().filter_map(|name| sheets.get(name));
        builtin.into_iter().chain(named).collect()
    }

    /// `createUI`. `initUI(root)`, for a root there already is, is [`UIElement::load`] of
    /// [`Self::data`].
    pub fn create_ui(&self, elements: &ElementRegistry, sheets: &StylesheetManager) -> UI {
        let root = UIElement::new(elements.properties(), Plain);
        root.load(&self.data, elements);
        UI::new(root, self.all_stylesheets(elements, sheets))
    }
}

#[cfg(test)]
mod tests {
    use super::super::widget::ModularUI;
    use super::super::widget::fixture::{Kit, boxes};
    use super::*;
    use crate::math::Size;
    use serde_json::{Value, from_value, json, to_value};
    use std::time::Instant;

    #[test]
    fn a_template_is_a_file_with_the_names_java_gave_it() {
        let file = json!({
            "template": { "id": "root", "classes": ["wide"] },
            "builtin_styles": ".wide { width: 9; }",
            "stylesheets": ["ldlib2:lss/mc.lss"],
            "hud": true,
        });
        let template: UITemplate = from_value(file.clone()).unwrap();
        assert_eq!(template.data["id"], "root");
        assert!(template.hud);
        assert_eq!(to_value(&template).unwrap(), file);

        let least: UITemplate = from_value(json!({ "template": {} })).unwrap();
        assert_eq!(least, UITemplate::default());
        assert_eq!(to_value(&least).unwrap(), json!({ "template": {} }));
        let blank = UITemplate {
            builtin_styles: " \n".to_owned(),
            ..UITemplate::default()
        };
        assert_eq!(to_value(&blank).unwrap(), json!({ "template": {} }));
        for broken in [json!({}), json!({ "template": [] }), json!(null)] {
            assert!(from_value::<UITemplate>(broken).is_err());
        }
    }

    #[test]
    fn a_template_becomes_the_ui_it_was_made_of() {
        let mut kit = Kit::new();
        let sheet = |lss: &str| Stylesheet::parse(kit.elements.properties(), lss);
        let (tall, wide) = (
            sheet("#a { height: 6; width: 1; }"),
            sheet("#b { width: 40; }"),
        );
        kit.sheets.register_builtin("ldlib2:lss/tall.lss", tall);
        kit.sheets.register_builtin("ldlib2:lss/wide.lss", wide);
        let root = kit.element("root", "width: 50; height: 20");
        kit.child(&root, "a", "");
        kit.child(&root, "b", "height: 5");

        let names = ["ldlib2:lss/tall.lss", "ldlib2:lss/gone.lss"].map(str::to_owned);
        let mut template = UITemplate::of(&root, names.to_vec());
        template.builtin_styles = "#a { width: 30; }".to_owned();
        let run = |template: &UITemplate| {
            let ui = template.create_ui(&kit.elements, &kit.sheets);
            assert_eq!(ui.stylesheets[0].name(), "builtin");
            let ui = ModularUI::new(ui, Instant::now());
            ui.init(Size::of(50, 20));
            boxes(&ui.elements())
        };
        assert_eq!(
            run(&template),
            ["root: 0 0 50 20", "a: 0 0 30 6", "b: 0 6 50 5"],
            "its own styles win a tie"
        );

        let mut other = UITemplate::of(&root, vec!["ldlib2:lss/wide.lss".to_owned()]);
        other.builtin_styles = "#a { width: 20; }".to_owned();
        template.copy_styles_from(&other);
        assert_eq!(
            run(&template),
            ["root: 0 0 50 20", "a: 0 0 20 0", "b: 0 0 40 5"]
        );
        // The template is a copy of the elements, and not the elements.
        root.clear_children();
        assert_eq!(template.data["children"].as_array().map(Vec::len), Some(2));
    }

    #[test]
    fn loading_a_template_over_a_root_replaces_what_is_in_it() {
        let kit = Kit::new();
        let source = kit.element("source", "width: 5");
        kit.child(&source, "child", "");
        let template = UITemplate::of(&source, Vec::new());
        let root = kit.element("root", "height: 5");
        kit.child(&root, "old", "");
        root.load(&template.data, &kit.elements);
        assert_eq!(UITemplate::of(&root, Vec::new()), template);
        let inline: &Value = &template.data["inline"];
        assert_eq!(inline, &json!({ "width": "5px" }));
    }
}
