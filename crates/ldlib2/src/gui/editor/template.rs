//! `UIEditorView` — a [`UITemplate`] taken apart: its elements as a tree, the one that is selected in an inspector,
//! its stylesheets, and in the middle what it looks like.
//!
//! What is edited is a copy. The elements are the ones the preview shows, so there is nothing to build again after
//! a change, and saving takes them down as a template and hands that to whoever opened it.
//!
//! # A HUD
//!
//! Is as large as the screen of the game and shown over it. While a template is one, its root fills the screen,
//! whatever else is done to it. That is an edit of the template like any other, and can be undone.
//!
//! # Undoing
//!
//! What is done in the hierarchy and in the inspector goes onto one history, a [`HistoryView`] that is not shown.
//! The text of a stylesheet has a history in its field.
//!
//! # Deviations
//!
//! - Which stylesheets there are is a list to edit, and which of them the text field shows is picked above it. In
//!   Java it is one list, whose selection means the second.
//! - A template that could not be saved is still dirty.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;

use serde_json::{Value, from_value, json};

use super::canvas::{SelectionBox, UiPreview};
use super::hierarchy::Hierarchy;
use super::xml::Stage;
use super::{EditorTools, FULL};
use crate::configurator::accessors::{CollectionAccessor, IConfiguratorAccessor, ValueAccessor};
use crate::configurator::core::{
    Binding, ConfigList, ConfigSearch, Configurable, ConfiguratorGroup, EditAction, Editor,
};
use crate::configurator::ui::maker;
use crate::editor::ui::history_view::{HistoryView, record_into};
use crate::gui::ui::elements::code::Language;
use crate::gui::ui::elements::container::SplitView;
use crate::gui::ui::elements::controls::Button;
use crate::gui::ui::elements::graph_view::GraphView;
use crate::gui::ui::elements::inspector::Inspector;
use crate::gui::ui::elements::keywords::Axis;
use crate::gui::ui::elements::selector::Selector;
use crate::gui::ui::elements::skin::{BORDER, texture};
use crate::gui::ui::elements::text_area::TextArea;
use crate::gui::ui::elements::{Bindable, Own, method};
use crate::gui::ui::style::engine::StylesheetManager;
use crate::gui::ui::style::properties::PropertyRegistry as P;
use crate::gui::ui::style::values::StyleValue;
use crate::gui::ui::template::UITemplate;
use crate::gui::ui::widget::{EventKind, ModularUI, Plain, UIElement, UIEvent, Widget};
use crate::utils::clock;
use crate::utils::search::ResultSink;

/// How many ticks go by between two looks at whether anything changed.
const TICKS: u64 = 20;
/// What the template's own styles are called among its stylesheets.
const BUILT_IN: &str = "builtin_styles";

type SaveHook = Rc<dyn Fn(&UITemplate) -> bool>;

/// `UIEditorView`. A widget.
pub struct TemplateView {
    tools: EditorTools,
    own: Own,
    stage: Stage,
    selection: SelectionBox,
    /// `hierarchy`, a [`Hierarchy`].
    pub hierarchy: UIElement,
    /// `inspector`, an [`Inspector`].
    pub inspector: UIElement,
    /// `stylesheetEditor`, a [`TextArea`].
    pub code: UIElement,
    /// Which stylesheet that shows, a [`Selector`].
    pub sheet: UIElement,
    /// The stylesheets there are, an [`Inspector`].
    sheets: UIElement,
    /// `historyStack`, a [`HistoryView`].
    history: UIElement,
    /// `saveButton`.
    pub save_button: UIElement,
    /// `template`, as it was saved but for its styles and whether it is a HUD.
    template: RefCell<Option<UITemplate>>,
    /// `onTemplateSaved`.
    on_save: RefCell<Option<SaveHook>>,
    is_dirty: Cell<bool>,
    /// `fitPending`.
    is_fit_due: Cell<bool>,
    /// `showSelectionBox` and `focusHierarchyFromPreview`.
    shows_selection: Cell<bool>,
    picks_in_preview: Cell<bool>,
}

/// `fillsScreen`.
fn fills_screen(root: &UIElement) -> bool {
    let is_full = |id| root.layout().own(id) == Some(StyleValue::Length(FULL));
    is_full(P::WIDTH) && is_full(P::HEIGHT)
}

/// `fillScreen`.
fn fill_screen(root: &UIElement) {
    root.layout().width(FULL).height(FULL);
}

impl TemplateView {
    /// `new UIEditorView()`, of nothing.
    pub fn new(tools: &EditorTools) -> Self {
        let kit = &tools.kit;
        let inspector = |class: &str| {
            let element = kit.element(Inspector::new(kit));
            element.add_class(class);
            element.layout().width(FULL).height(FULL);
            if let Some(own) = element.widget::<Inspector>() {
                own.set_editor(maker());
            }
            element
        };
        let code = kit.element(TextArea::code_editor(kit));
        code.add_class("__ui-editor-view_stylesheet-editor__");
        code.layout().width(FULL).height(FULL).padding_all(2.0);
        if let Some(area) = code.widget::<TextArea>() {
            area.set_language(Language::LSS);
        }
        let save_button = kit.element(Button::new(kit));
        save_button.layout().height(FULL);
        if let Some(button) = save_button.widget::<Button>() {
            button.set_text("ldlib.gui.editor.menu.save");
        }
        save_button.set_active(false);
        let sheet = kit.element(Selector::new(kit));
        sheet.layout().width(FULL);
        if let Some(selector) = sheet.widget::<Selector>() {
            let tools = kit.clone();
            selector.set_row(move |name| tools.text_row(name.as_str().unwrap_or_default()));
        }
        Self {
            tools: tools.clone(),
            own: Own::default(),
            stage: Stage::new(tools),
            selection: SelectionBox::new(kit),
            hierarchy: kit.element(Hierarchy::new(tools)),
            inspector: inspector("__ui-editor-view_inspector__"),
            code,
            sheet,
            sheets: inspector("__ui-editor-view_style-view__"),
            history: kit.element(HistoryView::new(kit)),
            save_button,
            template: RefCell::default(),
            on_save: RefCell::default(),
            is_dirty: Cell::new(false),
            is_fit_due: Cell::new(false),
            shows_selection: Cell::new(true),
            picks_in_preview: Cell::new(true),
        }
    }

    // ---- what is open ----

    /// `loadTemplate` — edits a copy of this one. `on_save` is given what became of it, and says whether that was
    /// kept.
    pub fn load(&self, template: &UITemplate, on_save: impl Fn(&UITemplate) -> bool + 'static) {
        self.clear();
        let ui = self.tools.create_ui(template);
        let root = ui.root.clone();
        if template.hud {
            fill_screen(&root);
        }
        self.template.replace(Some(template.clone()));
        self.on_save.replace(Some(Rc::new(on_save)));
        if let Some(preview) = self.stage.preview() {
            preview.set_hud(template.hud);
            preview.load(ui, clock::now());
        }
        if let Some(hierarchy) = self.hierarchy.widget::<Hierarchy>() {
            hierarchy.load(Some(&root));
        }
        // To go back to, for the first there is cannot be undone.
        self.push("editor.open", EditAction::of(|| {}, || {}), None);
        self.refresh_size();
        self.is_fit_due.set(template.hud);
        self.list_sheets();
        self.show_sheet(None);
    }

    /// `clear`.
    pub fn clear(&self) {
        self.stage.stop();
        if let Some(preview) = self.stage.preview() {
            preview.set_hud(false);
            preview.clear();
        }
        if let Some(hierarchy) = self.hierarchy.widget::<Hierarchy>() {
            hierarchy.load(None);
        }
        for shown in [&self.inspector, &self.sheets] {
            if let Some(inspector) = shown.widget::<Inspector>() {
                inspector.clear();
            }
        }
        if let Some(history) = self.history() {
            history.clear();
        }
        self.template.take();
        self.on_save.take();
        self.is_fit_due.set(false);
        self.set_dirty(false);
    }

    /// `currentUI`, running in the preview.
    pub fn preview(&self) -> Option<ModularUI> {
        self.stage.preview()?.ui()
    }

    /// `getCanvasModularUI`.
    pub fn simulated(&self) -> Option<ModularUI> {
        self.stage.canvas()?.ui()
    }

    fn history(&self) -> Option<&HistoryView> {
        self.history.widget()
    }

    fn push(&self, name: &str, action: EditAction, source: Option<&str>) {
        if let Some(history) = self.history() {
            history.push(name, action, source, false);
        }
    }

    /// `undo` and `redo`. False when there is nothing to.
    pub fn undo(&self) -> bool {
        self.history().is_some_and(HistoryView::undo)
    }

    /// The other way.
    pub fn redo(&self) -> bool {
        self.history().is_some_and(HistoryView::redo)
    }

    /// `currentUI.toTemplate()`, with the styles there are. `None` when nothing is open.
    pub fn template(&self) -> Option<UITemplate> {
        let mut template = self.template.borrow().clone()?;
        template.data = self.preview()?.root().save();
        Some(template)
    }

    /// `isTemplateDirty` — whether it is another than was saved.
    pub fn is_dirty(&self) -> bool {
        let is_changed = || {
            let before = self.template.borrow().as_ref().map(|own| own.data.clone());
            before != self.template().map(|own| own.data)
        };
        self.is_dirty.get() || is_changed()
    }

    /// `markAsDirty` and `clearDirty`.
    fn set_dirty(&self, is_dirty: bool) {
        self.is_dirty.set(is_dirty);
        self.save_button.set_active(is_dirty);
    }

    /// `notifySaved`. False when nothing is open, or it was not kept.
    pub fn save(&self) -> bool {
        let on_save = self.on_save.borrow().clone();
        let Some((template, on_save)) = self.template().zip(on_save) else {
            return false;
        };
        let is_saved = on_save(&template);
        if is_saved {
            self.template.replace(Some(template));
            self.set_dirty(false);
        }
        is_saved
    }

    // ---- HUDs ----

    /// `isHudMode`.
    pub fn is_hud(&self) -> bool {
        self.template.borrow().as_ref().is_some_and(|own| own.hud)
    }

    /// `setHudMode`. Not while it is tried, for that was started from the UI as it was.
    pub fn set_hud(&self, is_hud: bool) {
        let root = self.preview().map(|ui| ui.root().clone());
        let (Some(root), Some(own)) = (root, self.own.get()) else {
            return;
        };
        if self.is_hud() == is_hud || self.stage.is_running() {
            return;
        }
        let before = root.save_own_state();
        self.apply_hud(is_hud);
        let after = root.save_own_state();
        let go = |state, is_hud: bool| {
            let (root, own) = (root.downgrade(), own.downgrade());
            move || {
                if let Some((root, own)) = root.upgrade().zip(own.upgrade())
                    && let Some(view) = own.widget::<Self>()
                {
                    root.load_own_state(&state);
                    view.apply_hud(is_hud);
                }
            }
        };
        let action = EditAction::of(go(after, is_hud), go(before, !is_hud));
        self.push("UIEditor.hud", action, None);
    }

    /// `applyHudMode`.
    fn apply_hud(&self, is_hud: bool) {
        if let Some(template) = self.template.borrow_mut().as_mut() {
            template.hud = is_hud;
        }
        if let Some(ui) = self.preview().filter(|_| is_hud) {
            fill_screen(ui.root());
        }
        if let Some(preview) = self.stage.preview() {
            preview.set_hud(is_hud);
        }
        self.refresh_size();
        // It was fitted to the size it had.
        self.stage.fit();
        self.set_dirty(true);
    }

    /// `refreshPreviewSize`.
    fn refresh_size(&self) {
        let size = if self.is_hud() {
            self.tools.game.screen()
        } else {
            self.stage.room()
        };
        if let Some(preview) = self.stage.preview() {
            preview.resize(size);
        }
        if self.is_fit_due.get() && self.stage.room().width > 0 {
            self.is_fit_due.set(false);
            self.stage.fit();
        }
    }

    // ---- stylesheets ----

    /// The names of the stylesheets the template uses.
    fn sheet_names(&self) -> Vec<String> {
        let template = self.template.borrow();
        template
            .as_ref()
            .map_or(Vec::new(), |own| own.stylesheets.clone())
    }

    /// `viewStylesheet`, or `editBuiltinStyles` for `None` — shows one in the text field. Only the template's own
    /// can be edited.
    pub fn show_sheet(&self, name: Option<&str>) {
        let text = match name {
            None => {
                let template = self.template.borrow();
                template.as_ref().map(|own| own.builtin_styles.clone())
            }
            Some(name) => {
                let sheet = self.tools.sheets.borrow().get(name);
                sheet.and_then(|sheet| sheet.raw_lss().map(str::to_owned))
            }
        };
        let lines = text.unwrap_or_default();
        let lines = lines.split('\n').map(str::to_owned).collect();
        if let Some(area) = self.code.widget::<TextArea>() {
            area.set_value(lines, false);
        }
        self.code.set_active(name.is_none());
        if let Some(selector) = self.sheet.widget::<Selector>() {
            selector.set_value(json!(name.unwrap_or(BUILT_IN)), false);
        }
    }

    /// `onStylesheetChanged`.
    fn on_typed(&self, lines: &[String]) {
        let text = lines.join("\n");
        let is_new = {
            let mut template = self.template.borrow_mut();
            let own = template.as_mut().filter(|_| self.code.is_active());
            let own = own.filter(|own| own.builtin_styles != text);
            own.map(|own| own.builtin_styles = text).is_some()
        };
        if is_new {
            self.set_dirty(true);
            self.reload_styles();
        }
    }

    /// `reloadStyles`.
    fn reload_styles(&self) {
        let sheets = self.template.borrow().as_ref().map(|own| {
            own.all_stylesheets(&self.tools.elements.borrow(), &self.tools.sheets.borrow())
        });
        if let Some((sheets, ui)) = sheets.zip(self.preview()) {
            ui.styles().clear_stylesheets();
            for sheet in sheets {
                ui.styles().add_stylesheet(sheet);
            }
        }
    }

    /// `stylesheetSelector.setOnUpdate`.
    pub fn set_sheets(&self, names: Vec<String>) {
        let is_new = {
            let mut template = self.template.borrow_mut();
            let own = template.as_mut();
            let own = own.filter(|own| own.stylesheets != names);
            own.map(|own| own.stylesheets = names).is_some()
        };
        if is_new {
            self.reload_styles();
            self.set_dirty(true);
            self.list_choices();
            self.show_sheet(None);
        }
    }

    /// What the text field can show.
    fn list_choices(&self) {
        if let Some(selector) = self.sheet.widget::<Selector>() {
            let names = [BUILT_IN.to_owned()].into_iter().chain(self.sheet_names());
            selector.set_candidates(names.map(Value::from));
        }
    }

    /// `stylesheetSelector` — the list to add to and to take from.
    fn list_sheets(&self) {
        self.list_choices();
        let known: Arc<[String]> = {
            let sheets = self.tools.sheets.borrow();
            let files: Vec<_> = sheets.packs().chain(sheets.builtins()).collect();
            // A theme is every file of its name, so it goes without the `.lss`.
            let themes = files.iter().filter_map(|file| file.strip_suffix(".lss"));
            let mut known: Vec<_> = files.iter().copied().chain(themes).collect();
            known.sort_unstable();
            known.dedup();
            known.into_iter().map(str::to_owned).collect()
        };
        let (Some(own), Some(inspector)) = (self.own.get(), self.sheets.widget::<Inspector>())
        else {
            return;
        };
        let own = own.downgrade();
        inspector.inspect(Rc::new(move |father: &mut ConfiguratorGroup| {
            let (read, write, known) = (own.clone(), own.clone(), Arc::clone(&known));
            let binding = Binding::new(
                move || {
                    let own = read.upgrade();
                    let own = own.as_ref().and_then(UIElement::widget::<Self>);
                    json!(own.map(Self::sheet_names).unwrap_or_default())
                },
                move |names| {
                    let own = write.upgrade();
                    let own = own.as_ref().and_then(UIElement::widget::<Self>);
                    if let (Some(own), Ok(names)) = (own, from_value(names)) {
                        own.set_sheets(names);
                    }
                },
            );
            father.add(sheet_list(known).create("", binding, &sheet_options()));
        }));
    }

    // ---- trying ----

    /// `startSimulation` and `stopSimulation` — another UI of the template as it is now.
    pub fn simulate(&self, does_run: bool) {
        if !does_run {
            self.stage.stop();
            return;
        }
        if let Some((template, canvas)) = self.template().zip(self.stage.canvas()) {
            let ui = self.tools.create_ui(&template);
            canvas.start(ui, template.hud, clock::now());
        }
        self.stage.show();
    }

    // ---- what happens ----

    /// `onHierarchyNodeSelected`.
    fn on_select(&self, selected: &[UIElement]) {
        let Some(inspector) = self.inspector.widget::<Inspector>() else {
            return;
        };
        match selected {
            [one] => {
                inspector.inspect(Rc::new(one.clone()));
            }
            _ => inspector.clear(),
        }
    }

    fn selected(&self) -> Option<UIElement> {
        self.hierarchy.widget::<Hierarchy>()?.selected_one()
    }

    /// With shift, a click in the preview selects what is there.
    fn on_preview_pressed(&self, event: &mut UIEvent) {
        let is_pick = event.modifiers.shift && event.button == 0 && self.picks_in_preview.get();
        let preview = self.stage.preview().filter(|_| is_pick);
        let Some(preview) = preview.filter(|preview| preview.ui().is_some()) else {
            return;
        };
        let hierarchy = self.hierarchy.widget::<Hierarchy>();
        if let Some((hierarchy, element)) = hierarchy.zip(preview.at(event.position)) {
            hierarchy.focus(&element);
        }
        event.stop_immediate_propagation();
    }

    /// `updateSelectionBox`, and what is pointed out: with shift what is under the pointer, and otherwise what is
    /// selected while the pointer is on its name.
    fn on_moved(&self, preview: &UiPreview, event: Option<&UIEvent>) {
        let view = self.stage.graph.widget::<GraphView>();
        let selected = self.selected().filter(|_| self.shows_selection.get());
        if let Some(view) = view {
            self.selection.follow(selected.as_ref(), preview, view);
        }
        let Some(event) = event else {
            return;
        };
        let hovered = event.modifiers.shift.then(|| preview.at(event.position));
        let named = selected.filter(|_| self.selection.label.is_self_or_child_hovered());
        preview.point_out(hovered.flatten().or(named));
    }

    fn on_command(&self, event: &mut UIEvent) {
        let Some(history) = self.history() else {
            return;
        };
        let (can, run): (bool, fn(&Self) -> bool) = match event.command.as_deref() {
            Some("undo") => (history.can_undo(), Self::undo),
            Some("redo") => (history.can_redo(), Self::redo),
            Some("save") => (self.is_dirty(), Self::save),
            _ => return,
        };
        if can {
            event.stop_propagation();
            if event.kind == EventKind::ExecuteCommand {
                run(self);
            }
        }
    }

    /// `screenTick`.
    fn on_tick(&self, event: &UIEvent) {
        if self.is_hud()
            && !self.stage.is_running()
            && let Some(ui) = self.preview()
        {
            // The root of a HUD is the screen, whatever was done to it.
            if !fills_screen(ui.root()) {
                fill_screen(ui.root());
            }
        }
        self.refresh_size();
        if let Some(preview) = self.stage.preview() {
            self.on_moved(preview, None);
        }
        let ticks = event.current.ui().map_or(0, |ui| ui.ticks());
        let is_time = ticks.is_multiple_of(TICKS) && !self.stage.is_running();
        if is_time && !self.is_dirty.get() && self.is_dirty() {
            self.set_dirty(true);
        }
    }
}

/// `ArrayConfiguratorGroup` of `SearchComponentConfigurator`s.
fn sheet_list(known: Arc<[String]>) -> CollectionAccessor {
    let search = ConfigSearch {
        search: Arc::new(move |word: &str, results: &ResultSink<'_, Value>| {
            let word = word.to_lowercase();
            for name in known.iter() {
                if name.to_lowercase().contains(&word) && !results.accept(json!(name)) {
                    return;
                }
            }
        }),
        default: json!(default_sheet()),
        result_text: Rc::new(|name| name.as_str().unwrap_or_default().to_owned()),
    };
    let child = ValueAccessor::widget(json!(default_sheet()), Editor::Search(search));
    CollectionAccessor {
        child: Some(Rc::new(child)),
        is_set: false,
    }
}

/// `setAddDefault`.
fn default_sheet() -> String {
    format!("{}.lss", StylesheetManager::theme("gdp"))
}

fn sheet_options() -> Configurable {
    Configurable {
        list: Some(ConfigList {
            add_default: Some(Rc::new(|| json!(default_sheet()))),
            ..ConfigList::default()
        }),
        collapse: false,
        can_collapse: false,
        ..Configurable::default()
    }
}

impl Widget for TemplateView {
    fn element_name(&self) -> &str {
        "ui-editor-view"
    }

    fn init(&self, element: &UIElement) {
        self.own.set(element);
        element.add_class("__ui-editor-view__");
        element.set_focusable(true);
        self.build(element);
        self.listen(element);
    }
}

impl TemplateView {
    /// The first half of the constructor: the bar, and what is where.
    fn build(&self, element: &UIElement) {
        let (tools, kit) = (&self.tools, &self.tools.kit);
        let ask = |read: fn(&Self) -> bool| {
            let own = element.downgrade();
            move || {
                let own = own.upgrade();
                own.as_ref()
                    .and_then(UIElement::widget::<Self>)
                    .is_some_and(read)
            }
        };
        let set = |write: fn(&Self, bool)| {
            let own = element.downgrade();
            move |is_on| {
                let own = own.upgrade();
                if let Some(view) = own.as_ref().and_then(UIElement::widget::<Self>) {
                    write(view, is_on);
                }
            }
        };
        let run = tools.switch(
            [
                texture("icon(play) color(#ff33ff00)"),
                texture("icon(stop) color(#ffff0000)"),
            ],
            "UIEditor.simulation",
            ask(|own| own.stage.is_running()),
            set(Self::simulate),
        );
        let hud = tools.switch(
            EditorTools::both("screen"),
            "UIEditor.hud",
            ask(Self::is_hud),
            set(Self::set_hud),
        );
        let fit = set(|own, _| own.stage.fit());
        let fit = tools.tool("page_fit", "GraphView.fit", move || fit(true));
        let boxed = tools.switch(
            EditorTools::both("information"),
            "UIEditor.selection_box",
            ask(|own| own.shows_selection.get()),
            set(|own, is_on| own.shows_selection.set(is_on)),
        );
        let picks = tools.switch(
            EditorTools::both("down_arrow_no_bar"),
            "ui_editor.focus_mode.0",
            ask(|own| own.picks_in_preview.get()),
            set(|own, is_on| own.picks_in_preview.set(is_on)),
        );
        let left = vec![self.save_button.clone()];
        let header = tools.header([left, vec![run], vec![hud, fit, boxed, picks]]);

        let split = |axis, share, first: &UIElement, second: &UIElement| {
            let split = kit.element(SplitView::new(kit, axis));
            split.layout().width(FULL).height(FULL);
            if let Some(view) = split.widget::<SplitView>() {
                view.set_first(first).set_second(second);
                view.set_percentage(share);
            }
            split
        };
        let styles = kit.part("__ui-editor-view_style-view__");
        styles.layout().width(FULL).height(FULL).padding_all(4.0);
        styles.style().set_background(texture(BORDER));
        styles.add_child(&self.sheet);
        styles.add_child(&self.sheets);
        self.stage.graph.add_child(&self.selection.element);
        let left = split(Axis::Vertical, 20.0, &styles, &self.hierarchy);
        let work = split(Axis::Horizontal, 20.0, &self.code, &self.stage.graph);
        let right = split(Axis::Horizontal, 64.0, &work, &self.inspector);
        let all = split(Axis::Horizontal, 20.0, &left, &right);
        self.stage.editor.add_child(&all);
        let body = kit.element(Plain);
        body.layout().width(FULL).flex(Some(1.0));
        body.add_child(&self.stage.canvas);
        body.add_child(&self.stage.editor);
        element.add_child(&header);
        element.add_child(&body);
    }

    /// The second: who hears of what.
    fn listen(&self, element: &UIElement) {
        let own = || element.downgrade();
        if let Some(button) = self.save_button.widget::<Button>() {
            let own = own();
            button.on_click(move |_| {
                let own = own.upgrade();
                if let Some(view) = own.as_ref().and_then(UIElement::widget::<Self>) {
                    view.save();
                }
            });
        }
        if let Some(area) = self.code.widget::<TextArea>() {
            let own = own();
            area.on_change(move |lines| {
                let own = own.upgrade();
                if let Some(view) = own.as_ref().and_then(UIElement::widget::<Self>) {
                    view.on_typed(lines);
                }
            });
        }
        if let Some(selector) = self.sheet.widget::<Selector>() {
            let own = own();
            selector.on_change(move |name| {
                let own = own.upgrade();
                if let Some(view) = own.as_ref().and_then(UIElement::widget::<Self>) {
                    view.show_sheet(name.as_str().filter(|name| *name != BUILT_IN));
                }
            });
        }
        if let Some(hierarchy) = self.hierarchy.widget::<Hierarchy>() {
            let (selects, records) = (own(), own());
            hierarchy.on_select(move |selected| {
                let own = selects.upgrade();
                if let Some(view) = own.as_ref().and_then(UIElement::widget::<Self>) {
                    view.on_select(selected);
                }
            });
            hierarchy.on_record(move |name, action| {
                let own = records.upgrade();
                if let Some(view) = own.as_ref().and_then(UIElement::widget::<Self>) {
                    view.push(name, action, None);
                    view.set_dirty(true);
                }
            });
        }
        if let Some(inspector) = self.inspector.widget::<Inspector>() {
            inspector.on_record(record_into(&self.history));
        }

        let graph = &self.stage.graph;
        graph.on(
            EventKind::LayoutChanged,
            method(element, |own: &Self, _| own.refresh_size()),
        );
        graph.on_capture(
            EventKind::MouseDown,
            method(element, Self::on_preview_pressed),
        );
        graph.on(
            EventKind::MouseMove,
            method(element, |own: &Self, event| {
                if let Some(preview) = own.stage.preview() {
                    own.on_moved(preview, Some(event));
                }
            }),
        );
        element.on_capture(
            EventKind::MouseDown,
            method(element, |own: &Self, event| {
                if let Some(history) = own.history() {
                    history.end_gesture();
                }
                if !event.target.is_focusable() {
                    event.current.focus();
                }
            }),
        );
        for kind in [EventKind::ValidateCommand, EventKind::ExecuteCommand] {
            element.on(kind, method(element, Self::on_command));
        }
        element.on(
            EventKind::Tick,
            method(element, |own: &Self, event| own.on_tick(event)),
        );
    }
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use glam::Vec2;

    use super::super::fixture::tools;
    use super::*;
    use crate::client::Client;
    use crate::editor::resource::kind::new_hud;
    use crate::gui::ui::elements::fixture::{CTRL, SHIFT, of};
    use crate::gui::ui::widget::UI;
    use crate::math::Size;

    struct Fixture {
        client: Client,
        element: UIElement,
        ui: ModularUI,
        saved: Rc<RefCell<Vec<UITemplate>>>,
        /// Whether what is saved is kept.
        is_kept: Rc<Cell<bool>>,
    }

    /// A root of 40 by 20 with `a` in it, 10 by 5.
    fn template(tools: &EditorTools) -> UITemplate {
        let xml = r#"<ui><root id="root" style="width: 40; height: 20">
            <element id="a" style="height: 5"/>
        </root></ui>"#;
        UITemplate {
            builtin_styles: "#a { width: 10; }".to_owned(),
            ..UITemplate::of(&tools.load_xml(xml).unwrap().root, Vec::new())
        }
    }

    impl Fixture {
        fn new(make: impl Fn(&EditorTools) -> UITemplate) -> Self {
            let (client, tools) = tools();
            let element = tools.kit.element(TemplateView::new(&tools));
            element.layout().width(FULL).height(FULL);
            let ui = client.run(UI::new(element.clone(), Vec::new()), Instant::now());
            ui.init(Size::of(600, 300));
            let (saved, is_kept): (Rc<RefCell<Vec<_>>>, _) =
                (Rc::default(), Rc::new(Cell::new(true)));
            let (log, keeps) = (Rc::clone(&saved), Rc::clone(&is_kept));
            of::<TemplateView>(&element).load(&make(&tools), move |template| {
                log.borrow_mut().push(template.clone());
                keeps.get()
            });
            ui.settle();
            Self {
                client,
                element,
                ui,
                saved,
                is_kept,
            }
        }

        fn view(&self) -> &TemplateView {
            of(&self.element)
        }

        fn hierarchy(&self) -> &Hierarchy {
            of(&self.view().hierarchy)
        }

        /// An element of what is edited.
        fn at(&self, id: &str) -> UIElement {
            self.view().preview().unwrap().find(id).unwrap()
        }

        fn wait(&self) {
            (0..TICKS).for_each(|_| self.ui.tick());
        }
    }

    #[test]
    fn a_template_is_shown_edited_and_saved() {
        let test = Fixture::new(template);
        let view = test.view();
        assert!(!view.is_dirty() && !test.view().save_button.is_active());
        assert_eq!(test.at("a").size(), Vec2::new(10.0, 5.0));
        let a = test.at("a");
        assert!(test.hierarchy().focus(&a));
        assert!(of::<Inspector>(&view.inspector).inspected().is_some());
        a.layout().height(7.0);
        test.wait();
        assert!(view.is_dirty() && view.save_button.is_active());

        test.is_kept.set(false);
        assert!(!view.save() && view.is_dirty());
        test.is_kept.set(true);
        assert!(view.save() && !view.is_dirty() && !view.save_button.is_active());
        let saved = test.saved.borrow().last().unwrap().clone();
        assert_eq!(saved.data["children"][0]["data"]["inline"]["height"], "7px");
        assert_eq!(saved.builtin_styles, "#a { width: 10; }");

        view.clear();
        assert!(view.preview().is_none() && view.template().is_none());
        assert!(!view.save() && !view.is_dirty());
    }

    #[test]
    fn what_is_done_in_the_tree_can_be_undone() {
        let test = Fixture::new(template);
        let view = test.view();
        assert!(!view.undo(), "it was opened, and that stays");
        assert!(test.hierarchy().add("button"));
        assert!(view.is_dirty());
        let count = || view.preview().unwrap().root().children().len();
        assert_eq!(count(), 2);
        test.element.focus();
        for (key, left) in [(90, 1), (89, 2)] {
            // Z and Y, with control.
            test.ui.key_pressed(key, 0, CTRL);
            assert_eq!(count(), left);
        }
        assert!(!view.redo());
    }

    #[test]
    fn styles_are_seen_while_they_are_typed() {
        let test = Fixture::new(template);
        let view = test.view();
        let code = of::<TextArea>(&view.code);
        assert_eq!(code.value(), ["#a { width: 10; }"]);
        code.set_value(vec!["#a { width: 25; }".to_owned()], true);
        view.preview().unwrap().settle();
        assert_eq!(test.at("a").size().x, 25.0);
        assert!(view.is_dirty());

        // Another one can be looked at, and is not edited.
        view.set_sheets(vec!["test:lss/own.lss".to_owned()]);
        let selector = of::<Selector>(&view.sheet);
        selector.set_value(json!("test:lss/own.lss"), true);
        assert!(code.value()[0].contains("#title") && !view.code.is_active());
        code.set_value(vec!["#a { width: 1; }".to_owned()], true);
        selector.set_value(json!(BUILT_IN), true);
        assert_eq!(code.value(), ["#a { width: 25; }"]);
        assert_eq!(view.preview().unwrap().styles().stylesheets().len(), 2);
        assert!(view.save());
        let saved = test.saved.borrow().last().unwrap().clone();
        assert_eq!(saved.stylesheets, ["test:lss/own.lss"]);
    }

    #[test]
    fn a_hud_fills_the_screen_and_is_no_hud_again_after_an_undo() {
        let test = Fixture::new(template);
        let view = test.view();
        let state = || {
            let ui = view.preview().unwrap();
            (view.is_hud(), ui.root().size(), ui.screen())
        };
        let small = state();
        assert_eq!((small.0, small.1), (false, Vec2::new(40.0, 20.0)));
        view.set_hud(true);
        let screen = Size::of(100, 100);
        assert_eq!(state(), (true, Vec2::splat(100.0), screen));
        assert!(view.undo());
        assert_eq!(state(), small);
        assert!(view.redo());

        // It stays that large whatever is done, and with the window.
        view.preview().unwrap().root().layout().width(10.0);
        test.client.game.set_screen(Size::of(120, 80));
        test.ui.tick();
        assert_eq!(state().1, Vec2::new(120.0, 80.0));
        view.simulate(true);
        test.ui.frame(Instant::now());
        assert_eq!(view.simulated().unwrap().screen(), Size::of(120, 80));
        view.set_hud(false);
        assert!(view.is_hud(), "not while it is tried");
        view.simulate(false);
        assert!(view.save() && test.saved.borrow()[0].hud);

        let test = Fixture::new(|tools| new_hud(&tools.kit));
        let graph = of::<GraphView>(&test.view().stage.graph);
        assert_ne!(graph.scale(), 1.0, "all of it is seen");
    }

    #[test]
    fn a_click_with_shift_selects_what_is_there() {
        let test = Fixture::new(template);
        let view = test.view();
        let a = test.at("a");
        let graph = &view.stage.graph;
        let at = graph.content_position() + a.position() + Vec2::splat(2.0);
        test.ui.mouse_moved(at);
        test.ui.mouse_pressed(at, 0);
        assert_eq!(test.hierarchy().selected_one(), None);
        test.ui.mouse_released(at, 0, Instant::now());
        test.ui.set_modifiers(SHIFT);
        test.ui.mouse_moved(at);
        test.ui.mouse_pressed(at, 0);
        assert_eq!(test.hierarchy().selected_one(), Some(a.clone()));
        test.ui.tick();
        test.ui.settle();
        let selection = &view.selection.element;
        assert!(selection.is_displayed());
        assert_eq!(
            (selection.location(), selection.size()),
            (a.position(), a.size())
        );
        view.shows_selection.set(false);
        test.ui.tick();
        test.ui.settle();
        assert!(!selection.is_displayed());
    }
}
