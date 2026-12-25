//! `IConfigurable`, `IToggleConfigurable`, `IConfigurableHistory`, `EditAction`,
//! `SerializableRecordAction` and `annotation/` — what a configurable object is, and how an edit to
//! one is taken back.
//!
//! # The tree
//!
//! Java's accessors build widgets: a `Configurator` is a `UIElement` holding a supplier and a
//! consumer. The widgets are the `ui/` package's business, so what is built here is the description
//! they are drawn from. A [`Configurator`] is one row, its [`Editor`] says which widget it needs, and
//! its [`Binding`] is the supplier and the consumer. Three things the widgets did by hand follow:
//!
//! - **Ticking.** `forceUpdate` made a widget poll its supplier. [`ValueConfigurator::value`] always
//!   reads the field, and [`ValueConfigurator::children`] is worked out when it is asked for, so
//!   there is no copy to go stale. The flag is still carried, for a widget that does keep one.
//! - **Copy and paste.** Every accessor set up a defensive copy and a class to match on. A
//!   [`Value`] is already a copy, and [`Editor::accept`] is the match.
//! - **The change event.** [`ValueConfigurator::edit`] returns the [`EditAction`] instead.
//!
//! # `annotation/`
//!
//! | Java | Here |
//! |---|---|
//! | `@Configurable` | [`Configurable`] |
//! | `@ConfigNumber` | [`ConfigNumber`] and [`NumberType`] |
//! | `@ConfigSelector` `@ConfigList` `@ConfigSearch` | [`ConfigSelector`] [`ConfigList`] [`ConfigSearch`], holding closures where Java names a method to look up |
//! | `@ConfigHeader` | [`ConfigHeader`] |
//! | `@ConfigRL` | [`Configurable::registry`] |
//! | `@ConfigColor` `@ConfigHDR` | [`Configurable::color`]. Markers, but an `i32` cannot say that it is a colour |
//! | `@DefaultValue` | [`Configurable::default`]. Its three arrays exist because an annotation cannot hold a `Vector3f`; a [`Value`] can, so nothing has to be parsed back out of them |
//! | `@ConfigSetter` | gone: it names the method that writes a field, which is the `set` closure of a [`ManagedKey`](crate::syncdata::ManagedKey) |
//!
//! Three members of `@Configurable` went as well. `key` and `persisted` are
//! [`ManagedKey::persistent_key`](crate::syncdata::ManagedKey::persistent_key) and
//! [`ManagedKey::persisted`](crate::syncdata::ManagedKey::persisted), and `subFlattenPersisted` is
//! about the save format, which is `PersistedParser`'s.
//!
//! # What `undo` means for a record
//!
//! A [`RecordAction`] holds one state, the one the object was in when it was recorded, and both
//! `execute` and `undo` go back to it. That is Java's behaviour and not a slip: a history stack steps
//! back by executing the entry *before* the one it drops. `IConfigurableHistory.record` returns the entry
//! instead of pushing it, because the stack is the editor's: a
//! [`HistoryStack`](crate::utils::history::HistoryStack) of states, see
//! [`persisted`](crate::syncdata::persisted) for how those two go together.

use std::any::{Any, type_name};
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, from_value, json, to_value};
use uuid::Uuid;

use super::ui::CustomEditor;
use crate::math::HDRColor;
use crate::syncdata::{PersistedSerializable, encode};
use crate::utils::data::CompoundTag;
use crate::utils::search::ISearch;

/// `EditAction` — something done, and how to undo it.
///
/// An interface in Java with two kinds of implementation, which `HistoryStack` tells apart by
/// `instanceof`. Here they are variants, and a mod's own action is a [`EditAction::of`].
#[derive(Clone)]
pub enum EditAction {
    /// `EditAction.of(execute, undo)`.
    Run {
        execute: Rc<dyn Fn()>,
        undo: Rc<dyn Fn()>,
    },
    /// `SerializableRecordAction`.
    Record(RecordAction),
    /// Two merged actions, executed in this order and undone in the other.
    Both(Box<EditAction>, Box<EditAction>),
}

impl EditAction {
    /// `EditAction.of(execute, undo)`.
    pub fn of(execute: impl Fn() + 'static, undo: impl Fn() + 'static) -> Self {
        Self::Run {
            execute: Rc::new(execute),
            undo: Rc::new(undo),
        }
    }

    /// `execute`. False when a snapshot could not be restored.
    pub fn execute(&self) -> bool {
        match self {
            Self::Run { execute, .. } => {
                execute();
                true
            }
            Self::Record(record) => record.execute(),
            Self::Both(first, second) => {
                let first = first.execute();
                second.execute() && first
            }
        }
    }

    /// `undo`. False when a snapshot could not be restored.
    pub fn undo(&self) -> bool {
        match self {
            Self::Run { undo, .. } => {
                undo();
                true
            }
            Self::Record(record) => record.undo(),
            Self::Both(first, second) => {
                let second = second.undo();
                first.undo() && second
            }
        }
    }

    /// `mergeExecuteAfter(other)` — one action that executes `other` and then this.
    pub fn merge_execute_after(self, other: EditAction) -> Self {
        Self::Both(Box::new(other), Box::new(self))
    }

    /// `mergeExecuteBefore(other)` — one action that executes this and then `other`.
    pub fn merge_execute_before(self, other: EditAction) -> Self {
        Self::Both(Box::new(self), Box::new(other))
    }
}

/// `SerializableRecordAction` — an object's state at one moment, to go back to. See the module
/// header for why `undo` and `execute` do the same.
///
/// The callbacks take no argument where Java passes the object: whoever sets one has the handle.
#[derive(Clone)]
pub struct RecordAction {
    target: Rc<dyn Any>,
    take: Rc<dyn Fn() -> Value>,
    restore: Rc<dyn Fn(&Value) -> bool>,
    snapshot: Value,
    on_execute: Option<Rc<dyn Fn()>>,
    on_undo: Option<Rc<dyn Fn()>>,
}

impl RecordAction {
    /// `SerializableRecordAction.of(serializable)` — record the whole object through serde.
    ///
    /// A state serde cannot write is recorded as null. Restoring that is refused, unless null is
    /// something a `T` can be.
    pub fn of<T: Serialize + DeserializeOwned + 'static>(target: &Rc<RefCell<T>>) -> Self {
        Self::with(
            target,
            |object| encode(object),
            |object, snapshot| match from_value(snapshot.clone()) {
                Ok(restored) => {
                    *object = restored;
                    true
                }
                Err(_) => false,
            },
        )
    }

    /// `SerializableRecordAction.of(serializable, snapshotter, restorer)` — record only what
    /// `snapshotter` picks. `restorer` returns whether it could use the snapshot.
    pub fn with<T: 'static>(
        target: &Rc<RefCell<T>>,
        snapshotter: impl Fn(&T) -> Value + 'static,
        restorer: impl Fn(&mut T, &Value) -> bool + 'static,
    ) -> Self {
        let (read, write) = (Rc::clone(target), Rc::clone(target));
        Self::from_parts(
            Rc::clone(target) as Rc<dyn Any>,
            move || snapshotter(&read.borrow()),
            move |snapshot| restorer(&mut write.borrow_mut(), snapshot),
        )
    }

    /// For a target that is read through its keys, which borrow it themselves.
    pub(super) fn from_parts(
        target: Rc<dyn Any>,
        take: impl Fn() -> Value + 'static,
        restore: impl Fn(&Value) -> bool + 'static,
    ) -> Self {
        let snapshot = take();
        Self {
            target,
            take: Rc::new(take),
            restore: Rc::new(restore),
            snapshot,
            on_execute: None,
            on_undo: None,
        }
    }

    /// The recorded state.
    pub fn snapshot(&self) -> &Value {
        &self.snapshot
    }

    /// `updateSnapshot` — record the state the object is in now instead. A stack does this rather
    /// than keep one entry per keystroke.
    pub fn update_snapshot(&mut self) {
        self.snapshot = (self.take)();
    }

    /// Whether both record one object: Java compares the public `serializable` field for this.
    pub fn same_target(&self, other: &RecordAction) -> bool {
        std::ptr::addr_eq(Rc::as_ptr(&self.target), Rc::as_ptr(&other.target))
    }

    /// `setOnExecute`, and `Handle.setOnExecute`.
    pub fn on_execute(self, callback: impl Fn() + 'static) -> Self {
        Self {
            on_execute: Some(Rc::new(callback)),
            ..self
        }
    }

    /// `setOnUndo`, and `Handle.setOnUndo`.
    pub fn on_undo(self, callback: impl Fn() + 'static) -> Self {
        Self {
            on_undo: Some(Rc::new(callback)),
            ..self
        }
    }

    /// `setOnAction` — one callback for both.
    pub fn on_action(self, callback: impl Fn() + 'static) -> Self {
        let callback: Rc<dyn Fn()> = Rc::new(callback);
        Self {
            on_execute: Some(Rc::clone(&callback)),
            on_undo: Some(callback),
            ..self
        }
    }

    /// `execute` — restore the snapshot. False when not all of it could be. The callback runs either
    /// way, because what it redraws may have changed in part.
    pub fn execute(&self) -> bool {
        self.go_back(&self.on_execute)
    }

    /// `undo` — the same, with the other callback.
    pub fn undo(&self) -> bool {
        self.go_back(&self.on_undo)
    }

    fn go_back(&self, callback: &Option<Rc<dyn Fn()>>) -> bool {
        let restored = (self.restore)(&self.snapshot);
        if let Some(callback) = callback {
            callback();
        }
        restored
    }
}

/// `IConfigurableHistory` — records the object's current state, to be called after each edit.
///
/// `ofSerializable(x)` is `Rc::new(move || RecordAction::of(&x))` and `ofSnapshot` is the same over
/// [`RecordAction::with`]. `Handle` is the [`RecordAction`] itself.
pub type ConfigurableHistory = Rc<dyn Fn() -> RecordAction>;

/// `IConfigurable` — something that can describe its own editor.
///
/// Java's default `buildConfigurator` reflects over `this`. The object that has something to reflect
/// over here is a [`Configured`](super::parser::Configured), so there the default is an `impl`.
/// `IConfigurable.create(consumer)` is any closure taking the group.
pub trait IConfigurable {
    /// `buildConfigurator` — add this object's rows to `father`.
    fn build_configurator(&self, father: &mut ConfiguratorGroup);

    /// `createDirectConfigurator` — the rows in a group of their own.
    fn create_direct_configurator(&self) -> Configurator {
        let mut group = ConfiguratorGroup::default();
        self.build_configurator(&mut group);
        Configurator::new("", ConfiguratorKind::Group(group))
    }

    /// `createHistoryRecorder` — `None` when edits to this object are not tracked.
    fn create_history_recorder(&self) -> Option<ConfigurableHistory> {
        None
    }

    /// `getConfigurableName` — the type's simple name. A registered object overrides it with the name
    /// it is registered under, which Java finds out by `instanceof`.
    fn configurable_name(&self) -> String {
        let full = type_name::<Self>();
        let plain = full.split('<').next().unwrap_or(full);
        plain.rsplit("::").next().unwrap_or(plain).to_string()
    }
}

impl<F: Fn(&mut ConfiguratorGroup)> IConfigurable for F {
    fn build_configurator(&self, father: &mut ConfiguratorGroup) {
        self(father);
    }

    /// Empty, as the simple name of Java's anonymous class is.
    fn configurable_name(&self) -> String {
        String::new()
    }
}

/// The key [`IToggleConfigurable`] saves its state under.
const ENABLE_KEY: &str = "_enable";

/// `IToggleConfigurable` — an object that can be switched off, and then saves nothing but that.
///
/// `buildConfigurator`'s toggle is [`Configured::toggled`](super::parser::Configured::toggled). It
/// writes to the object long after the call, so it needs the shared handle and not a `&self`.
pub trait IToggleConfigurable: PersistedSerializable {
    /// `isEnable`.
    fn is_enable(&self) -> bool;

    /// `setEnable`.
    fn set_enable(&mut self, enable: bool);

    /// `skipDisableSerialize` — whether a disabled object leaves its data out of the save.
    fn skip_disable_serialize(&self) -> bool {
        true
    }

    /// `serializeNBT`.
    fn serialize_nbt(&self) -> CompoundTag {
        let mut data = CompoundTag::new();
        if self.is_enable() || !self.skip_disable_serialize() {
            self.save_to(&mut data);
        }
        data.insert(ENABLE_KEY.into(), json!(self.is_enable()));
        data
    }

    /// `deserializeNBT`. Without the key the object is disabled, as `CompoundTag.getBoolean` has it.
    /// NBT has no booleans, so a number that is not zero counts as true.
    fn deserialize_nbt(&mut self, tag: &CompoundTag) {
        let enable = tag
            .get(ENABLE_KEY)
            .is_some_and(|v| v.as_bool().or(v.as_f64().map(|n| n != 0.0)) == Some(true));
        self.set_enable(enable);
        if enable || !self.skip_disable_serialize() {
            self.load_from(tag);
        }
    }
}

/// `@Configurable`, together with whatever other annotations sit on the same field.
///
/// Built with struct update syntax over [`Configurable::default`], which is the bare annotation.
#[derive(Clone)]
pub struct Configurable {
    /// `name`. Empty is the field's or the type's own.
    pub name: String,
    /// `showName`.
    pub show_name: bool,
    /// `tips`.
    pub tips: Vec<String>,
    /// `collapse` — whether a group or a list starts folded.
    pub collapse: bool,
    /// `canCollapse`.
    pub can_collapse: bool,
    /// `forceUpdate`.
    pub force_update: bool,
    /// `subFlattenConfigurable` — put a nested object's rows straight into the parent's group.
    pub flatten: bool,
    /// `@DefaultValue`, as a value of the field's own type. On a list it is a new *element's*, as in
    /// Java, where the annotation is handed on to the element accessor.
    pub default: Option<Value>,
    /// `@ConfigHeader`.
    pub header: Option<ConfigHeader>,
    /// `@ConfigNumber`. On a row of several numbers it holds for each.
    pub number: Option<ConfigNumber>,
    /// `@ConfigSelector`.
    pub selector: Option<ConfigSelector>,
    /// `@ConfigList`.
    pub list: Option<ConfigList>,
    /// `@ConfigRL` — where a resource location points.
    pub registry: Option<Registry>,
    /// `@ConfigColor` or `@ConfigHDR`.
    pub color: Option<ColorMode>,
    /// `@ConfigSearch`. Takes the place of the type's accessor.
    pub search: Option<ConfigSearch>,
}

impl Default for Configurable {
    fn default() -> Self {
        Self {
            name: String::new(),
            show_name: true,
            tips: Vec::new(),
            collapse: true,
            can_collapse: true,
            force_update: true,
            flatten: false,
            default: None,
            header: None,
            number: None,
            selector: None,
            list: None,
            registry: None,
            color: None,
            search: None,
        }
    }
}

impl Configurable {
    /// The label to show for something called `own_name`. Empty when the name is hidden.
    pub fn label(&self, own_name: &str) -> String {
        match (self.show_name, self.name.is_empty()) {
            (false, _) => String::new(),
            (true, true) => own_name.to_string(),
            (true, false) => self.name.clone(),
        }
    }
}

/// `@ConfigHeader` — a heading above a field.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConfigHeader {
    /// `value`.
    pub label: String,
    /// `topMargin`.
    pub top_margin: i32,
}

impl ConfigHeader {
    /// With the annotation's default margin.
    pub fn new(label: impl Into<String>) -> Self {
        Self {
            label: label.into(),
            top_margin: 5,
        }
    }
}

/// `@ConfigNumber` — the range a number may be in, and how far one notch of the wheel moves it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ConfigNumber {
    /// `range[0]`. Also the default of a number field that declares no other.
    pub min: f64,
    /// `range[1]`.
    pub max: f64,
    /// `wheel`. Zero is the type's usual step.
    pub wheel: f64,
    /// `type`. Only a [`Range`](crate::math::Range) needs it, because only its endpoints do not know
    /// what kind of number they are.
    pub kind: NumberType,
}

impl ConfigNumber {
    /// A range, with everything else as the annotation has it by default.
    pub fn range(min: f64, max: f64) -> Self {
        Self {
            min,
            max,
            wheel: 0.0,
            kind: NumberType::Auto,
        }
    }
}

/// `ConfigNumber.Type`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum NumberType {
    /// Whatever the field is.
    #[default]
    Auto,
    Integer,
    Float,
    Double,
    Long,
    Short,
    Byte,
}

impl NumberType {
    /// The constants' `min`, `max` and `wheel`. `AUTO` has nulls there, and gets a double's.
    pub fn limits(self) -> (f64, f64, f64) {
        match self {
            Self::Integer => (i32::MIN.into(), i32::MAX.into(), 1.0),
            Self::Float => (f32::MIN.into(), f32::MAX.into(), 0.1),
            Self::Auto | Self::Double => (f64::MIN, f64::MAX, 0.1),
            Self::Long => (i64::MIN as f64, i64::MAX as f64, 1.0),
            Self::Short => (i16::MIN.into(), i16::MAX.into(), 1.0),
            Self::Byte => (i8::MIN.into(), i8::MAX.into(), 1.0),
        }
    }

    /// `Number.intValue()`, `floatValue()` and the rest: `value` as this type, cut down to fit.
    /// `None` when it is no number.
    pub fn cast(self, value: &Value) -> Option<Value> {
        let (min, max, _) = self.limits();
        let float = value.as_f64()?.clamp(min, max);
        Some(match self {
            Self::Auto => value.clone(),
            Self::Integer => json!(float as i32),
            Self::Float => json!(float as f32),
            Self::Double => json!(float),
            // Straight from the integer where there is one: past 2^53 a double skips some.
            Self::Long => json!(value.as_i64().unwrap_or(float as i64)),
            Self::Short => json!(float as i16),
            Self::Byte => json!(float as i8),
        })
    }
}

/// `@ConfigSelector` — pick from a list.
#[derive(Clone)]
pub struct ConfigSelector {
    /// `candidate`. On an enum these narrow its constants down, and none means all of them.
    pub candidates: Vec<Value>,
    /// `max` — how many are shown before the list scrolls.
    pub max: usize,
    /// `subConfiguratorBuilder` — more rows, depending on what is picked.
    pub sub_configurator: Option<SubConfigurator>,
}

/// What `@ConfigSelector.subConfiguratorBuilder` names: `void method(T value, ConfiguratorGroup)`.
pub type SubConfigurator = Rc<dyn Fn(&Value, &mut ConfiguratorGroup)>;

impl Default for ConfigSelector {
    fn default() -> Self {
        Self {
            candidates: Vec::new(),
            max: 5,
            sub_configurator: None,
        }
    }
}

/// `@ConfigList` — what may be done to a list, and what its elements look like.
#[derive(Clone)]
pub struct ConfigList {
    /// `configuratorMethod` — builds an element's row in place of the element type's accessor.
    pub configurator: Option<Rc<dyn Fn(Binding) -> Configurator>>,
    /// `addDefaultMethod` — makes a new element.
    pub add_default: Option<Rc<dyn Fn() -> Value>>,
    /// `canAdd`.
    pub can_add: bool,
    /// `canRemove`.
    pub can_remove: bool,
    /// `canReorder`.
    pub can_reorder: bool,
}

impl Default for ConfigList {
    fn default() -> Self {
        Self {
            configurator: None,
            add_default: None,
            can_add: true,
            can_remove: true,
            can_reorder: true,
        }
    }
}

/// `@ConfigSearch`, and the `ISearchConfigurator` its method returns, less the candidate's widget.
#[derive(Clone)]
pub struct ConfigSearch {
    /// `ISearchConfigurator.search`, ready for a [`SearchEngine`](crate::utils::search::SearchEngine).
    pub search: Arc<dyn ISearch<Value>>,
    /// `defaultValue`.
    pub default: Value,
    /// `resultText` — what the text field says once a result is picked.
    pub result_text: Rc<dyn Fn(&Value) -> String>,
}

/// Which registry an id is looked up in: `ConfigRL.Type`, and the four accessors that each search one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Registry {
    Block,
    Item,
    Fluid,
    EntityType,
    Font,
    BlockTag,
    ItemTag,
    FluidTag,
    EntityTypeTag,
}

/// `@ConfigColor` and `@ConfigHDR`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ColorMode {
    /// `@ConfigColor` — an `i32` or a `Vec4` that is a colour.
    Color,
    /// `@ConfigHDR` — an emission offset, whose alpha means nothing. On a `Vec4` it is the old
    /// encoding, where `w` is the intensity.
    Hdr,
}

/// The `Supplier` and `Consumer` every accessor is handed.
#[derive(Clone)]
pub struct Binding {
    get: Rc<dyn Fn() -> Value>,
    set: Rc<dyn Fn(Value)>,
    /// The whole field, when this is only a part of it.
    field: Option<Rc<Binding>>,
}

impl Binding {
    /// Over a getter and a setter. A setter may ignore a value it cannot use.
    pub fn new(get: impl Fn() -> Value + 'static, set: impl Fn(Value) + 'static) -> Self {
        Self {
            get: Rc::new(get),
            set: Rc::new(set),
            field: None,
        }
    }

    /// Read the value.
    pub fn get(&self) -> Value {
        (self.get)()
    }

    /// One part of the value, as `() -> supplier.get().x` and `v -> consumer.accept(new …)` are.
    ///
    /// `whole` stands in while there is no usable value, which a nullable field allows. `set` puts a
    /// part back into the whole, or refuses it with `None`.
    pub fn focus<T>(
        &self,
        whole: T,
        get: impl Fn(&T) -> Value + 'static,
        set: impl Fn(T, &Value) -> Option<T> + 'static,
    ) -> Binding
    where
        T: Clone + Serialize + DeserializeOwned + 'static,
    {
        let source = self.clone();
        let read = Rc::new(move || from_value(source.get()).unwrap_or_else(|_| whole.clone()));
        let (current, target) = (Rc::clone(&read), self.clone());
        Binding {
            get: Rc::new(move || get(&read())),
            set: Rc::new(move |part| {
                if let Some(Ok(next)) = set(current(), &part).map(to_value) {
                    (target.set)(next);
                }
            }),
            field: Some(Rc::new(self.field().clone())),
        }
    }

    /// One element of a list.
    pub fn item(&self, index: usize) -> Binding {
        self.focus(
            Vec::<Value>::new(),
            move |list| list.get(index).cloned().unwrap_or(Value::Null),
            move |mut list, value| {
                *list.get_mut(index)? = value.clone();
                Some(list)
            },
        )
    }

    /// The same value with its elements sorted, for a set. A `HashSet` comes back in a new order each
    /// time it is written, which would look like a change and move every row.
    pub fn sorted(&self) -> Binding {
        let source = self.clone();
        // Numbers by size and before the rest, which goes by how it is written.
        let size = |element: &Value| element.as_f64().unwrap_or(f64::INFINITY);
        Binding {
            get: Rc::new(move || {
                let mut value = source.get();
                if let Value::Array(elements) = &mut value {
                    elements.sort_by(|a, b| {
                        let by_size = size(a).total_cmp(&size(b));
                        by_size.then_with(|| a.to_string().cmp(&b.to_string()))
                    });
                }
                value
            }),
            set: Rc::clone(&self.set),
            field: self.field.clone(),
        }
    }

    /// One element of a set, which goes by what it is. A set has no index to go by: it keeps its
    /// elements in an order of its own, where one that is edited moves.
    ///
    /// The binding follows its element through its own edits. Once the element is taken out some
    /// other way, an undo included, it reads null and writes nothing.
    pub fn element(&self, element: Value) -> Binding {
        let held = Rc::new(RefCell::new(element));
        let (shown, source, target) = (Rc::clone(&held), self.clone(), self.clone());
        let contains = |set: &Binding, element: &Value| {
            let elements = set.get();
            elements.as_array().is_some_and(|e| e.contains(element))
        };
        Binding {
            get: Rc::new(move || {
                let element = shown.borrow().clone();
                Some(element)
                    .filter(|e| contains(&source, e))
                    .unwrap_or_default()
            }),
            set: Rc::new(move |next| {
                let current = held.borrow().clone();
                let Value::Array(mut elements) = target.get() else {
                    return;
                };
                let Some(slot) = elements.iter_mut().find(|e| **e == current) else {
                    return;
                };
                *slot = next.clone();
                (target.set)(Value::Array(elements));
                if contains(&target, &next) {
                    held.replace(next);
                }
            }),
            field: Some(Rc::new(self.field().clone())),
        }
    }

    /// Write `value`, and return how to take that back. `None` when nothing changed, be it because
    /// the field already held it, is read-only, or cannot hold it.
    ///
    /// The action restores the **whole field**, even when this is one part of it, because the parts
    /// are not independent: take a [`Range`](crate::math::Range)'s minimum past its maximum and the
    /// two trade places, so putting the old minimum back would not put the old range back.
    pub fn edit(&self, value: Value) -> Option<EditAction> {
        let field = self.field().clone();
        let before = field.get();
        (self.set)(value);
        let after = field.get();
        if before == after {
            return None;
        }
        let redo = field.clone();
        Some(EditAction::of(
            move || (redo.set)(after.clone()),
            move || (field.set)(before.clone()),
        ))
    }

    fn field(&self) -> &Binding {
        self.field.as_deref().unwrap_or(self)
    }
}

/// `Configurator` — one row: a label, and whatever goes beside it.
#[derive(Clone)]
pub struct Configurator {
    /// The label. Empty shows none.
    pub name: String,
    /// `setTips`.
    pub tips: Vec<String>,
    /// `setSourceField` — the field this row was made from, if a parser made it.
    pub source_field: Option<String>,
    /// What is beside the label.
    pub kind: ConfiguratorKind,
}

impl Configurator {
    /// A row with no tips, made by hand.
    pub fn new(name: impl Into<String>, kind: ConfiguratorKind) -> Self {
        Self {
            name: name.into(),
            tips: Vec::new(),
            source_field: None,
            kind,
        }
    }

    /// The value this row edits, if it edits one.
    pub fn as_value(&self) -> Option<&ValueConfigurator> {
        match &self.kind {
            ConfiguratorKind::Value(value) => Some(value),
            _ => None,
        }
    }

    /// The group this row is, if it is one.
    pub fn as_group(&self) -> Option<&ConfiguratorGroup> {
        match &self.kind {
            ConfiguratorKind::Group(group) => Some(group),
            _ => None,
        }
    }
}

/// What a [`Configurator`] is, which in Java is its subclass.
#[derive(Clone)]
pub enum ConfiguratorKind {
    /// `new Configurator(name)` — a label with nothing beside it. What a type without an accessor
    /// gets, so that it is seen to be missing.
    Blank,
    /// `HeaderConfigurator`.
    Header { top_margin: i32 },
    /// `ValueConfigurator`.
    Value(ValueConfigurator),
    /// `ConfiguratorGroup`.
    Group(ConfiguratorGroup),
}

/// `ValueConfigurator` — an editor for one value.
#[derive(Clone)]
pub struct ValueConfigurator {
    /// Which widget it takes.
    pub editor: Editor,
    /// Where the value lives.
    pub binding: Binding,
    /// What is shown while the field holds null.
    pub default: Value,
    /// `forceUpdate`, for a widget that keeps a copy of the value.
    pub force_update: bool,
    /// Works out [`ValueConfigurator::children`].
    pub children: Option<Rc<dyn Fn() -> Vec<Configurator>>>,
}

impl ValueConfigurator {
    /// `getValue` — the field's value, or the default while that is null.
    pub fn value(&self) -> Value {
        match self.binding.get() {
            Value::Null => self.default.clone(),
            value => value,
        }
    }

    /// The rows under this one, for the value as it is now: a vector's components, a list's elements,
    /// what a selector adds for its choice.
    pub fn children(&self) -> Vec<Configurator> {
        self.children.as_ref().map(|c| c()).unwrap_or_default()
    }

    /// `updateValueActively`, and pasting — put `value` in the field, and return how to take that
    /// back. `None` when the editor refuses it or nothing changed.
    pub fn edit(&self, value: Value) -> Option<EditAction> {
        self.binding.edit(self.editor.accept(&value)?)
    }
}

/// `ConfiguratorGroup` — rows under a heading that folds.
#[derive(Clone)]
pub struct ConfiguratorGroup {
    /// `isCollapse`.
    pub collapse: bool,
    /// `isCanCollapse`.
    pub can_collapse: bool,
    /// The switches `IToggleConfigurable` puts in the heading. There is one, unless a toggled object
    /// was flattened into the group of another.
    pub toggles: Vec<Binding>,
    /// `getConfigurators`.
    pub configurators: Vec<Configurator>,
}

impl Default for ConfiguratorGroup {
    fn default() -> Self {
        Self {
            collapse: true,
            can_collapse: true,
            toggles: Vec::new(),
            configurators: Vec::new(),
        }
    }
}

impl ConfiguratorGroup {
    /// `addConfigurator`.
    pub fn add(&mut self, configurator: Configurator) {
        self.configurators.push(configurator);
    }

    /// The row made from the field called `field`, at any depth.
    pub fn find(&self, field: &str) -> Option<&Configurator> {
        self.configurators.iter().find_map(|row| {
            if row.source_field.as_deref() == Some(field) {
                return Some(row);
            }
            row.as_group().and_then(|group| group.find(field))
        })
    }

    /// `IToggleConfigurable.buildConfigurator` — put a switch in the heading. A group cannot be
    /// unfolded while any of its switches is off.
    pub fn add_toggle(&mut self, toggle: Binding) {
        self.toggles.push(toggle);
        self.can_collapse = self.is_enabled();
    }

    /// The switch's `setOnToggleChanged` — flip switch number `index`, and unfold or fold to match.
    /// `None` when there is no such switch or it already was that way.
    pub fn set_enabled(&mut self, index: usize, enabled: bool) -> Option<EditAction> {
        let action = self.toggles.get(index)?.edit(json!(enabled))?;
        self.can_collapse = self.is_enabled();
        self.collapse = !self.can_collapse;
        Some(action)
    }

    /// The switch's `TICK` listener — fold when an object was switched off from elsewhere, such as by
    /// an undo.
    ///
    /// **Deviation.** Java writes `isEnable` back to the object it just read it from, and leaves
    /// `canCollapse` as it was. Here `can_collapse` follows, as it does when the switch is clicked.
    pub fn sync_toggles(&mut self) {
        let enabled = self.is_enabled();
        if self.toggles.is_empty() || self.can_collapse == enabled {
            return;
        }
        self.can_collapse = enabled;
        self.collapse |= !enabled;
    }

    fn is_enabled(&self) -> bool {
        self.toggles
            .iter()
            .all(|toggle| toggle.get() == json!(true))
    }
}

/// Which widget a value takes, and what that widget lets through.
#[derive(Clone)]
pub enum Editor {
    /// `BooleanConfigurator`.
    Toggle,
    /// `NumberConfigurator`.
    Number(NumberEditor),
    /// `StringConfigurator`.
    Text,
    /// `TextAreaConfigurator` — one string per line.
    TextArea,
    /// `StringConfigurator.setResourceLocation`, or with a registry `RegistrySearchComponent` and
    /// `TagKeySearchComponent`.
    Id(Option<Registry>),
    /// `ColorConfigurator`, over a packed ARGB `i32`.
    Color,
    /// `HDRColorConfigurator`, over an [`HDRColor`]. Without alpha the picker leaves it out and always
    /// gives 1. A pasted colour keeps the one it has, as in Java.
    HdrColor { alpha: bool },
    /// `LengthPercentConfigurator`, over `{"value": …, "percent": …}`.
    LengthPercent,
    /// `SelectorConfigurator`, and `ConfiguratorSelectorConfigurator` when it has children.
    Selector {
        candidates: Vec<Value>,
        max_items: usize,
    },
    /// `SearchComponentConfigurator`.
    Search(ConfigSearch),
    /// `TagConfigurator`.
    Tag(TagShape),
    /// `TransformRefConfigurator`, over the transform's id, or null for none.
    TransformRef,
    /// `IGuiTextureConfigurator`.
    Texture,
    /// `IRendererConfigurator`.
    Renderer,
    /// The children side by side, as a vector's are.
    Row,
    /// A picture of the item, fluid or block, with the children folded away under it.
    Slot(Registry),
    /// `ArrayConfiguratorGroup`. Adding, removing and reordering are edits of the whole list.
    List(ListEditor),
    /// A widget of some other kind: whatever else extends `ValueConfigurator`.
    Custom(Rc<dyn CustomEditor>),
}

impl Editor {
    /// What typing or pasting `value` puts in the field, or `None` when the widget would not let it
    /// through.
    ///
    /// A row or a slot takes anything here, and its accessor's binding refuses what is not of the
    /// type. What a search, a texture or a renderer may hold only the field can tell.
    pub fn accept(&self, value: &Value) -> Option<Value> {
        match self {
            Self::Toggle => value.is_boolean().then(|| value.clone()),
            Self::Number(number) => number.accept(value),
            Self::Text => value.is_string().then(|| value.clone()),
            Self::TextArea => {
                let lines = value.as_array()?;
                lines.iter().all(Value::is_string).then(|| value.clone())
            }
            Self::Id(_) => parse_id(value.as_str()?).map(Value::String),
            Self::Color => NumberEditor::new(NumberType::Integer, None).accept(value),
            Self::HdrColor { .. } => {
                let color: HDRColor = from_value(value.clone()).ok()?;
                // Back through the constructor, which keeps the intensity from going negative.
                to_value(color.with_intensity(color.intensity)).ok()
            }
            Self::LengthPercent => {
                let length = NumberType::Float.cast(value.get("value")?)?;
                Some(json!({"value": length, "percent": value.get("percent")?.as_bool()?}))
            }
            Self::Selector { candidates, .. } => candidates.contains(value).then(|| value.clone()),
            Self::Tag(shape) => shape.fits(value).then(|| value.clone()),
            Self::TransformRef => match value {
                Value::Null => Some(Value::Null),
                Value::String(id) if id.is_empty() => Some(Value::Null),
                Value::String(id) => Some(json!(Uuid::parse_str(id).ok()?)),
                _ => None,
            },
            Self::List(_) => value.is_array().then(|| value.clone()),
            Self::Custom(editor) => editor.accept(value),
            Self::Search(_) | Self::Texture | Self::Renderer | Self::Row | Self::Slot(_) => {
                Some(value.clone())
            }
        }
    }
}

/// `ResourceLocation.parse` — an id with its namespace, or `None` for a character an id cannot have.
fn parse_id(id: &str) -> Option<String> {
    let (namespace, path) = match id.split_once(':') {
        None => ("minecraft", id),
        Some(("", path)) => ("minecraft", path),
        Some(parts) => parts,
    };
    let plain = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit() || "_.-".contains(c);
    let valid = namespace.chars().all(plain) && path.chars().all(|c| c == '/' || plain(c));
    valid.then(|| format!("{namespace}:{path}"))
}

/// `NumberConfigurator`'s settings, with the type's own limits where none are declared.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct NumberEditor {
    /// `getNumberType`. Never [`NumberType::Auto`] from a built-in accessor.
    pub kind: NumberType,
    /// `getMin`.
    pub min: f64,
    /// `getMax`.
    pub max: f64,
    /// `getWheel` — what one notch of the mouse wheel adds.
    pub wheel: f64,
}

impl NumberEditor {
    /// `setType`, `setRange` and `setWheel`.
    pub fn new(kind: NumberType, config: Option<&ConfigNumber>) -> Self {
        let (min, max, wheel) = kind.limits();
        // Cut down to the type as Java does. An `f32` holding 0.1 is just above the `f64` 0.1, and
        // would be out of its own range.
        let cast = |n: f64| kind.cast(&json!(n)).and_then(|v| v.as_f64());
        Self {
            kind,
            min: config.and_then(|c| cast(c.min)).unwrap_or(min),
            max: config.and_then(|c| cast(c.max)).unwrap_or(max),
            wheel: config
                .map(|c| c.wheel)
                .filter(|w| *w != 0.0)
                .unwrap_or(wheel),
        }
    }

    /// `value` in this editor's type. `None` when it is no number or out of range: the text field
    /// does not clamp either, it just does not take it.
    pub fn accept(&self, value: &Value) -> Option<Value> {
        let (min, max, _) = self.kind.limits();
        if !(min..=max).contains(&value.as_f64()?) {
            return None;
        }
        let number = self.kind.cast(value)?;
        (self.min..=self.max)
            .contains(&number.as_f64()?)
            .then_some(number)
    }
}

/// What a `Tag` field was declared as, which decides what its text may parse to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TagShape {
    /// `Tag`.
    Any,
    /// `CompoundTag` — `TextField.setCompoundTagOnly`.
    Compound,
    /// `ListTag` — `TextField.setListOnly`.
    List,
}

impl TagShape {
    fn fits(self, value: &Value) -> bool {
        match self {
            Self::Any => true,
            Self::Compound => value.is_object(),
            Self::List => value.is_array(),
        }
    }
}

/// `ArrayConfiguratorGroup`'s settings.
#[derive(Clone)]
pub struct ListEditor {
    /// `isCollapse`.
    pub collapse: bool,
    /// `setCanCollapse`.
    pub can_collapse: bool,
    /// `setCanAdd`.
    pub can_add: bool,
    /// `setCanRemove`.
    pub can_remove: bool,
    /// `setCanReorder`.
    pub can_reorder: bool,
    /// `setAddDefault` — the element the `+` button adds.
    pub add_default: Rc<dyn Fn() -> Value>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::math::Range;
    use serde::Deserialize;
    use std::collections::BTreeSet;

    #[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
    struct Lamp {
        level: i32,
        label: String,
    }

    fn lamp() -> Rc<RefCell<Lamp>> {
        Rc::new(RefCell::new(Lamp {
            level: 3,
            label: "hall".into(),
        }))
    }

    /// A field of type `T`, bound the way a managed key binds one.
    fn field<T>(value: T) -> (Rc<RefCell<T>>, Binding)
    where
        T: Serialize + DeserializeOwned + 'static,
    {
        let field = Rc::new(RefCell::new(value));
        let (read, write) = (Rc::clone(&field), Rc::clone(&field));
        let binding = Binding::new(
            move || to_value(&*read.borrow()).unwrap(),
            move |value| {
                if let Ok(value) = from_value(value) {
                    *write.borrow_mut() = value;
                }
            },
        );
        (field, binding)
    }

    #[test]
    fn merged_actions_undo_in_reverse() {
        let log = Rc::new(RefCell::new(Vec::new()));
        let action = |name: &'static str| {
            let (done, undone) = (Rc::clone(&log), Rc::clone(&log));
            EditAction::of(
                move || done.borrow_mut().push(name.to_string()),
                move || undone.borrow_mut().push(format!("-{name}")),
            )
        };

        let after = action("a").merge_execute_after(action("b"));
        assert!(after.execute() && after.undo());
        assert_eq!(log.take(), ["b", "a", "-a", "-b"]);

        let before = action("a").merge_execute_before(action("b"));
        assert!(before.execute() && before.undo());
        assert_eq!(log.take(), ["a", "b", "-b", "-a"]);
    }

    #[test]
    fn a_record_goes_back_to_the_state_it_was_made_in() {
        let lamp = lamp();
        let first = RecordAction::of(&lamp);
        lamp.borrow_mut().level = 7;
        let second = RecordAction::of(&lamp);
        lamp.borrow_mut().level = 9;

        // How the history stack steps back: execute the entry before the one it drops.
        assert!(second.undo());
        assert_eq!(lamp.borrow().level, 7);
        assert!(first.execute());
        assert_eq!(lamp.borrow().level, 3);
        assert!(second.execute());
        assert_eq!(lamp.borrow().level, 7);
    }

    #[test]
    fn a_record_round_trips_through_serde() {
        let lamp = lamp();
        let record = RecordAction::of(&lamp);
        assert_eq!(record.snapshot(), &json!({"level": 3, "label": "hall"}));

        let text = serde_json::to_string(record.snapshot()).unwrap();
        let reread: Lamp = serde_json::from_str(&text).unwrap();
        assert_eq!(reread, *lamp.borrow());

        *lamp.borrow_mut() = Lamp {
            level: 0,
            label: String::new(),
        };
        assert!(record.undo());
        assert_eq!(*lamp.borrow(), reread);
    }

    #[test]
    fn a_record_can_cover_part_of_an_object_and_be_updated() {
        let lamp = lamp();
        let mut record = RecordAction::with(
            &lamp,
            |lamp| json!(lamp.level),
            |lamp, snapshot| match snapshot.as_i64() {
                Some(level) => {
                    lamp.level = level as i32;
                    true
                }
                None => false,
            },
        );
        *lamp.borrow_mut() = Lamp {
            level: 5,
            label: "attic".into(),
        };
        record.undo();
        assert_eq!(lamp.borrow().level, 3);
        assert_eq!(lamp.borrow().label, "attic", "not part of the snapshot");

        lamp.borrow_mut().level = 8;
        record.update_snapshot();
        lamp.borrow_mut().level = 0;
        record.execute();
        assert_eq!(lamp.borrow().level, 8);
    }

    #[test]
    fn a_refused_snapshot_changes_nothing_and_says_so() {
        let lamp = lamp();
        let calls = Rc::new(RefCell::new(0));
        let count = Rc::clone(&calls);
        let good = RecordAction::of(&lamp).on_action(move || *count.borrow_mut() += 1);
        assert!(good.execute() && good.undo());
        assert_eq!(*calls.borrow(), 2);

        let bad = RecordAction {
            snapshot: json!({"level": "high"}),
            ..good.clone()
        };
        assert!(!bad.undo());
        assert_eq!(lamp.borrow().level, 3);
        assert_eq!(*calls.borrow(), 3);

        // A failure anywhere in a merged action shows, and does not stop the rest of it.
        let ran = Rc::new(RefCell::new(false));
        let flag = Rc::clone(&ran);
        let merged = EditAction::Record(bad)
            .merge_execute_before(EditAction::of(move || *flag.borrow_mut() = true, || {}));
        assert!(!merged.execute());
        assert!(*ran.borrow());
    }

    #[test]
    fn execute_and_undo_have_their_own_callbacks_and_records_know_their_target() {
        let (one, other) = (lamp(), lamp());
        let log = Rc::new(RefCell::new(Vec::new()));
        let (done, undone) = (Rc::clone(&log), Rc::clone(&log));
        let record = RecordAction::of(&one)
            .on_execute(move || done.borrow_mut().push("execute"))
            .on_undo(move || undone.borrow_mut().push("undo"));
        record.undo();
        record.execute();
        assert_eq!(log.take(), ["undo", "execute"]);

        assert!(record.same_target(&RecordAction::of(&one)));
        assert!(
            !record.same_target(&RecordAction::of(&other)),
            "equal, but another lamp"
        );
    }

    #[test]
    fn undoing_a_part_restores_the_field() {
        let start = Range::of_f64(0.0, 1.0);
        let (range, binding) = field(start);
        let min = binding.focus(
            start,
            |range| json!(range.min()),
            |range, value| Some(Range::of(from_value(value.clone()).ok()?, range.max())),
        );

        // Past the maximum, so the two trade places. Writing the old minimum back would leave 0..5.
        let action = min.edit(json!(5.0)).expect("the range changed");
        assert_eq!(range.borrow().max().as_f64(), 5.0);
        assert_eq!(min.get(), json!(1.0));
        action.undo();
        assert_eq!(*range.borrow(), start);
        action.execute();
        assert_eq!(range.borrow().max().as_f64(), 5.0);
    }

    #[test]
    fn an_edit_that_changes_nothing_is_no_action() {
        let (list, binding) = field(vec![1, 2, 3]);
        assert!(binding.edit(json!([1, 2, 3])).is_none(), "the same value");
        assert!(binding.edit(json!([1, "x"])).is_none(), "not a list of i32");
        assert!(binding.item(9).edit(json!(4)).is_none(), "no such element");
        assert_eq!(*list.borrow(), [1, 2, 3]);

        let action = binding.item(1).edit(json!(20)).unwrap();
        assert_eq!(*list.borrow(), [1, 20, 3]);
        action.undo();
        assert_eq!(*list.borrow(), [1, 2, 3]);
    }

    #[test]
    fn numbers_are_cut_to_the_type_and_refused_out_of_range() {
        let int = NumberEditor::new(NumberType::Integer, Some(&ConfigNumber::range(0.0, 10.0)));
        assert_eq!(int.accept(&json!(10)), Some(json!(10)));
        assert_eq!(int.accept(&json!(7.9)), Some(json!(7)));
        assert_eq!(int.accept(&json!(11)), None);
        assert_eq!(int.accept(&json!("7")), None);
        assert_eq!(int.wheel, 1.0);

        let float = NumberEditor::new(NumberType::Float, Some(&ConfigNumber::range(0.0, 0.1)));
        assert_eq!(float.accept(&json!(0.1_f32)), Some(json!(0.1_f32)));
        assert_eq!(float.accept(&json!(0.11)), None);
        assert_eq!(float.wheel, 0.1);

        let byte = NumberEditor::new(NumberType::Byte, None);
        assert_eq!((byte.min, byte.max), (-128.0, 127.0));
        assert_eq!(byte.accept(&json!(200)), None, "refused, not wrapped");

        // A double cannot tell these two apart.
        let long = NumberEditor::new(NumberType::Long, None);
        let odd = (1_i64 << 53) + 1;
        assert_eq!(long.accept(&json!(odd)), Some(json!(odd)));

        let wheel = ConfigNumber {
            wheel: 0.25,
            ..ConfigNumber::range(0.0, 1.0)
        };
        assert_eq!(
            NumberEditor::new(NumberType::Double, Some(&wheel)).wheel,
            0.25
        );
    }

    #[test]
    fn editors_let_through_what_their_widget_would() {
        let id = Editor::Id(None);
        assert_eq!(id.accept(&json!("stone")), Some(json!("minecraft:stone")));
        assert_eq!(id.accept(&json!(":stone")), Some(json!("minecraft:stone")));
        assert_eq!(id.accept(&json!("a.b:c/d")), Some(json!("a.b:c/d")));
        assert_eq!(id.accept(&json!("Stone")), None);
        assert_eq!(id.accept(&json!("a/b:c")), None, "no slash in a namespace");
        assert_eq!(id.accept(&json!("a:b:c")), None);

        let selector = Editor::Selector {
            candidates: vec![json!("A"), json!("B")],
            max_items: 5,
        };
        assert_eq!(selector.accept(&json!("B")), Some(json!("B")));
        assert_eq!(selector.accept(&json!("C")), None);

        let transform = Editor::TransformRef;
        assert_eq!(transform.accept(&json!("")), Some(Value::Null));
        assert_eq!(transform.accept(&json!("not-an-id")), None);

        let color = Editor::HdrColor { alpha: true };
        let dark = json!({"r": 1.0, "g": 0.5, "b": 0.0, "a": 1.0, "intensity": -2.0});
        assert_eq!(color.accept(&dark).unwrap()["intensity"], json!(0.0));

        assert_eq!(Editor::TextArea.accept(&json!(["a", 1])), None);
        assert_eq!(Editor::Tag(TagShape::Compound).accept(&json!([1])), None);
        assert_eq!(
            Editor::Tag(TagShape::List).accept(&json!([1])),
            Some(json!([1]))
        );
        let length = json!({"value": 50, "percent": true});
        assert_eq!(
            Editor::LengthPercent.accept(&length),
            Some(json!({"value": 50.0, "percent": true}))
        );
        assert_eq!(Editor::LengthPercent.accept(&json!({"value": 50})), None);
    }

    #[test]
    fn a_closure_is_configurable() {
        let rows = |father: &mut ConfiguratorGroup| {
            father.add(Configurator::new("row", ConfiguratorKind::Blank));
        };
        let direct = rows.create_direct_configurator();
        assert_eq!(direct.as_group().unwrap().configurators[0].name, "row");
        assert_eq!(rows.configurable_name(), "");
        assert!(rows.create_history_recorder().is_none());

        struct Shelf<T>(T);
        impl<T> IConfigurable for Shelf<T> {
            fn build_configurator(&self, _: &mut ConfiguratorGroup) {}
        }
        assert_eq!(Shelf(vec![1]).configurable_name(), "Shelf");
    }

    #[test]
    fn a_label_can_be_the_fields_own_another_or_none() {
        let own = Configurable::default();
        assert_eq!(own.label("speed"), "speed");
        let named = Configurable {
            name: "Speed (m/s)".into(),
            ..own
        };
        assert_eq!(named.label("speed"), "Speed (m/s)");
        let hidden = Configurable {
            show_name: false,
            ..named
        };
        assert_eq!(hidden.label("speed"), "");
    }

    #[derive(Default)]
    struct Glow {
        enable: bool,
        radius: i64,
        keep: bool,
    }

    impl PersistedSerializable for Glow {
        fn save_to(&self, out: &mut CompoundTag) {
            out.insert("radius".into(), json!(self.radius));
        }

        fn load_from(&mut self, data: &CompoundTag) {
            if let Some(radius) = data.get("radius").and_then(Value::as_i64) {
                self.radius = radius;
            }
        }
    }

    impl IToggleConfigurable for Glow {
        fn is_enable(&self) -> bool {
            self.enable
        }

        fn set_enable(&mut self, enable: bool) {
            self.enable = enable;
        }

        fn skip_disable_serialize(&self) -> bool {
            !self.keep
        }
    }

    #[test]
    fn a_disabled_object_saves_only_that_it_is() {
        let mut glow = Glow {
            radius: 4,
            ..Glow::default()
        };
        assert_eq!(Value::from(glow.serialize_nbt()), json!({"_enable": false}));
        glow.keep = true;
        assert_eq!(
            Value::from(glow.serialize_nbt()),
            json!({"radius": 4, "_enable": false})
        );
        glow.enable = true;
        let saved = glow.serialize_nbt();
        assert_eq!(
            Value::from(saved.clone()),
            json!({"radius": 4, "_enable": true})
        );

        let mut loaded = Glow::default();
        loaded.deserialize_nbt(&saved);
        assert!(loaded.enable);
        assert_eq!(loaded.radius, 4);

        // Without the key it is off, and what else is there is not read.
        loaded.deserialize_nbt(&from_value(json!({"radius": 9})).unwrap());
        assert!(!loaded.enable);
        assert_eq!(loaded.radius, 4);

        // The byte an NBT boolean is.
        loaded.deserialize_nbt(&from_value(json!({"radius": 9, "_enable": 1})).unwrap());
        assert!(loaded.enable);
        assert_eq!(loaded.radius, 9);
    }

    #[test]
    fn a_switched_off_group_folds_and_stays_folded() {
        let (enabled, binding) = field(true);
        let mut group = ConfiguratorGroup {
            collapse: false,
            ..ConfiguratorGroup::default()
        };
        assert!(group.set_enabled(0, true).is_none(), "no switch yet");
        group.add_toggle(binding);
        assert!(group.can_collapse && !group.collapse);

        let action = group.set_enabled(0, false).unwrap();
        assert!(!*enabled.borrow() && group.collapse && !group.can_collapse);
        assert!(group.set_enabled(0, false).is_none(), "already off");

        // An undo does not go through the group, which catches up when it next looks.
        action.undo();
        group.sync_toggles();
        assert!(*enabled.borrow() && group.can_collapse);
        assert!(
            group.collapse,
            "switching on from elsewhere does not unfold it"
        );

        group.collapse = false;
        *enabled.borrow_mut() = false;
        group.sync_toggles();
        assert!(group.collapse && !group.can_collapse);
    }

    #[test]
    fn a_group_that_starts_switched_off_is_left_as_it_was_built() {
        let mut group = ConfiguratorGroup {
            collapse: false,
            ..ConfiguratorGroup::default()
        };
        group.add_toggle(field(false).1);
        group.sync_toggles();
        assert!(!group.collapse && !group.can_collapse, "nothing changed");
    }

    #[test]
    fn two_switches_in_one_heading_both_work() {
        let ((first, one), (second, other)) = (field(true), field(false));
        let mut group = ConfiguratorGroup::default();
        group.add_toggle(one);
        group.add_toggle(other);
        assert!(!group.can_collapse, "the second is off");

        group.set_enabled(1, true).unwrap();
        assert!(*second.borrow() && group.can_collapse && !group.collapse);
        group.set_enabled(0, false).unwrap();
        assert!(!*first.borrow() && *second.borrow());
        assert!(group.collapse && !group.can_collapse);
    }

    #[test]
    fn an_element_of_a_set_is_followed_as_it_moves() {
        let (set, binding) = field(BTreeSet::from([1, 2, 3]));
        let one = binding.element(json!(1));

        // Typing 95: the first digit moves the element from the front of the set to its back.
        one.edit(json!(9)).unwrap();
        let action = one.edit(json!(95)).unwrap();
        assert_eq!(*set.borrow(), BTreeSet::from([2, 3, 95]));
        assert_eq!(one.get(), json!(95));

        assert!(one.edit(json!("x")).is_none(), "not an i32");
        assert_eq!(one.get(), json!(95), "so it still is what it was");

        action.undo();
        assert_eq!(*set.borrow(), BTreeSet::from([2, 3, 9]));
        assert_eq!(one.get(), Value::Null, "95 is gone");
        assert!(one.edit(json!(4)).is_none());
        assert_eq!(*set.borrow(), BTreeSet::from([2, 3, 9]));
    }
}
