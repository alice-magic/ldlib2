//! What `ResourceProviderContainer` does to resources: adds, copies, renames, removes and opens them, asks
//! before it does, and all of it can be taken back.
//!
//! In Java these are methods of the widget. The asset browser wants them too, and so it makes one of those
//! widgets for every kind of resource in the open folder, tells each that it is `headless`, hides it, and
//! ticks it by hand. [`ResourceActions`] is what it wanted. It takes a provider, somebody to tell what was
//! done, and an element to show questions over, and is no element itself.
//!
//! # The editor
//!
//! Is a [`ResourceHost`] here: what is asked of the window all of this is in. `()` is one with no history, no
//! inspector and no views, as `Editor.emptyEditor()` is in the resource picker.
//!
//! # Deviations
//!
//! - A renamed file is renamed, and not written anew and deleted. So `a` can become `A` where that is the
//!   same file: Java deletes it there.
//! - What goes wrong is said. Java logs it, except for a copy. What goes wrong with one of several does not
//!   keep the others from being done.

use std::cell::RefCell;
use std::io;
use std::path::Path;
use std::rc::Rc;

use serde_json::{Value, json};

use super::grid::weakly;
use super::kind::{Editing, NEW_NAME, ResourceKind};
use super::library::{OpenResource, ResourceLibrary};
use super::path::{ResourcePath, is_location};
use super::provider::{Provider, is_same_file};
use crate::configurator::core::{
    Binding, Configurator, ConfiguratorKind, EditAction, Editor, ValueConfigurator,
};
use crate::configurator::ui::editor;
use crate::editor::project::ProjectType;
use crate::gui::ui::elements::color::ColorSelector;
use crate::gui::ui::elements::dialog::Dialog;
use crate::gui::ui::elements::file_dialog::is_valid_name;
use crate::gui::ui::elements::inspector::bound;
use crate::gui::ui::elements::selector::Selector;
use crate::gui::ui::elements::skin::icon;
use crate::gui::ui::elements::text::Text;
use crate::gui::ui::elements::text_field::TextField;
use crate::gui::ui::elements::{Bindable, Toolkit};
use crate::gui::ui::style::values::Length;
use crate::gui::ui::util::MenuBuilder;
use crate::gui::ui::widget::{Plain, UIElement, WeakUIElement};

const FULL: Length = Length::Percent(100.0);
const ERROR: &str = "ldlib.gui.file_dialog.error";
const FAILED: &str = "ldlib.gui.file_dialog.failed";

/// `Editor`, as far as resources and the asset browser need one. Each method has an answer for when there is
/// none.
pub trait ResourceHost {
    /// `historyView.pushHistory` — does `action`, and keeps it to be undone. `name` is a translation key.
    fn push_history(&self, _name: &str, action: EditAction) {
        action.execute();
    }

    /// `inspectorView.inspect` — shows a row for a resource. What is changed in it is written at once.
    fn inspect(&self, _row: Configurator) {}

    /// `placeView` — opens a view on a resource, or brings the one there is to the front. It asks the
    /// resource what it is called and whether it can be written, for both may change.
    fn open_view(&self, _kind: &Rc<ResourceKind>, _resource: OpenResource) {}

    /// `fileMenu.getProjectType` — the type of project a file is, by its name. Asked for every file in a
    /// folder.
    fn project_type(&self, _file: &Path) -> Option<Rc<dyn ProjectType>> {
        None
    }

    /// `fileMenu.openProject`. False when it is no project.
    fn open_project(&self, _file: &Path) -> bool {
        false
    }

    /// `Util.getPlatform().openFile`, for a file. In an editor it is
    /// [`Game::open_folder`](crate::gui::ui::elements::Game::open_folder), as for a folder.
    fn open_file(&self, _file: &Path) {}
}

/// `Editor.emptyEditor()`.
impl ResourceHost for () {}

/// `isValidNameChar` — whether it can be typed into the name of a resource. A location and a file both have
/// to take it.
pub fn is_name_char(c: char) -> bool {
    is_location("a", &format!("a{c}a")) && c != '/'
}

/// `toValidName` — a name a file can have: that of something built in may have a `:` in it.
fn to_file_name(name: &str) -> String {
    let is_right = |c: char| is_valid_name(&format!("a{c}a"));
    name.chars()
        .map(|c| if is_right(c) { c } else { '_' })
        .collect()
}

fn with_underscore(name: &str, count: usize) -> String {
    format!("{name}_{count}")
}

fn in_parentheses(name: &str, count: usize) -> String {
    format!("{name} ({count})")
}

/// Resources, and where they are or should be.
type Placed = [(ResourcePath, Rc<Value>)];

/// Does something with each of them, whatever comes of the others. The error is the first there was.
fn with_each(
    placed: &Placed,
    run: impl Fn(&ResourcePath, &Value) -> io::Result<()>,
) -> io::Result<()> {
    let mut all = Ok(());
    for (path, value) in placed {
        let done = run(path, value);
        all = all.and(done);
    }
    all
}

fn put_all(provider: &Provider, placed: &Placed) -> io::Result<()> {
    with_each(placed, |path, value| provider.restore(path, value.clone()))
}

fn take_all(provider: &Provider, placed: &Placed) -> io::Result<()> {
    with_each(placed, |path, value| provider.take_back(path, value))
}

/// Everything that can be done to the resources of one provider. See the module header.
#[derive(Clone)]
pub struct ResourceActions {
    kit: Toolkit,
    /// Whoever this is in.
    pub host: Rc<dyn ResourceHost>,
    /// All of the kind.
    pub library: Rc<ResourceLibrary>,
    /// The one it is about.
    pub provider: Rc<Provider>,
    /// Dialogs are shown over the UI that this is in.
    owner: WeakUIElement,
}

impl ResourceActions {
    /// For a provider. Without a UI around `owner` nothing can be asked.
    pub fn new(
        kit: &Toolkit,
        host: &Rc<dyn ResourceHost>,
        library: &Rc<ResourceLibrary>,
        provider: &Rc<Provider>,
        owner: &UIElement,
    ) -> Self {
        Self {
            kit: kit.clone(),
            host: Rc::clone(host),
            library: Rc::clone(library),
            provider: Rc::clone(provider),
            owner: owner.downgrade(),
        }
    }

    fn show(&self, dialog: &UIElement) -> bool {
        show_over(&self.owner, dialog)
    }

    /// Says that something went wrong, if it did.
    fn check(&self, done: io::Result<()>) {
        if done.is_err() {
            self.show(&Dialog::notice(&self.kit, ERROR, FAILED));
        }
    }

    /// `pushHistory`, for two things that are done with this.
    fn push(&self, name: &str, execute: impl Fn(&Self) + 'static, undo: impl Fn(&Self) + 'static) {
        let (first, second) = (self.clone(), self.clone());
        let action = EditAction::of(move || execute(&first), move || undo(&second));
        self.host.push_history(name, action);
    }

    // ---- without asking ----

    /// `addNewResource` — puts a new one in, called `name` or as near to that as is free. `None` when it could
    /// not be.
    pub fn add(&self, value: Value, name: &str) -> Option<ResourcePath> {
        let name = Some(name.trim()).filter(|name| !name.is_empty());
        self.put_in(
            "editor.new_resource",
            &self.provider,
            vec![(to_file_name(name.unwrap_or(NEW_NAME)), Rc::new(value))],
        )
        .pop()
    }

    /// Writes some into a provider, under those names or as near to them as is free. Says where.
    fn put_in(
        &self,
        action: &str,
        target: &Rc<Provider>,
        named: Vec<(String, Rc<Value>)>,
    ) -> Vec<ResourcePath> {
        if !target.can_add() {
            return Vec::new();
        }
        let mut planned: Vec<(ResourcePath, Rc<Value>)> = Vec::new();
        for (name, value) in named {
            // Two that differ in case only may be one file.
            let is_planned = |path: &ResourcePath| {
                let path = path.path().to_lowercase();
                planned
                    .iter()
                    .any(|(other, _)| other.path().to_lowercase() == path)
            };
            let path = target.free_path(&name, with_underscore, is_planned);
            planned.extend(path.map(|path| (path, value)));
        }
        if planned.is_empty() {
            return Vec::new();
        }
        let paths: Vec<_> = planned.iter().map(|(path, _)| path.clone()).collect();
        let (put, taken) = (Rc::clone(target), Rc::clone(target));
        let gone = planned.clone();
        self.push(
            action,
            move |own| own.check(put_all(&put, &planned)),
            move |own| own.check(take_all(&taken, &gone)),
        );
        let is_there = |path: &ResourcePath| target.has(path);
        paths.into_iter().filter(is_there).collect()
    }

    /// `copyResourcesTo` and `copyResourceTo` — copies resources into a provider of the same kind, and says
    /// where they are. A single one can be given a `name`. A copy beside the original is called that.
    pub fn copy_to(
        &self,
        paths: &[ResourcePath],
        target: &Rc<Provider>,
        name: Option<&str>,
    ) -> Vec<ResourcePath> {
        let is_here = Rc::ptr_eq(target, &self.provider);
        let named = paths.iter().filter_map(|path| {
            let value = self.provider.get(path)?;
            let name = match name {
                Some(name) => to_file_name(name),
                None if is_here => self.copy_name(path),
                None => to_file_name(self.provider.name_of(path)),
            };
            Some((name, value))
        });
        self.put_in("editor.copy_resource", target, named.collect())
    }

    /// `copyNameOf`.
    fn copy_name(&self, path: &ResourcePath) -> String {
        format!("{}_copy", to_file_name(self.provider.name_of(path)))
    }

    /// `duplicateResource` — a copy beside each of them. None when nothing can be put there.
    pub fn duplicate(&self, paths: &[ResourcePath]) -> Vec<ResourcePath> {
        self.copy_to(paths, &self.provider, None)
    }

    /// `removeResources(keys, false)`. Those that are not ours to remove stay. Says how many went.
    pub fn remove(&self, paths: &[ResourcePath]) -> usize {
        let removed = self.removable(paths).into_iter();
        let removed = removed.filter_map(|path| {
            let value = self.provider.get(&path)?;
            Some((path, value))
        });
        let removed: Vec<_> = removed.collect();
        if removed.is_empty() {
            return 0;
        }
        let gone: Vec<_> = removed.iter().map(|(path, _)| path.clone()).collect();
        let executed = removed.clone();
        self.push(
            "editor.remove_resource",
            move |own| own.check(take_all(&own.provider, &executed)),
            move |own| own.check(put_all(&own.provider, &removed)),
        );
        gone.iter().filter(|path| !self.provider.has(path)).count()
    }

    /// Those that can be removed.
    pub fn removable(&self, paths: &[ResourcePath]) -> Vec<ResourcePath> {
        let is_ours =
            |path: &&ResourcePath| self.provider.is_writable(path) && self.provider.has(path);
        paths.iter().filter(is_ours).cloned().collect()
    }

    /// `renameResourceTo` — gives it another name, or one like `red (1)` when that is taken. Whatever is open
    /// on it goes along. Says where it is then, and `None` when it stays as it was because it has to.
    pub fn rename(&self, path: &ResourcePath, name: &str) -> Option<ResourcePath> {
        let name = name.trim();
        let provider = &self.provider;
        if !is_valid_name(name) || !provider.is_writable(path) || !provider.has(path) {
            return None;
        }
        let wanted = provider.path_for(name)?;
        if wanted == *path {
            return Some(wanted);
        }
        // Another spelling of its own name is not taken by somebody else.
        let files = provider.file_of(path).zip(provider.file_of(&wanted));
        let to = if files.is_some_and(|(old, new)| is_same_file(&old, &new)) {
            wanted
        } else {
            provider.free_path(name, in_parentheses, |_| false)?
        };
        let (from, back) = ((path.clone(), to.clone()), (to.clone(), path.clone()));
        let go = |own: &Self, (from, to): &(ResourcePath, ResourcePath)| {
            let done = own.provider.rename(from, to);
            if done.is_ok() {
                own.library.moved(from, to);
            }
            own.check(done);
        };
        self.push(
            "editor.rename_resource",
            move |own| go(own, &from),
            move |own| go(own, &back),
        );
        provider.has(&to).then_some(to)
    }

    /// `editResource` — opens it where resources of its kind are edited. One that is read-only only opens
    /// where it can be looked at. False when it does not.
    pub fn open(&self, path: &ResourcePath) -> bool {
        let Some(value) = self.provider.get(path).filter(|_| self.can_open(path)) else {
            return false;
        };
        let resource = self.library.open(&self.provider, path);
        match &self.library.kind.editing {
            Editing::View => {
                self.host.open_view(&self.library.kind, resource);
                true
            }
            Editing::Inspector(editor) => {
                self.host.inspect(self.row(editor.clone(), resource));
                true
            }
            Editing::Dialog(editor) => self.edit_in_dialog(editor, resource, &value),
        }
    }

    /// `canOpen`.
    pub fn can_open(&self, path: &ResourcePath) -> bool {
        self.provider.is_writable(path) || matches!(self.library.kind.editing, Editing::View)
    }

    /// The row for the inspector.
    fn row(&self, editor: Editor, resource: OpenResource) -> Configurator {
        let name = resource.name();
        let (read, own) = (resource.clone(), self.clone());
        let binding = Binding::new(
            move || read.value().map_or(Value::Null, |value| (*value).clone()),
            move |value| own.check(resource.save(value)),
        );
        let value = ValueConfigurator {
            editor,
            binding,
            default: Value::Null,
            force_update: false,
            children: None,
        };
        Configurator::new(name.replace('%', "%%"), ConfiguratorKind::Value(value))
    }

    /// `setOnEdit` of `ColorsResource`.
    fn edit_in_dialog(&self, with: &Editor, resource: OpenResource, before: &Rc<Value>) -> bool {
        let chosen = Rc::new(RefCell::new((**before).clone()));
        let choose = Rc::clone(&chosen);
        let content = if let Editor::Color = with {
            let color = before.as_i64().unwrap_or(-1) as i32;
            let set_up = |selector: &ColorSelector| selector.set_value(color, false);
            bound(
                &self.kit,
                ColorSelector::new(&self.kit),
                set_up,
                move |color| {
                    choose.replace(json!(*color));
                },
            )
        } else {
            let read = Rc::clone(&chosen);
            let binding = Binding::new(move || read.borrow().clone(), |_| {});
            let value = ValueConfigurator {
                editor: with.clone(),
                binding,
                default: Value::Null,
                force_update: false,
                children: None,
            };
            let accepted = with.clone();
            let edit = move |value: Value| match accepted.accept(&value) {
                Some(value) => choose.replace(value.clone()) != value,
                None => false,
            };
            editor(&self.kit, &value, Rc::new(edit))
        };
        content.layout().width(FULL);
        let dialog = self.kit.element(Dialog::new(&self.kit));
        let Some(widget) = dialog.widget::<Dialog>() else {
            return false;
        };
        widget.content.add_child(&content);
        let (own, before) = (self.clone(), Rc::clone(before));
        widget.add_confirm(move || {
            let after = chosen.borrow().clone();
            if after == *before {
                return;
            }
            let (now, then) = (resource.clone(), resource.clone());
            let before = Rc::clone(&before);
            own.push(
                "editor.edit_color",
                move |own| own.check(now.save(after.clone())),
                move |own| own.check(then.save((*before).clone())),
            );
        });
        widget.add_cancel();
        self.show(&dialog)
    }

    // ---- after asking ----

    /// `removeResources(keys, true)` — asks, and calls `done` if they went. False when there is nothing to
    /// ask about.
    pub fn ask_remove(&self, paths: &[ResourcePath], done: impl Fn() + 'static) -> bool {
        let removable = self.removable(paths);
        if removable.is_empty() {
            return false;
        }
        let question: Text = match removable.len() {
            1 => "editor.remove.confirm".into(),
            count => {
                let lang = self.kit.game.localization();
                Text::literal(lang.format("editor.remove.confirm_multiple", &[&count]))
            }
        };
        let own = self.clone();
        let title = "ldlib.gui.editor.menu.remove";
        self.show(&Dialog::check(&self.kit, title, question, move |is_sure| {
            if is_sure && own.remove(&removable) > 0 {
                done();
            }
        }))
    }

    /// `copyResource` and `copyResources` — asks where the copies should go, and of a single one what it
    /// should be called. `done` gets those that are in this provider.
    ///
    /// Where is a question because beside the original is no place for what is built in, and copying is how
    /// one gets a version of that to change.
    pub fn ask_copy(
        &self,
        paths: &[ResourcePath],
        done: impl Fn(Vec<ResourcePath>) + 'static,
    ) -> bool {
        let there = paths.iter().filter(|path| self.provider.has(path));
        let paths: Vec<_> = there.cloned().collect();
        if paths.is_empty() {
            return false;
        }
        let targets = self.library.writable();
        if targets.is_empty() {
            let (title, info) = ("ldlib.gui.editor.menu.copy", "editor.copy.no_target");
            return self.show(&Dialog::notice(&self.kit, title, info));
        }
        let kit = &self.kit;
        let lang = kit.game.localization();
        let own = targets
            .iter()
            .position(|target| Rc::ptr_eq(target, &self.provider));
        let selector = kit.element(Selector::new(kit));
        selector.add_class("__copy-target-selector__");
        selector.layout().width(FULL);
        if let Some(widget) = selector.widget::<Selector>() {
            let (rows, shown) = (kit.clone(), targets.clone());
            widget.set_row(move |index| {
                let target = index.as_u64().and_then(|index| shown.get(index as usize));
                match target {
                    Some(target) => {
                        let name = target.shown_name(&rows.game.localization());
                        rows.icon_row(Some(target.icon()), name)
                    }
                    None => rows.text_row(""),
                }
            });
            widget.set_candidates((0..targets.len()).map(Value::from));
            widget.set_value(json!(own.unwrap_or(0)), false);
        }
        let name = match &paths[..] {
            [path] => {
                let field = kit.element(TextField::new(kit));
                field.add_class("__copy-name-field__");
                field.layout().width(FULL);
                if let Some(field) = field.widget::<TextField>() {
                    field.set_char_validator(is_name_char);
                    field.set_value(self.copy_name(path), false);
                }
                Some(field)
            }
            _ => None,
        };
        let dialog = kit.element(Dialog::new(kit));
        let Some(widget) = dialog.widget::<Dialog>() else {
            return false;
        };
        widget.set_title("ldlib.gui.editor.menu.copy_to");
        let lines = kit.element(Plain);
        lines.layout().width(FULL).gap_all(2.0);
        lines.add_child(&match paths.len() {
            1 => kit.text_row("editor.copy.target"),
            count => {
                let text = lang.format("editor.copy.target_multiple", &[&count]);
                kit.text_row(Text::literal(text))
            }
        });
        lines.add_child(&selector);
        if let Some(name) = &name {
            lines.add_child(&kit.text_row("editor.copy.name"));
            lines.add_child(name);
        }
        widget.content.add_child(&lines);
        if let Some(selector) = selector.widget::<Selector>() {
            // Its list is in the root, and a press there is one beside the dialog.
            widget.add_external(&selector.dialog);
        }
        let own = self.clone();
        widget.add_confirm(move || {
            let target = selector.widget::<Selector>().map(Selector::value);
            let target = target.and_then(|index| index.as_u64());
            let target = target.and_then(|index| targets.get(index as usize));
            let field = name.as_ref().and_then(UIElement::widget::<TextField>);
            let name = field.map(|field| field.raw_text().trim().to_owned());
            let Some(target) = target.filter(|_| name.as_deref() != Some("")) else {
                return;
            };
            let copies = own.copy_to(&paths, target, name.as_deref());
            if Rc::ptr_eq(target, &own.provider) {
                done(copies);
            }
        });
        widget.add_cancel();
        self.show(&dialog)
    }

    // ---- menus ----

    /// `addDefault` and `onCreateMenu` — the entries that make a new resource. `added` gets where each is.
    pub fn add_presets(&self, menu: &mut MenuBuilder, added: impl Fn(&ResourcePath) + 'static) {
        if !self.provider.can_add() {
            return;
        }
        let added: Rc<dyn Fn(&ResourcePath)> = Rc::new(added);
        let presets = &self.library.kind.presets;
        let entry = (icon("add_file"), "ldlib.gui.editor.menu.add_resource");
        let run = |index: usize| {
            let (own, added) = (self.clone(), Rc::clone(&added));
            move || {
                let preset = &own.library.kind.presets[index];
                if let Some(path) = own.add((preset.make)(), &preset.file_name) {
                    added(&path);
                }
            }
        };
        match presets.len() {
            0 => {}
            1 => {
                menu.leaf(entry, run(0));
            }
            _ => {
                menu.branch(entry, |menu| {
                    for (index, preset) in presets.iter().enumerate() {
                        let key = (preset.icon.clone(), preset.name.as_str());
                        menu.leaf(key, run(index));
                    }
                });
            }
        }
    }

    /// `Behavior.appendContextMenu` and `onMenu` — what the kind has to say about one resource.
    pub fn add_kind_entries(&self, menu: &mut MenuBuilder, path: &ResourcePath) {
        let value = self.provider.get(path);
        if let (Some(add), Some(value)) = (&self.library.kind.menu, value) {
            add(&self.kit, &value, menu);
        }
    }

    /// `ClipboardManager.copyDirect`, of the paths, one in each line.
    pub fn copy_paths(&self, paths: &[ResourcePath]) {
        let paths: Vec<_> = paths.iter().map(ResourcePath::to_string).collect();
        self.kit.game.set_clipboard(&paths.join("\n"));
    }
}

/// Shows a dialog over the UI that `owner` is in. False when it is in none.
pub(in crate::editor) fn show_over(owner: &WeakUIElement, dialog: &UIElement) -> bool {
    let ui = owner.upgrade().and_then(|owner| owner.ui());
    let widget = dialog.widget::<Dialog>();
    ui.zip(widget)
        .is_some_and(|(ui, widget)| widget.show(ui.root()))
}

/// The sizes a menu offers, by the names of them.
const SIZES: [(&str, i32); 4] = [
    ("editor.small", 15),
    ("editor.medium", 30),
    ("editor.large", 50),
    ("editor.extra_large", 100),
];

/// The two entries every menu of a grid has: whether it is a list, and how large the cells are. `set` gets
/// what both are then.
pub(in crate::editor) fn add_view_options<W: crate::gui::ui::widget::Widget>(
    menu: &mut MenuBuilder,
    owner: &UIElement,
    (is_list, width): (bool, i32),
    set: fn(&W, (bool, i32)),
) {
    let mark = |is_on: bool| {
        if is_on {
            icon("check_sprite")
        } else {
            Default::default()
        }
    };
    let run = |look: (bool, i32)| {
        let set = weakly(owner, set);
        move || set(look)
    };
    menu.leaf((mark(is_list), "editor.list"), run((!is_list, width)));
    menu.branch("ldlib.gui.editor.group.size", |menu| {
        for (name, size) in SIZES {
            menu.leaf((mark(size == width), name), run((is_list, size)));
        }
    });
}

#[cfg(test)]
mod tests {
    use super::super::fixture::{Desk, Folders, answer, dialogs};
    use super::*;
    use crate::gui::ui::elements::fixture::Bench;
    use crate::gui::ui::widget::ModularUI;

    struct Fixture {
        folders: Folders,
        desk: Rc<Desk>,
        ui: ModularUI,
        actions: ResourceActions,
        _bench: Bench,
    }

    impl Fixture {
        /// Over the folder `things`, with `a` that is 1 and `b` that is 2.
        fn new(test: &str) -> Self {
            Self::with(test, ResourceKind::colors(), |index| json!(index))
        }

        fn with(test: &str, kind: ResourceKind, value: fn(i32) -> Value) -> Self {
            let folders = Folders::new(test);
            for (name, index) in [("a", 1), ("b", 2)] {
                let file = format!("things/{name}{}", kind.suffix());
                folders.resource(&file, &kind.name, value(index));
            }
            let bench = Bench::new();
            let root = bench.kit.element("root", "width: 100%; height: 100%");
            let ui = bench.kit.run(&root, 400, 400, "");
            let library = ResourceLibrary::new(kind, &folders.files);
            let provider = library.add_folder(Path::new("things")).unwrap().unwrap();
            let desk = Rc::new(Desk::default());
            let host: Rc<dyn ResourceHost> = Rc::clone(&desk) as _;
            let actions = ResourceActions::new(&bench.tools, &host, &library, &provider, &root);
            Self {
                folders,
                desk,
                ui,
                actions,
                _bench: bench,
            }
        }

        fn path(&self, name: &str) -> ResourcePath {
            self.actions.provider.path_for(name).unwrap()
        }

        /// What there is, as `name=value`.
        fn all(&self) -> String {
            let provider = &self.actions.provider;
            // As somebody else sees it, too.
            provider.refresh();
            let paths = provider.paths();
            let shown = paths.iter().map(|path| {
                let value = provider.get(path).unwrap();
                format!("{}={value}", provider.name_of(path))
            });
            shown.collect::<Vec<_>>().join(" ")
        }

        fn name(&self, path: Option<&ResourcePath>) -> String {
            self.actions.provider.name_of(path.unwrap()).to_owned()
        }
    }

    #[test]
    fn a_new_one_has_a_name_that_is_free_and_can_be_taken_back() {
        let fixture = Fixture::new("add");
        let actions = &fixture.actions;
        let added = actions.add(json!(5), " ");
        assert_eq!(fixture.name(added.as_ref()), "new_res");
        let again = actions.add(json!(6), "a");
        assert_eq!(fixture.name(again.as_ref()), "a_1");
        let odd = actions.add(json!(7), "x:y/z");
        assert_eq!(fixture.name(odd.as_ref()), "x_y_z");
        assert_eq!(fixture.all(), "a=1 a_1=6 b=2 new_res=5 x_y_z=7");
        fixture.desk.undo();
        fixture.desk.undo();
        assert_eq!(fixture.all(), "a=1 b=2 new_res=5");
        fixture.desk.redo();
        assert_eq!(fixture.all(), "a=1 a_1=6 b=2 new_res=5");
        // What cannot be written is not there, and that is said.
        assert_eq!(actions.add(json!("red"), "bad"), None);
        assert_eq!(dialogs(&fixture.ui).len(), 1);
        let built_in = Rc::clone(&actions.library.providers()[0]);
        let actions = ResourceActions {
            provider: built_in,
            ..actions.clone()
        };
        assert_eq!(actions.add(json!(1), "c"), None);
        assert!(actions.duplicate(&actions.provider.paths()).is_empty());
    }

    #[test]
    fn a_rename_onto_a_name_that_is_taken_takes_the_next() {
        let fixture = Fixture::new("rename");
        let actions = &fixture.actions;
        let (a, b) = (fixture.path("a"), fixture.path("b"));
        let open = actions.library.open(&actions.provider, &a);
        let to = actions.rename(&a, " b ").unwrap();
        assert_eq!(fixture.name(Some(&to)), "b (1)");
        assert_eq!(fixture.all(), "b (1)=1 b=2");
        assert_eq!(open.name(), "b (1)", "what is open goes along");
        fixture.desk.undo();
        assert_eq!(
            (fixture.all().as_str(), open.name().as_str()),
            ("a=1 b=2", "a")
        );
        fixture.desk.redo();
        assert_eq!(open.name(), "b (1)");
        fixture.desk.undo();

        assert_eq!(actions.rename(&b, "b"), Some(b.clone()), "nothing to do");
        assert_eq!(fixture.desk.len(), 0);
        for name in ["", "  ", "x/y", "..", "a:b"] {
            assert_eq!(actions.rename(&b, name), None, "{name:?}");
        }
        assert_eq!(actions.rename(&fixture.path("nobody"), "c"), None);
        // On some disks this is the same file.
        let to = actions.rename(&b, "B").unwrap();
        assert_eq!(fixture.name(Some(&to)), "B");
        assert_eq!(fixture.all(), "a=1 B=2");
    }

    #[test]
    fn copies_go_beside_the_original_or_somewhere_else() {
        let fixture = Fixture::new("copy");
        let actions = &fixture.actions;
        let both = [fixture.path("a"), fixture.path("b")];
        assert_eq!(actions.duplicate(&both).len(), 2);
        actions.duplicate(&both[..1]);
        assert_eq!(fixture.all(), "a=1 a_copy=1 a_copy_1=1 b=2 b_copy=2");
        fixture.desk.undo();
        fixture.desk.undo();
        assert_eq!(fixture.all(), "a=1 b=2");

        // What is built in can only be changed as a copy.
        let library = &actions.library;
        let built_in = ResourceActions {
            provider: Rc::clone(&library.providers()[0]),
            ..actions.clone()
        };
        let names = ["white", "transparent white"];
        let paths = names.map(|name| built_in.provider.path_for(name).unwrap());
        let copies = built_in.copy_to(&paths, &actions.provider, None);
        assert_eq!(copies.len(), 2);
        assert_eq!(
            fixture.all(),
            "a=1 b=2 transparent white=-1996488705 white=-1"
        );
        assert!(actions.provider.is_writable(&copies[0]));
        // Two that would have the same name do not get in each other's way.
        let copies = built_in.copy_to(&paths, &actions.provider, Some("c"));
        assert_eq!(fixture.name(Some(&copies[1])), "c_1");
    }

    #[test]
    fn what_is_removed_comes_back() {
        let fixture = Fixture::new("remove");
        let actions = &fixture.actions;
        let both = [fixture.path("a"), fixture.path("b"), fixture.path("nobody")];
        assert_eq!(actions.remove(&both), 2);
        assert_eq!((fixture.all().as_str(), fixture.desk.len()), ("", 1));
        fixture.desk.undo();
        assert_eq!(fixture.all(), "a=1 b=2");
        assert_eq!(actions.remove(&[]), 0);
        let white = ResourcePath::parse("built-in(white)").unwrap();
        assert!(!actions.ask_remove(&[white], || {}));

        let gone: Rc<RefCell<usize>> = Rc::default();
        let count = Rc::clone(&gone);
        assert!(actions.ask_remove(&both, move || *count.borrow_mut() += 1));
        assert_eq!(fixture.all(), "a=1 b=2", "not before it is said");
        answer(&fixture.ui, None);
        assert_eq!((fixture.all().as_str(), *gone.borrow()), ("", 1));
        // And after that it is gone from the disk as well.
        fixture.desk.undo();
        std::fs::remove_file(fixture.folders.path("things/a.color.json")).unwrap();
        assert_eq!(actions.remove(&both[..1]), 0);
        assert_eq!(dialogs(&fixture.ui).len(), 1, "it could not be");
    }

    #[test]
    fn what_somebody_else_put_there_is_left_alone() {
        let fixture = Fixture::new("conflict");
        let actions = &fixture.actions;
        let write = |name: &str, color: i32| {
            let file = format!("things/{name}.color.json");
            fixture.folders.resource(&file, "color", json!(color));
        };
        let complaints = || {
            let dialogs = dialogs(&fixture.ui);
            dialogs.iter().for_each(|dialog| {
                dialog.remove_self();
            });
            dialogs.len()
        };
        // One of the two is there again, and the other comes back all the same.
        actions.remove(&[fixture.path("a"), fixture.path("b")]);
        write("a", 77);
        fixture.desk.undo();
        assert_eq!((fixture.all().as_str(), complaints()), ("a=77 b=2", 1));
        fixture.desk.redo();
        assert_eq!((fixture.all().as_str(), complaints()), ("a=77", 1));

        actions.add(json!(5), "new");
        write("new", 500);
        fixture.desk.undo();
        assert_eq!((fixture.all().as_str(), complaints()), ("a=77 new=500", 1));
        fixture.desk.redo();
        assert_eq!((fixture.all().as_str(), complaints()), ("a=77 new=500", 1));
    }

    #[test]
    fn a_colour_is_edited_in_a_dialog() {
        let fixture = Fixture::new("dialog");
        let actions = &fixture.actions;
        let a = fixture.path("a");
        assert!(actions.open(&a));
        let selector = fixture.ui.select("color-selector").remove(0);
        let selector = selector.widget::<ColorSelector>().unwrap();
        assert_eq!(selector.value(), 1);
        selector.set_value(-1, true);
        assert_eq!(fixture.all(), "a=1 b=2");
        answer(&fixture.ui, None);
        assert_eq!(fixture.all(), "a=-1 b=2");
        fixture.desk.undo();
        assert_eq!(fixture.all(), "a=1 b=2");
        // Nothing was changed, so there is nothing to undo.
        let before = fixture.desk.len();
        actions.open(&a);
        answer(&fixture.ui, None);
        assert_eq!(fixture.desk.len(), before);
        let built_in = ResourceActions {
            provider: Rc::clone(&actions.library.providers()[0]),
            ..actions.clone()
        };
        assert!(!built_in.open(&ResourcePath::parse("built-in(white)").unwrap()));
    }

    #[test]
    fn a_texture_is_edited_in_the_inspector_and_a_view_can_only_look() {
        let red = |_| json!("#ffff0000");
        let fixture = Fixture::with("inspector", ResourceKind::textures(), red);
        let actions = &fixture.actions;
        let a = fixture.path("a");
        assert!(actions.open(&a));
        let row = fixture.desk.rows.borrow_mut().pop().unwrap();
        let ConfiguratorKind::Value(value) = &row.kind else {
            panic!("a row with a value");
        };
        assert_eq!(
            (row.name.as_str(), value.value()),
            ("a", json!("#ffff0000"))
        );
        value.edit(json!("#ff00ff00")).unwrap();
        assert_eq!(
            actions.provider.get(&a).as_deref(),
            Some(&json!("#ff00ff00"))
        );
        let b = actions.rename(&a, "c").unwrap();
        value.edit(json!("empty")).unwrap();
        assert_eq!(actions.provider.get(&b).as_deref(), Some(&json!("empty")));

        let kind = ResourceKind {
            built_in: vec![("own".to_owned(), json!(1))],
            ..ResourceKind::new("graph", Default::default(), Editing::View)
        };
        let fixture = Fixture::with("view", kind, |index| json!(index));
        let library = &fixture.actions.library;
        let built_in = ResourceActions {
            provider: Rc::clone(&library.providers()[0]),
            ..fixture.actions.clone()
        };
        assert!(built_in.open(&built_in.provider.paths()[0]));
        assert!(fixture.actions.open(&fixture.path("a")));
        assert!(!fixture.actions.open(&fixture.path("nobody")));
        let views = fixture.desk.views.borrow();
        let titles: Vec<_> = views.iter().map(OpenResource::title).collect();
        assert_eq!(titles, ["own (read-only)", "a"]);
    }

    #[test]
    fn where_a_copy_goes_is_asked() {
        let fixture = Fixture::new("ask");
        let actions = &fixture.actions;
        let here: Rc<RefCell<Vec<ResourcePath>>> = Rc::default();
        let ask = |paths: &[ResourcePath]| {
            let here = Rc::clone(&here);
            assert!(actions.ask_copy(paths, move |copies| {
                here.replace(copies);
            }));
            fixture.ui.select(".__copy-target-selector__").remove(0)
        };
        let a = fixture.path("a");
        ask(std::slice::from_ref(&a));
        answer(&fixture.ui, Some("c"));
        assert_eq!(fixture.all(), "a=1 b=2 c=1");
        assert_eq!(fixture.name(here.take().first()), "c");
        // To the folder for all, which is the first there is.
        let selector = ask(&[a.clone(), fixture.path("b")]);
        assert!(fixture.ui.select(".__copy-name-field__").is_empty());
        selector
            .widget::<Selector>()
            .unwrap()
            .set_value(json!(0), true);
        answer(&fixture.ui, None);
        assert_eq!(
            (fixture.all().as_str(), here.take().len()),
            ("a=1 b=2 c=1", 0)
        );
        let global = &actions.library.providers()[1];
        assert_eq!(
            (global.name(), global.paths().len()),
            ("global".to_owned(), 2)
        );
        ask(std::slice::from_ref(&a));
        answer(&fixture.ui, Some(""));
        assert_eq!(fixture.all(), "a=1 b=2 c=1", "it has to have a name");
        assert!(!actions.ask_copy(&[], |_| {}));
        actions.copy_paths(&[a, fixture.path("b")]);
    }
}
