//! `UIXmlView` — an XML file as text, and beside it the UI it is.
//!
//! What is typed is in the project at once, and the UI is made anew from it. While it is no XML there is none. The
//! file follows: the project is saved a moment later, and when something else writes the file, the text here is
//! that.
//!
//! # Deviations
//!
//! - The file is looked at for what is in it, and not for when it was written. So one that was only touched changes
//!   nothing, and neither does one this wrote itself.
//! - Another project of the same file is not the business of this one. In Java it is saved here too.

use std::cell::{Cell, RefCell};
use std::fs;

use taffy::FlexDirection;

use super::canvas::{UiCanvas, UiPreview};
use super::project::{NAME, set_xml, xml_of};
use super::{EditorTools, FULL};
use crate::editor::ui::shell::{Editor, OpenProject};
use crate::gui::ui::elements::code::Language;
use crate::gui::ui::elements::container::SplitView;
use crate::gui::ui::elements::graph_view::GraphView;
use crate::gui::ui::elements::keywords::Axis;
use crate::gui::ui::elements::text_area::TextArea;
use crate::gui::ui::elements::{Bindable, Own, method, set_displayed};
use crate::gui::ui::widget::{EventKind, ModularUI, Plain, UIElement, WeakUIElement, Widget};
use crate::math::Size;
use crate::utils::clock;

/// How many ticks go by between two looks at the file.
const TICKS: u64 = 10;

/// The canvas and what is in its place while nothing is tried, in both views of this package.
pub(super) struct Stage {
    /// `canvas`, a [`UiCanvas`].
    pub canvas: UIElement,
    /// `editor`.
    pub editor: UIElement,
    /// `graphView`, a [`GraphView`] with the preview in it.
    pub graph: UIElement,
    /// `modularUIPreview`, a [`UiPreview`].
    pub preview: UIElement,
}

impl Stage {
    pub fn new(tools: &EditorTools) -> Self {
        let kit = &tools.kit;
        let canvas = kit.element(UiCanvas::new(tools));
        canvas.add_class("__ui-editor-view_canvas__");
        canvas.layout().width(FULL).flex(Some(1.0));
        set_displayed(&canvas, false);
        let editor = kit.part("__ui-editor-view_editor__");
        let layout = editor.layout();
        layout.width(FULL).flex(Some(1.0));
        layout.flex_direction(FlexDirection::Row);
        let graph = kit.element(GraphView::new(kit));
        graph.add_class("__ui-editor-view_graph-view__");
        graph.layout().width(FULL).height(FULL);
        let preview = kit.element(UiPreview::new(tools));
        if let Some(view) = graph.widget::<GraphView>() {
            view.content.add_child(&preview);
        }
        Self {
            canvas,
            editor,
            graph,
            preview,
        }
    }

    pub fn canvas(&self) -> Option<&UiCanvas> {
        self.canvas.widget()
    }

    pub fn preview(&self) -> Option<&UiPreview> {
        self.preview.widget()
    }

    /// `isSimulationRunning`.
    pub fn is_running(&self) -> bool {
        self.canvas().is_some_and(|canvas| canvas.ui().is_some())
    }

    /// Shows the canvas while something runs in it, and the editor while not.
    pub fn show(&self) {
        let is_running = self.is_running();
        set_displayed(&self.canvas, is_running);
        set_displayed(&self.editor, !is_running);
    }

    /// `stopSimulation`.
    pub fn stop(&self) {
        if let Some(canvas) = self.canvas() {
            canvas.stop();
        }
        self.show();
    }

    /// `fitPreview`.
    pub fn fit(&self) {
        if let Some((preview, view)) = self.preview().zip(self.graph.widget::<GraphView>()) {
            preview.fit(view);
        }
    }

    /// The size of the view, which a UI that is no HUD is previewed at.
    pub fn room(&self) -> Size {
        let room = self.graph.content_size();
        Size::of(room.x as i32, room.y as i32)
    }
}

/// `UIXmlView`. A widget.
pub struct XmlView {
    tools: EditorTools,
    own: Own,
    /// `xmlEditor`, a [`TextArea`].
    pub code: UIElement,
    stage: Stage,
    /// The editor its project is open in.
    editor: WeakUIElement,
    xml: RefCell<String>,
    /// `isXmlDirty`.
    is_dirty: Cell<bool>,
    /// What was in the file when it was last looked at.
    in_file: RefCell<String>,
}

impl XmlView {
    /// `new UIXmlView(project)`, for one with this text that is open in `editor`.
    pub fn new(tools: &EditorTools, xml: &str, editor: WeakUIElement) -> Self {
        let code = tools.kit.element(TextArea::code_editor(&tools.kit));
        code.add_class("__ui-editor-view_stylesheet-editor__");
        code.layout().width(FULL).height(FULL).padding_all(2.0);
        if let Some(area) = code.widget::<TextArea>() {
            area.set_language(Language::XML);
        }
        let own = Self {
            tools: tools.clone(),
            own: Own::default(),
            code,
            stage: Stage::new(tools),
            editor,
            xml: RefCell::default(),
            is_dirty: Cell::new(false),
            in_file: RefCell::new(xml.to_owned()),
        };
        own.load(xml);
        own
    }

    /// `getPreviewModularUI`. `None` while the text is no XML.
    pub fn preview(&self) -> Option<ModularUI> {
        self.stage.preview()?.ui()
    }

    /// `getCanvasModularUI` — the UI that is being tried.
    pub fn simulated(&self) -> Option<ModularUI> {
        self.stage.canvas()?.ui()
    }

    /// `loadXmlFromProject` — shows this text, in place of the one there is.
    pub fn load(&self, xml: &str) {
        self.show(xml);
        if let Some(area) = self.code.widget::<TextArea>() {
            area.set_value(xml.lines().map(str::to_owned).collect(), false);
        }
    }

    /// `loadXml`.
    fn show(&self, xml: &str) {
        self.xml.replace(xml.to_owned());
        let Some(preview) = self.stage.preview() else {
            return;
        };
        match self.tools.load_xml(xml) {
            Some(ui) => preview.load(ui, clock::now()),
            None => preview.clear(),
        }
    }

    /// `onXmlChanged`.
    fn on_typed(&self, lines: &[String]) {
        let xml = lines.join("\n");
        if *self.xml.borrow() == xml {
            return;
        }
        self.show(&xml);
        self.is_dirty.set(true);
        self.with_project(|_, open| set_xml(&mut **open.project.borrow_mut(), &xml));
    }

    /// Does something with the project this is of, while that is the one that is open.
    fn with_project(&self, run: impl FnOnce(&Editor, &OpenProject)) {
        let editor = self.editor.upgrade();
        let editor = editor.as_ref().and_then(UIElement::widget::<Editor>);
        let open = editor.and_then(Editor::project);
        if let Some((editor, open)) = editor.zip(open)
            && open.kind.name() == NAME
        {
            run(editor, &open);
        }
    }

    /// `startSimulation` and `stopSimulation`. Nothing starts while there is no UI.
    pub fn simulate(&self, does_run: bool) {
        if !does_run {
            self.stage.stop();
            return;
        }
        let ui = self.tools.load_xml(&self.xml.borrow());
        if let Some((ui, canvas)) = ui.zip(self.stage.canvas()) {
            canvas.start(ui, false, clock::now());
        }
        self.stage.show();
    }

    /// `screenTick` — saves what was typed, or reads what somebody else wrote.
    fn follow_file(&self) {
        self.with_project(|editor, open| {
            let Some(file) = &open.file else {
                return;
            };
            let is_ours = self.is_dirty.take();
            if is_ours {
                editor.save_project(None, false);
            }
            let Ok(written) = fs::read_to_string(file) else {
                return;
            };
            // Another than before, and not than the project: when that could not be saved, the file is as it was
            // and what was typed stays.
            let is_new = *self.in_file.borrow() != written;
            self.in_file.replace(written.clone());
            let now = xml_of(&**open.project.borrow());
            if is_new && !is_ours && written != now {
                set_xml(&mut **open.project.borrow_mut(), &written);
                self.load(&written);
            }
        });
    }
}

impl Widget for XmlView {
    fn element_name(&self) -> &str {
        "ui-xml-view"
    }

    fn init(&self, element: &UIElement) {
        self.own.set(element);
        element.add_class("__ui-editor-view__");
        let with = |run: fn(&Self)| {
            let own = element.downgrade();
            move || {
                let own = own.upgrade();
                if let Some(view) = own.as_ref().and_then(UIElement::widget::<Self>) {
                    run(view);
                }
            }
        };
        let (asked, set) = (element.downgrade(), element.downgrade());
        let run = self.tools.switch(
            [
                super::texture("icon(play) color(#ff33ff00)"),
                super::texture("icon(stop) color(#ffff0000)"),
            ],
            "UIEditor.simulation",
            move || {
                let own = asked.upgrade();
                let own = own.as_ref().and_then(UIElement::widget::<Self>);
                own.is_some_and(|own| own.stage.is_running())
            },
            move |does_run| {
                let own = set.upgrade();
                if let Some(own) = own.as_ref().and_then(UIElement::widget::<Self>) {
                    own.simulate(does_run);
                }
            },
        );
        let fit = self
            .tools
            .tool("page_fit", "GraphView.fit", with(|own| own.stage.fit()));
        let header = self.tools.header([Vec::new(), vec![run], vec![fit]]);

        let kit = &self.tools.kit;
        let split = kit.element(SplitView::new(kit, Axis::Horizontal));
        split.layout().width(FULL).height(FULL);
        if let Some(view) = split.widget::<SplitView>() {
            view.set_first(&self.code).set_second(&self.stage.graph);
            view.set_percentage(50.0);
        }
        self.stage.editor.add_child(&split);
        let body = kit.element(Plain);
        body.layout().width(FULL).flex(Some(1.0));
        for part in [&self.stage.canvas, &self.stage.editor] {
            body.add_child(part);
        }
        element.add_child(&header);
        element.add_child(&body);

        if let Some(area) = self.code.widget::<TextArea>() {
            let own = element.downgrade();
            area.on_change(move |lines| {
                let own = own.upgrade();
                if let Some(own) = own.as_ref().and_then(UIElement::widget::<Self>) {
                    own.on_typed(lines);
                }
            });
        }
        self.stage.graph.on(
            EventKind::LayoutChanged,
            method(element, |own: &Self, _| {
                if let Some(preview) = own.stage.preview() {
                    preview.resize(own.stage.room());
                }
            }),
        );
        element.on(
            EventKind::Tick,
            method(element, |own: &Self, event| {
                let ticks = event.current.ui().map_or(0, |ui| ui.ticks());
                if ticks.is_multiple_of(TICKS) {
                    own.follow_file();
                }
            }),
        );
    }
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use super::super::fixture::tools;
    use super::super::{install, options};
    use super::*;
    use crate::editor::ui::shell::EditorOptions;
    use crate::editor::ui::store::tests::scratch;
    use crate::gui::ui::elements::fixture::of;
    use crate::gui::ui::widget::UI;

    fn lines(xml: &str) -> Vec<String> {
        xml.lines().map(str::to_owned).collect()
    }

    #[test]
    fn a_text_that_is_no_xml_has_no_ui_and_the_next_has_one() {
        let (client, tools) = tools();
        let view = XmlView::new(
            &tools,
            "<ui><root id=\"a\"/></ui>",
            WeakUIElement::default(),
        );
        let element = tools.kit.element(view);
        element.layout().width(FULL).height(FULL);
        let own = of::<XmlView>(&element);
        let ui = client.run(UI::new(element.clone(), Vec::new()), Instant::now());
        ui.init(Size::of(300, 200));
        let id = || own.preview().map(|ui| ui.root().id().to_string());
        assert_eq!(id().as_deref(), Some("a"));
        // As large as the half it is in.
        assert_eq!(own.preview().unwrap().screen(), own.stage.room());
        assert!(own.stage.room().width > 100);
        let code = of::<TextArea>(&own.code);
        code.set_value(lines("<ui><root id=\"b\">"), true);
        assert_eq!(id(), None);
        own.simulate(true);
        assert!(own.simulated().is_none() && own.stage.editor.is_displayed());
        code.set_value(lines("<ui>\n<root id=\"b\"/>\n</ui>"), true);
        assert_eq!(id().as_deref(), Some("b"));

        own.simulate(true);
        ui.frame(Instant::now());
        let tried = own.simulated().unwrap();
        assert!(own.stage.canvas.is_displayed() && !own.stage.editor.is_displayed());
        assert_ne!(
            tried.root(),
            own.preview().unwrap().root(),
            "it is another one"
        );
        assert_eq!(tried.screen().width, 300, "all of the view");
        own.simulate(false);
        ui.settle();
        assert!(own.simulated().is_none() && own.stage.editor.is_displayed());
    }

    #[test]
    fn the_file_and_the_text_follow_each_other() {
        let (client, tools) = tools();
        let (store, folder, _scope) = scratch();
        let options = options(EditorOptions::new("ui", store));
        let element = tools.kit.element(Editor::new(&tools.kit, options));
        let ui = client.run(UI::new(element.clone(), Vec::new()), Instant::now());
        ui.init(Size::of(400, 300));
        let editor = of::<Editor>(&element);
        install(editor, &tools);
        let file = folder.join("a.xml");
        fs::create_dir_all(&folder).unwrap();
        fs::write(&file, "<ui><root id=\"a\"/></ui>").unwrap();
        assert!(editor.open_project(&file));
        ui.settle();
        let all = element.flatten();
        let view = all.iter().find_map(UIElement::widget::<XmlView>).unwrap();
        let code = of::<TextArea>(&view.code);
        let wait = || (0..TICKS).for_each(|_| ui.tick());

        code.set_value(lines("<ui><root id=\"typed\"/></ui>"), true);
        wait();
        assert_eq!(
            fs::read_to_string(&file).unwrap(),
            "<ui><root id=\"typed\"/></ui>"
        );
        assert!(!editor.is_project_dirty());

        fs::write(&file, "<ui>\n<root id=\"outside\"/></ui>").unwrap();
        wait();
        assert_eq!(code.value(), ["<ui>", "<root id=\"outside\"/></ui>"]);
        assert_eq!(&*view.preview().unwrap().root().id(), "outside");

        // One that cannot be written does not take back what was typed.
        let writable = fs::metadata(&file).unwrap().permissions();
        let mut read_only = writable.clone();
        read_only.set_readonly(true);
        fs::set_permissions(&file, read_only).unwrap();
        let typed = lines("<ui><root id=\"kept\"/></ui>");
        code.set_value(typed.clone(), true);
        wait();
        wait();
        assert_eq!(code.value(), typed);
        assert!(editor.is_project_dirty());
        fs::set_permissions(&file, writable).unwrap();
        fs::remove_file(&file).unwrap();
        wait();
        assert_eq!(code.value(), typed, "nor is it lost with the file");
    }
}
