//! `gui.editor` — the editor for UIs: a screen as it will be, and what it is made of beside it.
//!
//! There are two ways to write a UI down, and one editor for each of them. A [`UITemplate`] is edited by hand
//! and mouse, in a [`TemplateView`]. An XML file is text, and [`XmlView`] shows what becomes of it. Both are
//! views of the [`Editor`] there is, which knows about files, layouts and undo.
//!
//! | File | Java |
//! |---|---|
//! | here | `UIEditor` |
//! | [`project`] | `UIXmlProject`, `UIXmlProjectType` |
//! | [`xml`] | `UIXmlView` |
//! | [`template`] | `UIEditorView` |
//! | [`hierarchy`] | `UIHierarchy`, `UITreeNode` |
//! | [`canvas`] | `UICanvas`, `ModularUIPreview` with its `SelectionBox` |
//!
//! # A UI in a UI
//!
//! What is edited runs while it is edited, in a [`ModularUI`](crate::gui::ui::widget::ModularUI) of its own. The
//! two never mix: a stylesheet of the editor does not reach into it, and a drag in it is not one of the editor's.
//! [`canvas`] is where one is in the other, and [`Painter`](crate::client::paint::Painter) draws both.
//!
//! # What was dropped
//!
//! - `requestMenu`, a command the client sends to its own server to open the editor.
//! - `createNewEditorInstance`: see [`EditorWindow`](crate::editor::ui::window::EditorWindow).

pub mod canvas;
pub mod hierarchy;
pub mod project;
pub mod template;
pub mod xml;

use std::cell::RefCell;
use std::rc::Rc;

use taffy::{AlignContent, FlexDirection};

use self::project::{XmlProjectType, xml_of};
use self::template::TemplateView;
use self::xml::XmlView;
use crate::client::capture::GameFrame;
use crate::editor::resource::library::OpenResource;
use crate::editor::ui::View;
use crate::editor::ui::dock::{BOTTOM, CENTER, LayoutNode, Place, RIGHT};
use crate::editor::ui::shell::{Editor, EditorOptions, ProjectEvent};
use crate::gui::ui::elements::controls::{Button, Toggle};
use crate::gui::ui::elements::keywords::Axis;
use crate::gui::ui::elements::skin::{RECT_SOLID, icon, texture};
use crate::gui::ui::elements::text::Text;
use crate::gui::ui::elements::{Bindable, Toolkit, bind_source};
use crate::gui::ui::style::engine::StylesheetManager;
use crate::gui::ui::style::properties::PropertyRegistry as P;
use crate::gui::ui::style::values::{Length, Texture};
use crate::gui::ui::template::UITemplate;
use crate::gui::ui::widget::{ElementRegistry, Plain, UI, UIElement, XmlLoader};
use crate::utils::xml::Element;

const FULL: Length = Length::Percent(100.0);
/// `ColorPattern.GRAY`, on the icon of what is off.
const OFF: &str = "#ff666666";

/// What it takes to make the UIs that are edited: [`Client::editor_tools`](crate::client::Client::editor_tools)
/// has them.
#[derive(Clone)]
pub struct EditorTools {
    /// To make the editor's own elements with.
    pub kit: Toolkit,
    /// The elements a UI can have.
    pub elements: Rc<RefCell<ElementRegistry>>,
    /// The stylesheets there are.
    pub sheets: Rc<RefCell<StylesheetManager>>,
    /// The game behind a HUD.
    pub game: Rc<GameFrame>,
}

impl EditorTools {
    /// `UI.of(XmlUtils.loadXml(…))`. `None` for a text that is no XML.
    pub fn load_xml(&self, xml: &str) -> Option<UI> {
        let (elements, sheets) = (self.elements.borrow(), self.sheets.borrow());
        let loader = XmlLoader {
            elements: &elements,
            sheets: &sheets,
        };
        Element::parse(xml).map(|document| UI::from_xml(&document, &loader))
    }

    /// `template.createUI()`.
    pub fn create_ui(&self, template: &UITemplate) -> UI {
        template.create_ui(&self.elements.borrow(), &self.sheets.borrow())
    }

    /// The bar over a view: what is on its left, in its middle and on its right.
    fn header(&self, parts: [Vec<UIElement>; 3]) -> UIElement {
        let header = self.kit.part("__ui-editor-view_header__");
        let layout = header.layout();
        layout.width(FULL).height(16.0).padding_all(1.0);
        layout.flex_direction(FlexDirection::Row);
        header.style().set_background(texture(RECT_SOLID));
        header.style().set_overflow_visible(false);
        for (index, part) in parts.into_iter().enumerate() {
            let group = self.kit.element(Plain);
            let layout = group.layout();
            layout.flex_direction(FlexDirection::Row).height(FULL);
            if index != 1 {
                layout.flex(Some(1.0));
            }
            if index == 2 {
                layout.justify_content(Some(AlignContent::FlexEnd));
            }
            part.iter().for_each(|element| {
                group.add_child(element);
            });
            header.add_child(&group);
        }
        header
    }

    /// A button that is only an icon.
    fn tool(&self, name: &str, tip: &str, run: impl Fn() + 'static) -> UIElement {
        let button = self.kit.element(Button::new(&self.kit));
        button.layout().width(14.0).height(FULL);
        button.style().set_tooltips(vec![tip.to_owned()]);
        if let Some(own) = button.widget::<Button>() {
            own.show_text(false).add_icon(icon(name), true);
            own.on_click(move |_| run());
        }
        button
    }

    /// A switch that is only an icon, gray while it is off. `is_on` is asked in every tick.
    fn switch(
        &self,
        icons: [Texture; 2],
        tip: &str,
        is_on: impl Fn() -> bool + 'static,
        set: impl Fn(bool) + 'static,
    ) -> UIElement {
        let element = self.kit.element(Toggle::new(&self.kit));
        element.layout().padding_all(0.0).height(FULL);
        element.layout().aspect_ratio(Some(1.0));
        element.style().set_tooltips(vec![tip.to_owned()]);
        let [off, on] = icons;
        element.style().set(P::UNMARK_BACKGROUND, off);
        element.style().set(P::MARK_BACKGROUND, on);
        if let Some(own) = element.widget::<Toggle>() {
            own.show_text(false).set_value(is_on(), false);
            own.on_change(move |is_on| set(*is_on));
        }
        bind_source::<Toggle>(&element, is_on);
        element
    }

    /// `Icons.….copy().setColor(GRAY)`, and the icon as it is.
    fn both(name: &str) -> [Texture; 2] {
        let off = format!("icon({name}) color({OFF})");
        [texture(&off), icon(name)]
    }
}

/// `UIEditor.WINDOW_ID`.
pub const WINDOW_ID: &str = "ldlib2:ui_editor";

/// `new UIEditor()` — the options of an editor for UIs: it opens XML files, and has no pane on the left.
pub fn options(options: EditorOptions) -> EditorOptions {
    let split = |axis, share, first, second| LayoutNode::split(axis, share, first, second);
    let work = split(
        Axis::Vertical,
        75.0,
        LayoutNode::pane(CENTER),
        LayoutNode::pane(BOTTOM),
    );
    let mut project_types = options.project_types;
    project_types.push(Rc::new(XmlProjectType));
    EditorOptions {
        layout: split(Axis::Horizontal, 80.0, work, LayoutNode::pane(RIGHT)),
        project_types,
        ..options
    }
}

/// `UIXmlProject.onLoad` and `onClosed` — shows every XML project that is opened in the editor, for as long as
/// it is.
pub fn install(editor: &Editor, tools: &EditorTools) {
    let (tools, shown) = (tools.clone(), RefCell::new(None));
    editor.on_project(move |editor, open, event| {
        if open.kind.name() != project::NAME {
            return;
        }
        match event {
            ProjectEvent::Opened => {
                let mut around = editor.area.ancestors();
                let own = around.find(|around| around.widget::<Editor>().is_some());
                let own = own.map(|own| own.downgrade()).unwrap_or_default();
                let view = XmlView::new(&tools, &xml_of(&**open.project.borrow()), own);
                let element = tools.kit.element(view);
                let shown_as = open.file.as_ref().and_then(|file| file.file_name());
                let title = shown_as.map(|name| name.to_string_lossy().into_owned());
                let view = View {
                    title: title.map(|title| {
                        let title: Rc<dyn Fn() -> Text> =
                            Rc::new(move || Text::literal(title.as_str()));
                        title
                    }),
                    ..View::new("editor.view.ui_xml_editor", icon("xml"), &element)
                };
                shown.replace(Some(editor.add_view(view, Place::new(CENTER))));
            }
            ProjectEvent::Closed => {
                if let Some(view) = shown.take() {
                    editor.remove_view(view);
                }
            }
        }
    });
}

/// `UIResourceProviderContainer.openEditor` — a view on a UI among the resources, for
/// [`ResourceHost::open_view`](crate::editor::resource::actions::ResourceHost::open_view). Saving writes the
/// resource. `None` when it is no template any more.
pub fn template_view(tools: &EditorTools, resource: &OpenResource) -> Option<View> {
    let template: UITemplate = serde_json::from_value((*resource.value()?).clone()).ok()?;
    let element = tools.kit.element(TemplateView::new(tools));
    let own = element.widget::<TemplateView>()?;
    let target = resource.clone();
    own.load(&template, move |template| {
        let saved = serde_json::to_value(template);
        saved.is_ok_and(|saved| target.save(saved).is_ok())
    });
    let (named, view) = (resource.clone(), element.downgrade());
    let title = move || {
        let view = view.upgrade();
        let view = view.as_ref().and_then(UIElement::widget::<TemplateView>);
        let is_dirty = view.is_some_and(TemplateView::is_dirty);
        let mark = if is_dirty { " *" } else { "" };
        Text::literal(format!("{}{mark}", named.title()))
    };
    Some(View {
        title: Some(Rc::new(title)),
        can_close: true,
        ..View::new("editor.view.ui_editor", icon("widget_basic"), &element)
    })
}

/// An editor's tools, for the tests of this package.
#[cfg(test)]
pub(crate) mod fixture {
    use super::*;
    use crate::client::Client;
    use crate::client::fixture::client;
    use crate::math::Size;

    /// The tools of a client, whose screen is 100 by 100 units.
    pub fn tools() -> (Client, EditorTools) {
        let client = client();
        let tools = client.editor_tools();
        tools.game.set_screen(Size::of(100, 100));
        (client, tools)
    }
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use super::fixture::tools;
    use super::*;
    use crate::editor::ui::store::tests::scratch;
    use crate::gui::ui::elements::fixture::of;
    use crate::gui::ui::elements::text_area::TextArea;
    use crate::gui::ui::widget::ModularUI;
    use crate::math::Size;

    #[test]
    fn an_xml_project_is_shown_while_it_is_open() {
        let (_client, tools) = tools();
        let (store, _, _scope) = scratch();
        let options = options(EditorOptions::new("ui", store));
        let kind = Rc::clone(&options.project_types[0]);
        let element = tools.kit.element(Editor::new(&tools.kit, options));
        let ui = ModularUI::new(UI::new(element.clone(), Vec::new()), Instant::now());
        ui.init(Size::of(400, 300));
        let editor = of::<Editor>(&element);
        install(editor, &tools);
        let before = editor.all_views().len();
        editor.load_project(&kind, kind.new_project(), None);
        ui.settle();
        let views = element.flatten();
        let view = views.iter().find_map(UIElement::widget::<XmlView>).unwrap();
        assert!(view.preview().unwrap().find("title").is_none());
        let code = of::<TextArea>(&view.code).value().join("\n");
        assert!(code.contains("click me!"));

        // What is typed is what is saved.
        let xml = "<ldlib2-ui><root id=\"mine\"/></ldlib2-ui>";
        of::<TextArea>(&view.code).set_value(vec![xml.to_owned()], true);
        let open = editor.project().unwrap();
        assert_eq!(xml_of(&**open.project.borrow()), xml);
        assert_eq!(&*view.preview().unwrap().root().id(), "mine");
        assert!(editor.is_project_dirty());

        editor.close_project(None);
        assert_eq!(editor.all_views().len(), before + 1, "it was asked about");
    }

    #[test]
    fn a_view_that_was_closed_is_not_held_by_what_was_in_it() {
        let (client, tools) = tools();
        let panel = UITemplate {
            hud: true,
            ..UITemplate::of(&tools.kit.element(Plain), Vec::new())
        };
        let template = tools.kit.element(TemplateView::new(&tools));
        of::<TemplateView>(&template).load(&panel, |_| true);
        let xml = "<ui><root><button/></root></ui>";
        let text = tools
            .kit
            .element(XmlView::new(&tools, xml, Default::default()));
        for element in [template, text] {
            element.layout().width(FULL).height(FULL);
            let ui = client.run(UI::new(element.clone(), Vec::new()), Instant::now());
            ui.init(Size::of(400, 300));
            if let Some(view) = element.widget::<TemplateView>() {
                let hierarchy = of::<hierarchy::Hierarchy>(&view.hierarchy);
                assert!(hierarchy.add("button") && view.undo() && view.redo());
                assert!(hierarchy.focus(&view.preview().unwrap().root().children()[0]));
                view.set_hud(false);
                view.simulate(true);
            } else {
                of::<XmlView>(&element).simulate(true);
            }
            ui.tick();
            ui.frame(Instant::now());
            let parts: Vec<_> = element.flatten().iter().map(UIElement::downgrade).collect();
            drop((element, ui));
            let held: Vec<_> = parts.iter().filter_map(|part| part.upgrade()).collect();
            assert_eq!(held, []);
        }
    }

    #[test]
    fn every_icon_there_is() {
        for name in [
            "xml",
            "play",
            "stop",
            "screen",
            "page_fit",
            "information",
            "down_arrow_no_bar",
        ] {
            assert_ne!(icon(name), Texture::default(), "{name}");
            let [off, on] = EditorTools::both(name);
            assert!(off != on && off != Texture::default(), "{name}");
        }
    }
}
