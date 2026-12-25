//! `UITemplateElement` — a template as a part of another UI.
//!
//! In Java it asks `UIResource.INSTANCE` for the template and loads it into itself, for which it takes the
//! registry of elements. An element has no registry here, and the one that has it is who registered this.
//! So [`Game::template`](super::Game::template) gives the template as a UI that is made already, and this
//! takes what is in that.
//!
//! What the template says are defaults, so that whatever is said about the element itself comes on top.
//!
//! # Deviations
//!
//! - The stylesheets of the template are [local ones](UIElement::add_local_stylesheet) of the element. In
//!   Java their rules are looked up once, and what is `:hover` in them never happens.
//! - The element keeps the id it has, and gets that of the template only without one.
//! - A template that is not there leaves the element empty, and is remembered: with the next
//!   [`UITemplateElement::reload`] it may be.

use std::cell::RefCell;

use serde_json::json;

use super::super::style::engine::{Style, StyleOrigin, Stylesheet};
use super::super::widget::{UI, UIElement, Widget};
use super::{Own, Toolkit, row, saved_text};
use crate::configurator::core::{ConfiguratorGroup, Editor};
use crate::utils::data::CompoundTag;
use crate::utils::xml::Element;

/// `UITemplateElement`.
pub struct UITemplateElement {
    kit: Toolkit,
    own: Own,
    /// Empty for none.
    path: RefCell<String>,
    /// `styleRules`.
    sheets: RefCell<Vec<Stylesheet>>,
    /// The classes it has from the template.
    classes: RefCell<Vec<String>>,
}

impl UITemplateElement {
    /// `new UITemplateElement()`, without a template.
    pub fn new(kit: &Toolkit) -> Self {
        Self {
            kit: kit.clone(),
            own: Own::default(),
            path: RefCell::default(),
            sheets: RefCell::default(),
            classes: RefCell::default(),
        }
    }

    /// `getPath`. Empty for none.
    pub fn path(&self) -> String {
        self.path.borrow().clone()
    }

    /// `setTemplate` — becomes the template of that path, or nothing for an empty one. False when there is
    /// none, or this is in that template itself.
    pub fn set_path(&self, path: &str) -> bool {
        if *self.path.borrow() == path {
            return true;
        }
        self.path.replace(path.to_owned());
        self.reload()
    }

    /// `loadTemplate` — the same for the path it has, after the template changed.
    pub fn reload(&self) -> bool {
        let Some(own) = self.own.get() else {
            return false;
        };
        own.clear_children();
        for sheet in self.sheets.take() {
            own.remove_local_stylesheet(&sheet);
        }
        for class in self.classes.take() {
            own.remove_class(&class);
        }
        let defaults = Style::new(own.style_bag().clone()).at(StyleOrigin::Default);
        defaults.load_json(&CompoundTag::new());
        let path = self.path();
        if path.is_empty() {
            return true;
        }
        let loading = &self.kit.loading;
        if loading.borrow().contains(&path) {
            // It is in itself. Java logs an error.
            return false;
        }
        loading.borrow_mut().push(path.clone());
        let ui = self.kit.game.template(&path);
        loading.borrow_mut().pop();
        let Some(UI {
            root, stylesheets, ..
        }) = ui
        else {
            return false;
        };
        defaults.load_json(&Style::new(root.style_bag().clone()).to_json());
        if own.id().is_empty() {
            own.set_id(&root.id());
        }
        let mut classes = root.classes();
        classes.retain(|class| !own.has_class(class));
        for class in &classes {
            own.add_class(class);
        }
        self.classes.replace(classes);
        for sheet in &stylesheets {
            own.add_local_stylesheet(sheet.clone());
        }
        self.sheets.replace(stylesheets);
        for child in root.children() {
            own.add_child(&child);
            child.mark_as_internal();
        }
        true
    }
}

impl Widget for UITemplateElement {
    fn element_name(&self) -> &str {
        "template"
    }

    fn init(&self, element: &UIElement) {
        self.own.set(element);
    }

    fn build_configurator(&self, element: &UIElement, father: &mut ConfiguratorGroup) {
        father.add(row::<Self, String>(
            element,
            ("ui_template", Editor::Text),
            String::new(),
            Self::path,
            |own, path| {
                own.set_path(&path);
            },
        ));
    }

    fn save(&self) -> CompoundTag {
        let path = self.path();
        let has_path = !path.is_empty();
        let entry = has_path.then(|| ("path".to_owned(), json!(path)));
        entry.into_iter().collect()
    }

    fn load(&self, _: &UIElement, saved: &CompoundTag) {
        self.set_path(saved_text(saved, "path"));
    }

    /// `path`.
    fn load_xml(&self, _: &UIElement, xml: &Element) {
        if let Some(path) = xml.attribute("path") {
            self.set_path(path);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::cell::OnceCell;
    use std::rc::Rc;

    use serde_json::Value;

    use super::super::fixture::{Bench, TemplateMaker, of};
    use super::*;
    use crate::gui::ui::style::values::Texture;
    use crate::gui::ui::template::UITemplate;
    use crate::gui::ui::widget::ElementRegistry;
    use crate::gui::ui::widget::fixture::restyle;

    /// A bench whose game has templates: `card`, with a title in it, `deck` with two of those, and `loop`,
    /// which has itself in it.
    fn bench() -> Bench {
        let bench = Bench::new();
        let registry: Rc<OnceCell<ElementRegistry>> = Rc::default();
        let mut elements = ElementRegistry::new(Rc::clone(bench.kit.elements.properties()));
        assert!(bench.tools.register(&mut elements));
        assert!(registry.set(elements).is_ok());
        let make: TemplateMaker = Rc::new(move |path| {
            let file = match path {
                "card" => json!({
                    "template": {
                        "id": "card", "classes": ["box"],
                        "inline": { "width": "40px", "height": "30px" },
                        "children": [{ "index": 0, "type": "label", "data": {
                            "id": "title", "text": { "text": "a card" }
                        } }],
                    },
                    "builtin_styles": "#title { height: 7; } .box { opacity: 0.5; }",
                }),
                "deck" => json!({ "template": { "children": [
                    { "index": 0, "type": "template", "data": { "path": "card", "id": "a" } },
                    { "index": 1, "type": "template", "data": { "path": "card", "id": "b" } },
                ] } }),
                "loop" => json!({ "template": { "children": [
                    { "index": 0, "type": "element", "data": { "id": "before" } },
                    { "index": 1, "type": "template", "data": { "path": "loop", "id": "again" } },
                ] } }),
                _ => return None,
            };
            let template: UITemplate = serde_json::from_value(file).unwrap();
            let sheets = Default::default();
            Some(template.create_ui(registry.get()?, &sheets))
        });
        bench.game.templates.replace(Some(make));
        bench
    }

    #[test]
    fn it_becomes_what_the_template_says_with_its_own_on_top() {
        let bench = bench();
        let element = bench.load(r#"<template path="card" style="width: 50"/>"#);
        let ui = bench.show(&element);
        assert_eq!((&*element.id(), element.has_class("box")), ("card", true));
        assert_eq!(element.size().to_array(), [50.0, 30.0]);
        assert_eq!(element.style().opacity(), 0.5);
        let title = element.find("title").unwrap();
        assert!(title.is_internal());
        assert_eq!(title.size().y, 7.0, "by the stylesheet of the template");

        let own = of::<UITemplateElement>(&element);
        assert!(own.set_path(""));
        ui.settle();
        assert!(element.children().is_empty() && !element.has_class("box"));
        assert_eq!((element.size().x, element.style().opacity()), (50.0, 1.0));
        assert!(!own.set_path("nowhere"));
        assert_eq!(own.path(), "nowhere");
    }

    #[test]
    fn a_file_says_where_the_template_is_and_what_became_of_it() {
        let bench = bench();
        let element = bench.load(r#"<template path="card" id="mine"/>"#);
        let title = element.find("title").unwrap();
        restyle(&title, "background: #ff000007");
        let saved = element.encode();
        assert_eq!(saved["data"]["path"], "card");
        assert_eq!(saved["data"]["children"], Value::Null);
        let copy = bench.copy(&element);
        bench.show(&copy);
        assert_eq!((&*copy.id(), copy.children().len()), ("mine", 1));
        let title = copy.find("title").unwrap();
        let color = Texture::fill(0xff00_0007_u32 as i32);
        assert_eq!(title.style().background(), color);
        // An undo to before there was one.
        copy.load(&CompoundTag::new(), &bench.kit.elements);
        assert!(copy.children().is_empty());
    }

    #[test]
    fn templates_are_in_templates_but_not_in_themselves() {
        let bench = bench();
        let deck = bench.load(r#"<template path="deck"/>"#);
        assert_eq!(deck.select("#title").len(), 2);
        let ids: Vec<_> = deck.children().iter().map(UIElement::id).collect();
        assert_eq!(ids, ["a".into(), "b".into()]);

        let element = bench.load(r#"<template path="loop"/>"#);
        assert!(element.find("before").is_some());
        let again = element.find("again").unwrap();
        assert!(again.children().is_empty());
        assert!(
            of::<UITemplateElement>(&element).reload(),
            "nothing is stuck"
        );
    }
}
