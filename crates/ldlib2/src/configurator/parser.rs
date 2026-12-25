//! `ConfiguratorParser` and `ConfiguratorAccessors` — from a holder's fields to the rows that edit
//! them.
//!
//! # What the parser adds to a `FieldHolder`
//!
//! Java walks `getDeclaredFields()` and skips what is not `@Configurable`. The walk is over
//! [`FieldHolder::fields`] here, which gives the order of the rows and, through [`DynManagedKey`], a
//! getter and a setter for each. Two things are not in there, and declaring them is what
//! [`ConfiguratorParser::field`] is for:
//!
//! - **The type.** A key knows its `T`, but `DynManagedKey` has erased it, and a [`Value`] of
//!   `[0, 0, 0]` may be a block position or three separate numbers. So a field says its [`TypeDesc`].
//! - **The annotations**, as a [`Configurable`]. A key without one is synced or saved and not
//!   edited, just as a field without `@Configurable` is.
//!
//! One parser serves every object of a type, and Java's annotations name methods to call on the
//! object at hand. [`ConfiguratorParser::field_with`] is given that object, for the closures that
//! take such a method's place.
//!
//! # What replaced what
//!
//! - `clazz.getSuperclass()` is [`ConfiguratorParser::extends`], and `recursive = false` is not
//!   calling it.
//! - The `Map<String, Method> setters` is gone with `@ConfigSetter`: a key's `set` closure already
//!   is the setter.
//! - `value instanceof IConfigurable` is [`ConfiguratorParser::nested`], which returns one. An object
//!   that is not one is given its own parser and [bound](ConfiguratorParser::bind), which makes it
//!   one.
//! - `ConfiguratorAccessors`' cache by class is not needed. Finding an accessor is a short scan.
//!
//! **Deviation.** A `@ConfigHeader` on a field that is not `@Configurable` still draws a header in
//! Java. Here a header is part of the [`Configurable`], so it goes on the next field that has one.

use std::cell::RefCell;
use std::collections::HashMap;
use std::fmt;
use std::rc::Rc;

use serde_json::{Value, json};

use super::accessors::{CollectionAccessor, IConfiguratorAccessor, builtins};
use super::core::{
    Binding, Configurable, ConfigurableHistory, Configurator, ConfiguratorGroup, ConfiguratorKind,
    Editor, IConfigurable, IToggleConfigurable, RecordAction, ValueConfigurator,
};
use crate::syncdata::field::DynManagedKey;
use crate::syncdata::{FieldHolder, TypeDesc};
use crate::utils::data::CompoundTag;

/// `ConfiguratorAccessors` — which accessor edits which type.
///
/// [`AccessorRegistries`](crate::syncdata::AccessorRegistries) is not used for this, and for the
/// same reason Java keeps two registries: that one answers a `List<ItemStack>` with the `ItemStack`
/// accessor, because comparing a list needs nothing more. Editing one does.
#[derive(Clone, Default)]
pub struct ConfiguratorAccessors {
    entries: Vec<(TypeDesc, Rc<dyn IConfiguratorAccessor>)>,
}

impl ConfiguratorAccessors {
    /// Without any accessor.
    pub fn new() -> Self {
        Self::default()
    }

    /// With everything `LDLib2Registries.CONFIGURATOR_ACCESSORS` holds. See [`super::accessors`].
    pub fn with_builtins() -> Self {
        Self {
            entries: builtins(),
        }
    }

    /// `@LDLRegisterClient` — add an accessor, in place of the one `desc` had. Java orders them by
    /// priority and takes the first; the same is had by registering the more important one later.
    pub fn register(&mut self, desc: TypeDesc, accessor: Rc<dyn IConfiguratorAccessor>) {
        self.entries.retain(|(known, _)| *known != desc);
        self.entries.push((desc, accessor));
    }

    /// `findByType` — the accessor registered for `desc`, or for an array or a collection one made
    /// from its element's. `None` is `IConfiguratorAccessor.DEFAULT`, and a map always gets that
    /// unless one is registered for it, as in Java.
    ///
    /// An [`Optional`](TypeDesc::Optional) is edited as what is in it. Any reference can be null in
    /// Java and the accessors show their default for it, so that is how `Option<T>` behaves too.
    pub fn find_by_type(&self, desc: &TypeDesc) -> Option<Rc<dyn IConfiguratorAccessor>> {
        if let Some((_, accessor)) = self.entries.iter().find(|(known, _)| known == desc) {
            return Some(Rc::clone(accessor));
        }
        match desc {
            TypeDesc::Array(element) | TypeDesc::List(element) | TypeDesc::Set(element) => {
                Some(Rc::new(CollectionAccessor {
                    child: self.find_by_type(element),
                    is_set: matches!(desc, TypeDesc::Set(_)),
                }))
            }
            TypeDesc::Optional(inner) => self.find_by_type(inner),
            TypeDesc::Map(..) | TypeDesc::Named(_) | TypeDesc::Opaque(_) => None,
        }
    }
}

/// A configurator was declared for a field its [`FieldHolder`] does not have. In Java the annotation
/// sits on the field, so this cannot happen there.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UnknownField {
    /// The holder.
    pub type_name: &'static str,
    /// The name it does not know.
    pub field: String,
}

impl fmt::Display for UnknownField {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{} has no managed field {:?}",
            self.type_name, self.field
        )
    }
}

impl std::error::Error for UnknownField {}

/// Reads something off the object a row is being made for.
type OfOwner<H, T> = Rc<dyn Fn(&Rc<RefCell<H>>) -> T>;

/// What is declared for one field.
struct Declared<H> {
    annotations: OfOwner<H, Configurable>,
    target: Target<H>,
}

/// What a field holds, as far as editing it goes.
enum Target<H> {
    /// A value, edited by its type's accessor.
    Value(TypeDesc),
    /// `subConfigurable` — an object with rows of its own, or none while it is null.
    Nested(OfOwner<H, Option<Rc<dyn IConfigurable>>>),
}

/// `ConfiguratorParser` — the editable fields of a type, declared once and shared by `Rc`.
pub struct ConfiguratorParser<H> {
    fields: Rc<FieldHolder<H>>,
    accessors: Rc<ConfiguratorAccessors>,
    declared: HashMap<String, Declared<H>>,
    group: Option<Configurable>,
    parent: Option<Rc<ConfiguratorParser<H>>>,
}

impl<H: 'static> ConfiguratorParser<H> {
    /// Over `fields`, none of which is editable yet.
    pub fn new(fields: Rc<FieldHolder<H>>, accessors: Rc<ConfiguratorAccessors>) -> Self {
        Self {
            fields,
            accessors,
            declared: HashMap::new(),
            group: None,
            parent: None,
        }
    }

    /// `@Configurable` on a field, whose annotations are the same for every object.
    pub fn field(
        self,
        name: &str,
        desc: TypeDesc,
        annotations: Configurable,
    ) -> Result<Self, UnknownField> {
        self.field_with(name, desc, move |_| annotations.clone())
    }

    /// `@Configurable` on a field, with annotations that name one of the object's own methods.
    pub fn field_with(
        self,
        name: &str,
        desc: TypeDesc,
        annotations: impl Fn(&Rc<RefCell<H>>) -> Configurable + 'static,
    ) -> Result<Self, UnknownField> {
        self.declare(name, Rc::new(annotations), Target::Value(desc))
    }

    /// `@Configurable(subConfigurable = true)` — a field holding another object. `object` returns
    /// `None` while there is none, and then the field has no row.
    pub fn nested(
        self,
        name: &str,
        annotations: Configurable,
        object: impl Fn(&Rc<RefCell<H>>) -> Option<Rc<dyn IConfigurable>> + 'static,
    ) -> Result<Self, UnknownField> {
        let annotations = Rc::new(move |_: &Rc<RefCell<H>>| annotations.clone());
        self.declare(name, annotations, Target::Nested(Rc::new(object)))
    }

    fn declare(
        mut self,
        name: &str,
        annotations: OfOwner<H, Configurable>,
        target: Target<H>,
    ) -> Result<Self, UnknownField> {
        if self.fields.find(name).is_none() {
            return Err(UnknownField {
                type_name: self.fields.type_name(),
                field: name.to_string(),
            });
        }
        let declared = Declared {
            annotations,
            target,
        };
        self.declared.insert(name.to_string(), declared);
        Ok(self)
    }

    /// `@Configurable` on the type — its rows go in a group of their own.
    pub fn grouped(self, annotations: Configurable) -> Self {
        Self {
            group: Some(annotations),
            ..self
        }
    }

    /// The superclass. Its rows come first, beside this type's group and not in it. `fields` should
    /// not repeat the ones it declares, or they would be there twice.
    pub fn extends(self, parent: Rc<ConfiguratorParser<H>>) -> Self {
        Self {
            parent: Some(parent),
            ..self
        }
    }

    /// `createConfigurators` — add a row to `father` for every editable field of `object`.
    ///
    /// The rows keep `object` alive. Storing them in it would keep both forever.
    pub fn create_configurators(&self, father: &mut ConfiguratorGroup, object: &Rc<RefCell<H>>) {
        if let Some(parent) = &self.parent {
            parent.create_configurators(father, object);
        }
        let Some(annotations) = &self.group else {
            self.create_fields(father, object);
            return;
        };
        let mut group = group_of(annotations);
        self.create_fields(&mut group, object);
        father.add(Configurator {
            tips: annotations.tips.clone(),
            ..Configurator::new(
                annotations.label(self.fields.type_name()),
                ConfiguratorKind::Group(group),
            )
        });
    }

    fn create_fields(&self, father: &mut ConfiguratorGroup, object: &Rc<RefCell<H>>) {
        for key in self.fields.fields() {
            self.create_field_configurator(key, father, object);
        }
    }

    /// `createFieldConfigurator` — the row for one field, and the header above it. Does nothing for a
    /// field that is not declared editable.
    pub fn create_field_configurator(
        &self,
        key: &Rc<dyn DynManagedKey<H>>,
        father: &mut ConfiguratorGroup,
        object: &Rc<RefCell<H>>,
    ) {
        let Some(declared) = self.declared.get(key.name()) else {
            return;
        };
        let annotations = (declared.annotations)(object);
        if let Some(header) = &annotations.header {
            father.add(Configurator::new(
                header.label.as_str(),
                ConfiguratorKind::Header {
                    top_margin: header.top_margin,
                },
            ));
        }
        let name = annotations.label(key.name());
        let row = match &declared.target {
            Target::Value(desc) => self.create_value(&name, desc, bind(key, object), &annotations),
            Target::Nested(nested) => {
                let Some(nested) = nested(object) else {
                    return;
                };
                if annotations.flatten {
                    nested.build_configurator(father);
                    return;
                }
                let mut group = group_of(&annotations);
                nested.build_configurator(&mut group);
                Configurator::new(name, ConfiguratorKind::Group(group))
            }
        };
        father.add(Configurator {
            tips: annotations.tips,
            source_field: Some(key.name().to_string()),
            ..row
        });
    }

    fn create_value(
        &self,
        name: &str,
        desc: &TypeDesc,
        binding: Binding,
        annotations: &Configurable,
    ) -> Configurator {
        if let Some(search) = &annotations.search {
            let value = ValueConfigurator {
                editor: Editor::Search(search.clone()),
                binding,
                default: search.default.clone(),
                force_update: annotations.force_update,
                children: None,
            };
            return Configurator::new(name, ConfiguratorKind::Value(value));
        }
        match self.accessors.find_by_type(desc) {
            Some(accessor) => accessor.create(name, binding, annotations),
            None => Configurator::new(name, ConfiguratorKind::Blank),
        }
    }

    /// This parser and one object, which together are an [`IConfigurable`].
    pub fn bind(self: &Rc<Self>, object: &Rc<RefCell<H>>) -> Configured<H> {
        Configured {
            parser: Rc::clone(self),
            object: Rc::clone(object),
            toggle: None,
            history: self.history_of(object),
        }
    }

    /// The keys that are saved, the superclass's first.
    fn persisted(&self) -> Vec<Rc<dyn DynManagedKey<H>>> {
        let inherited = self.parent.iter().flat_map(|parent| parent.persisted());
        let own = self.fields.fields().iter();
        inherited
            .chain(own.filter(|key| key.flags().persisted).cloned())
            .collect()
    }

    /// A recorder of everything `object` saves. `None` when it saves nothing, which is not being an
    /// `INBTSerializable`.
    fn history_of(&self, object: &Rc<RefCell<H>>) -> Option<ConfigurableHistory> {
        let keys: Rc<[_]> = self.persisted().into();
        if keys.is_empty() {
            return None;
        }
        let object = Rc::clone(object);
        Some(Rc::new(move || {
            let (saved, source) = (Rc::clone(&keys), Rc::clone(&object));
            let (loaded, target) = (Rc::clone(&keys), Rc::clone(&object));
            RecordAction::from_parts(
                Rc::clone(&object) as _,
                move || {
                    let entry = |key: &Rc<_>| (saved_name(key), key.get_value(&source));
                    Value::Object(saved.iter().map(entry).collect())
                },
                move |snapshot| {
                    // A key drops what it cannot take without a word, so look whether it is there.
                    let mut complete = true;
                    for key in loaded.iter() {
                        let value = snapshot.get(saved_name(key)).unwrap_or(&Value::Null);
                        key.set_value(&target, value.clone());
                        complete &= key.get_value(&target) == *value;
                    }
                    complete
                },
            )
        }))
    }
}

/// The name a key is saved under.
fn saved_name<H>(key: &Rc<dyn DynManagedKey<H>>) -> String {
    key.persistent_key().unwrap_or(key.name()).to_string()
}

/// `field.get(object)` and `field.set(object, value)`.
fn bind<H: 'static>(key: &Rc<dyn DynManagedKey<H>>, object: &Rc<RefCell<H>>) -> Binding {
    let (read, source) = (Rc::clone(key), Rc::clone(object));
    let (write, target) = (Rc::clone(key), Rc::clone(object));
    Binding::new(
        move || read.get_value(&source),
        move |value| write.set_value(&target, value),
    )
}

/// An empty group, folded as the annotation asks.
fn group_of(annotations: &Configurable) -> ConfiguratorGroup {
    ConfiguratorGroup {
        collapse: annotations.collapse,
        can_collapse: annotations.can_collapse,
        ..ConfiguratorGroup::default()
    }
}

/// An object and the parser for its type: what `this` is to Java's `IConfigurable` defaults.
pub struct Configured<H> {
    parser: Rc<ConfiguratorParser<H>>,
    object: Rc<RefCell<H>>,
    toggle: Option<Binding>,
    history: Option<ConfigurableHistory>,
}

impl<H: 'static> Configured<H> {
    /// `IToggleConfigurable` — put a switch in the heading of the group this is built into, and
    /// record the object the way it saves, switch included.
    pub fn toggled(self) -> Self
    where
        H: IToggleConfigurable,
    {
        let (read, write) = (Rc::clone(&self.object), Rc::clone(&self.object));
        let recorded = Rc::clone(&self.object);
        Self {
            toggle: Some(Binding::new(
                move || json!(read.borrow().is_enable()),
                move |value| {
                    if let Some(enable) = value.as_bool() {
                        write.borrow_mut().set_enable(enable);
                    }
                },
            )),
            history: Some(Rc::new(move || {
                RecordAction::with(
                    &recorded,
                    |object| Value::Object(object.serialize_nbt()),
                    |object, snapshot| {
                        let tag: Option<&CompoundTag> = snapshot.as_object();
                        if let Some(tag) = tag {
                            object.deserialize_nbt(tag);
                        }
                        tag.is_some()
                    },
                )
            })),
            ..self
        }
    }
}

impl<H: 'static> IConfigurable for Configured<H> {
    fn build_configurator(&self, father: &mut ConfiguratorGroup) {
        if let Some(toggle) = &self.toggle {
            father.add_toggle(toggle.clone());
        }
        self.parser.create_configurators(father, &self.object);
    }

    fn create_history_recorder(&self) -> Option<ConfigurableHistory> {
        self.history.clone()
    }

    fn configurable_name(&self) -> String {
        self.parser.fields.type_name().to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::configurator::accessors::ValueAccessor;
    use crate::configurator::core::{
        ConfigHeader, ConfigList, ConfigNumber, ConfigSearch, ConfigSelector,
    };
    use crate::syncdata::{Accessor, ManagedKey, PersistedSerializable};
    use crate::utils::search::ResultSink;
    use glam::Vec3;
    use serde::Serialize;
    use serde::de::DeserializeOwned;
    use std::sync::Arc;
    use uuid::Uuid;

    #[derive(Clone, Debug, PartialEq)]
    struct Machine {
        speed: f32,
        label: String,
        mode: String,
        offset: Vec3,
        slots: Vec<i32>,
        owner: Option<Uuid>,
        note: Option<String>,
        ticks: i64,
        lamp: Option<Rc<RefCell<Lamp>>>,
    }

    impl Default for Machine {
        fn default() -> Self {
            Self {
                speed: 1.0,
                label: "press".into(),
                mode: "slow".into(),
                offset: Vec3::new(1.0, 2.0, 3.0),
                slots: vec![4, 5],
                owner: None,
                note: None,
                ticks: 77,
                lamp: None,
            }
        }
    }

    #[derive(Clone, Debug, Default, PartialEq)]
    struct Lamp {
        enable: bool,
        level: i32,
    }

    impl PersistedSerializable for Lamp {
        fn save_to(&self, out: &mut CompoundTag) {
            out.insert("level".into(), json!(self.level));
        }

        fn load_from(&mut self, data: &CompoundTag) {
            if let Some(level) = data.get("level").and_then(Value::as_i64) {
                self.level = level as i32;
            }
        }
    }

    impl IToggleConfigurable for Lamp {
        fn is_enable(&self) -> bool {
            self.enable
        }

        fn set_enable(&mut self, enable: bool) {
            self.enable = enable;
        }
    }

    type Holder<H> = Rc<RefCell<H>>;

    fn key<H: 'static, T: Clone + Serialize + DeserializeOwned + 'static>(
        name: &str,
        get: fn(&H) -> T,
        set: fn(&mut H, T),
    ) -> ManagedKey<T, H> {
        ManagedKey::new(
            name,
            move |h: &Holder<H>| get(&h.borrow()),
            Some(move |h: &Holder<H>, value| set(&mut h.borrow_mut(), value)),
            Accessor::unique(),
        )
    }

    fn machine_fields() -> Rc<FieldHolder<Machine>> {
        let mut fields = FieldHolder::<Machine>::new("Machine");
        // The setter a `@ConfigSetter` would name.
        let speed = key("speed", |m: &Machine| m.speed, |m, v| m.speed = v.min(8.0));
        fields.push(Rc::new(speed.persisted()));
        fields.push(Rc::new(
            key("ticks", |m: &Machine| m.ticks, |m, v| m.ticks = v).dest_sync(),
        ));
        let label = key("label", |m: &Machine| m.label.clone(), |m, v| m.label = v);
        fields.push(Rc::new(label.persisted().persistent_key("lbl")));
        fields.push(Rc::new(key(
            "mode",
            |m: &Machine| m.mode.clone(),
            |m, v| m.mode = v,
        )));
        fields.push(Rc::new(key(
            "offset",
            |m: &Machine| m.offset,
            |m, v| m.offset = v,
        )));
        fields.push(Rc::new(key(
            "slots",
            |m: &Machine| m.slots.clone(),
            |m, v| m.slots = v,
        )));
        fields.push(Rc::new(key(
            "owner",
            |m: &Machine| m.owner,
            |m, v| m.owner = v,
        )));
        fields.push(Rc::new(key(
            "note",
            |m: &Machine| m.note.clone(),
            |m, v| m.note = v,
        )));
        // Null or not is all there is to see of it through the key.
        fields.push(Rc::new(key(
            "lamp",
            |m: &Machine| m.lamp.is_some(),
            |_, _| {},
        )));
        Rc::new(fields)
    }

    fn lamp_parser() -> Rc<ConfiguratorParser<Lamp>> {
        let mut fields = FieldHolder::<Lamp>::new("Lamp");
        fields.push(Rc::new(key(
            "level",
            |l: &Lamp| l.level,
            |l, v| l.level = v,
        )));
        let accessors = Rc::new(ConfiguratorAccessors::with_builtins());
        Rc::new(
            ConfiguratorParser::new(Rc::new(fields), accessors)
                .field("level", TypeDesc::Named("Int"), Configurable::default())
                .unwrap(),
        )
    }

    fn list_of(name: &'static str) -> TypeDesc {
        TypeDesc::List(Box::new(TypeDesc::Named(name)))
    }

    fn machine_parser(lamp: Configurable) -> Result<ConfiguratorParser<Machine>, UnknownField> {
        let accessors = Rc::new(ConfiguratorAccessors::with_builtins());
        let plain = Configurable::default;
        ConfiguratorParser::new(machine_fields(), accessors)
            .field(
                "speed",
                TypeDesc::Named("Float"),
                Configurable {
                    name: "Speed (m/s)".into(),
                    tips: vec!["How fast it goes".into()],
                    header: Some(ConfigHeader::new("Motion")),
                    number: Some(ConfigNumber::range(0.0, 10.0)),
                    ..plain()
                },
            )?
            .field("label", TypeDesc::Named("String"), plain())?
            .field_with("mode", TypeDesc::Named("String"), |owner| {
                let owner = Rc::clone(owner);
                Configurable {
                    selector: Some(ConfigSelector {
                        candidates: vec![json!("slow"), json!("fast")],
                        // A method of the object, which reads more of it than the choice.
                        sub_configurator: Some(Rc::new(move |mode, group| {
                            if mode == "fast" {
                                let label = owner.borrow().label.clone();
                                group.add(Configurator::new(label, ConfiguratorKind::Blank));
                            }
                        })),
                        ..ConfigSelector::default()
                    }),
                    ..Configurable::default()
                }
            })?
            .field("offset", TypeDesc::Named("Vec3"), plain())?
            .field(
                "slots",
                list_of("Int"),
                Configurable {
                    list: Some(ConfigList {
                        can_reorder: false,
                        ..ConfigList::default()
                    }),
                    ..plain()
                },
            )?
            .field("owner", TypeDesc::Named("Uuid"), plain())?
            .field(
                "note",
                TypeDesc::Optional(Box::new(TypeDesc::Named("String"))),
                plain(),
            )?
            .nested("lamp", lamp, |owner| {
                let lamp = owner.borrow().lamp.clone()?;
                Some(Rc::new(lamp_parser().bind(&lamp).toggled()))
            })
    }

    fn build(machine: &Holder<Machine>, lamp: Configurable) -> ConfiguratorGroup {
        let mut father = ConfiguratorGroup::default();
        let parser = machine_parser(lamp).unwrap();
        parser.create_configurators(&mut father, machine);
        father
    }

    /// The tree as text, one line per row, children indented.
    fn outline(rows: &[Configurator], depth: usize, out: &mut Vec<String>) {
        for row in rows {
            let (what, children) = match &row.kind {
                ConfiguratorKind::Blank => ("blank", Vec::new()),
                ConfiguratorKind::Header { .. } => ("header", Vec::new()),
                ConfiguratorKind::Group(group) => ("group", group.configurators.clone()),
                ConfiguratorKind::Value(value) => {
                    let what = match &value.editor {
                        Editor::Number(_) => "number",
                        Editor::Text => "text",
                        Editor::Row => "row",
                        Editor::List(_) => "list",
                        Editor::Selector { .. } => "selector",
                        Editor::Search(_) => "search",
                        _ => "other",
                    };
                    (what, value.children())
                }
            };
            out.push(format!("{}{what} {:?}", "  ".repeat(depth), row.name));
            outline(&children, depth + 1, out);
        }
    }

    fn outline_of(group: &ConfiguratorGroup) -> Vec<String> {
        let mut out = Vec::new();
        outline(&group.configurators, 0, &mut out);
        out
    }

    fn value<'a>(group: &'a ConfiguratorGroup, field: &str) -> &'a ValueConfigurator {
        group.find(field).and_then(Configurator::as_value).unwrap()
    }

    #[test]
    fn a_holder_becomes_a_tree_of_editors() {
        let machine = Rc::new(RefCell::new(Machine {
            lamp: Some(Rc::default()),
            ..Machine::default()
        }));
        let tree = build(&machine, Configurable::default());
        assert_eq!(
            outline_of(&tree),
            [
                r#"header "Motion""#,
                r#"number "Speed (m/s)""#,
                // `ticks` is synced and nothing else, so it is not here.
                r#"text "label""#,
                r#"selector "mode""#,
                r#"row "offset""#,
                r#"  number "x""#,
                r#"  number "y""#,
                r#"  number "z""#,
                r#"list "slots""#,
                r#"  number """#,
                r#"  number """#,
                // Nothing edits a uuid.
                r#"blank "owner""#,
                r#"text "note""#,
                r#"group "lamp""#,
                r#"  number "level""#,
            ]
        );

        let speed = tree.find("speed").unwrap();
        assert_eq!(speed.tips, ["How fast it goes"]);
        let speed = speed.as_value().unwrap();
        assert_eq!(speed.value(), json!(1.0));
        assert!(matches!(&speed.editor, Editor::Number(n) if (n.min, n.max) == (0.0, 10.0)));
        assert!(matches!(&value(&tree, "slots").editor, Editor::List(l) if !l.can_reorder));
        assert!(matches!(
            tree.configurators[0].kind,
            ConfiguratorKind::Header { top_margin: 5 }
        ));
        assert_eq!(tree.configurators[0].source_field, None);
        assert_eq!(
            value(&tree, "note").value(),
            json!(""),
            "null shows the default"
        );
        assert!(tree.find("ticks").is_none());
    }

    #[test]
    fn an_edit_reaches_the_object_and_can_be_undone() {
        let machine = Rc::new(RefCell::new(Machine::default()));
        let untouched = machine.borrow().clone();
        let tree = build(&machine, Configurable::default());

        let actions = [
            value(&tree, "speed").edit(json!(4.5)),
            value(&tree, "label").edit(json!("mill")),
            value(&tree, "offset").children()[1]
                .as_value()
                .unwrap()
                .edit(json!(9)),
            value(&tree, "slots").children()[0]
                .as_value()
                .unwrap()
                .edit(json!(-1)),
            value(&tree, "note").edit(json!("oiled")),
        ];
        let edited = Machine {
            speed: 4.5,
            label: "mill".into(),
            offset: Vec3::new(1.0, 9.0, 3.0),
            slots: vec![-1, 5],
            note: Some("oiled".into()),
            ..untouched.clone()
        };
        assert_eq!(*machine.borrow(), edited);

        let actions: Vec<_> = actions.into_iter().map(Option::unwrap).collect();
        for action in actions.iter().rev() {
            assert!(action.undo());
        }
        assert_eq!(*machine.borrow(), untouched, "the note is null again too");
        for action in &actions {
            assert!(action.execute());
        }
        assert_eq!(*machine.borrow(), edited);
    }

    #[test]
    fn an_edit_goes_through_the_setter_and_the_range() {
        let machine = Rc::new(RefCell::new(Machine::default()));
        let tree = build(&machine, Configurable::default());
        let speed = value(&tree, "speed");
        assert!(speed.edit(json!(11)).is_none(), "out of range");
        assert!(speed.edit(json!("4")).is_none(), "not a number");
        assert_eq!(machine.borrow().speed, 1.0);

        let action = speed.edit(json!(10)).unwrap();
        assert_eq!(machine.borrow().speed, 8.0, "the setter has the last word");
        action.undo();
        assert_eq!(machine.borrow().speed, 1.0);
    }

    #[test]
    fn a_selector_shows_the_rows_of_the_current_choice() {
        let machine = Rc::new(RefCell::new(Machine::default()));
        let tree = build(&machine, Configurable::default());
        let mode = value(&tree, "mode");
        assert!(mode.children().is_empty());
        mode.edit(json!("fast")).unwrap().execute();
        // Named by the object itself, not by whichever one the parser saw first.
        assert_eq!(mode.children()[0].name, "press");

        // Changed behind the editor's back.
        machine.borrow_mut().mode = "slow".into();
        assert!(mode.children().is_empty());
    }

    #[test]
    fn nothing_editable_makes_nothing() {
        let machine = Rc::new(RefCell::new(Machine::default()));
        let accessors = Rc::new(ConfiguratorAccessors::with_builtins());

        let managed = ConfiguratorParser::new(machine_fields(), Rc::clone(&accessors));
        let mut father = ConfiguratorGroup::default();
        managed.create_configurators(&mut father, &machine);
        assert!(
            father.configurators.is_empty(),
            "managed is not configurable"
        );

        let empty = Rc::new(FieldHolder::<Machine>::new("Empty"));
        let empty = Rc::new(ConfiguratorParser::new(empty, accessors));
        let configured = empty.bind(&machine);
        let direct = configured.create_direct_configurator();
        assert!(direct.as_group().unwrap().configurators.is_empty());
        assert!(
            configured.create_history_recorder().is_none(),
            "it saves nothing"
        );
    }

    #[test]
    fn a_type_without_an_accessor_gets_a_bare_row_until_it_has_one() {
        let machine = Rc::new(RefCell::new(Machine::default()));
        let tree = build(&machine, Configurable::default());
        let owner = tree.find("owner").unwrap();
        assert!(matches!(owner.kind, ConfiguratorKind::Blank));
        assert_eq!(owner.name, "owner", "it says what is missing");

        let mut accessors = ConfiguratorAccessors::with_builtins();
        let uuid = ValueAccessor::widget(Value::Null, Editor::Text);
        accessors.register(TypeDesc::Named("Uuid"), Rc::new(uuid));
        let parser = ConfiguratorParser::new(machine_fields(), Rc::new(accessors))
            .field("owner", TypeDesc::Named("Uuid"), Configurable::default())
            .unwrap();
        let mut father = ConfiguratorGroup::default();
        parser.create_configurators(&mut father, &machine);
        let id = Uuid::from_u128(7);
        value(&father, "owner").edit(json!(id)).unwrap();
        assert_eq!(machine.borrow().owner, Some(id));
        assert!(
            value(&father, "owner").edit(json!("nobody")).is_none(),
            "the editor lets it through, the field does not"
        );
    }

    #[test]
    fn a_field_the_holder_does_not_have_is_an_error() {
        let accessors = Rc::new(ConfiguratorAccessors::new());
        let error = ConfiguratorParser::new(machine_fields(), accessors)
            .field("sped", TypeDesc::Named("Float"), Configurable::default())
            .err()
            .unwrap();
        assert_eq!(error.to_string(), r#"Machine has no managed field "sped""#);
    }

    #[test]
    fn a_nested_object_gets_a_group_a_place_in_the_parent_or_nothing() {
        let lamp = Rc::new(RefCell::new(Lamp {
            enable: true,
            level: 2,
        }));
        let machine = Rc::new(RefCell::new(Machine {
            lamp: Some(Rc::clone(&lamp)),
            ..Machine::default()
        }));

        let tree = build(
            &machine,
            Configurable {
                collapse: false,
                ..Configurable::default()
            },
        );
        let row = tree.find("lamp").unwrap();
        assert!(!row.as_group().unwrap().collapse);
        // Found inside the group, and it edits the lamp.
        value(&tree, "level").edit(json!(6)).unwrap();
        assert_eq!(lamp.borrow().level, 6);

        let flat = build(
            &machine,
            Configurable {
                flatten: true,
                ..Configurable::default()
            },
        );
        assert!(flat.find("lamp").is_none());
        assert_eq!(flat.configurators.last().unwrap().name, "level");
        assert_eq!(flat.toggles.len(), 1, "its switch moved up with it");

        machine.borrow_mut().lamp = None;
        assert!(
            build(&machine, Configurable::default())
                .find("lamp")
                .is_none()
        );
    }

    #[test]
    fn a_toggled_object_switches_and_records_its_switch() {
        let lamp = Rc::new(RefCell::new(Lamp {
            enable: true,
            level: 2,
        }));
        let configured = lamp_parser().bind(&lamp).toggled();
        assert_eq!(configured.configurable_name(), "Lamp");
        let mut group = ConfiguratorGroup::default();
        configured.build_configurator(&mut group);

        let record = configured.create_history_recorder().unwrap();
        let before = record();
        assert_eq!(before.snapshot(), &json!({"level": 2, "_enable": true}));
        group.set_enabled(0, false).unwrap();
        assert_eq!(record().snapshot(), &json!({"_enable": false}));

        lamp.borrow_mut().level = 0;
        assert!(before.undo());
        assert_eq!(
            *lamp.borrow(),
            Lamp {
                enable: true,
                level: 2
            }
        );
    }

    #[test]
    fn history_covers_what_the_object_saves() {
        let machine = Rc::new(RefCell::new(Machine::default()));
        let parser = Rc::new(machine_parser(Configurable::default()).unwrap());
        let configured = parser.bind(&machine);
        let record = configured.create_history_recorder().unwrap();

        let first = record();
        assert_eq!(first.snapshot(), &json!({"speed": 1.0, "lbl": "press"}));
        {
            let mut machine = machine.borrow_mut();
            machine.speed = 3.0;
            machine.label = "mill".into();
            machine.ticks = 78;
        }
        let second = record();
        assert!(second.same_target(&first));
        first.execute();
        assert_eq!(machine.borrow().label, "press");
        assert_eq!(machine.borrow().speed, 1.0);
        assert_eq!(machine.borrow().ticks, 78, "not saved, so not touched");
        second.execute();
        assert_eq!(machine.borrow().label, "mill");
    }

    #[test]
    fn history_says_when_something_did_not_come_back() {
        let machine = Rc::new(RefCell::new(Machine {
            speed: f32::NAN,
            ..Machine::default()
        }));
        let parser = Rc::new(machine_parser(Configurable::default()).unwrap());
        let record = parser.bind(&machine).create_history_recorder().unwrap()();
        machine.borrow_mut().speed = 2.0;
        machine.borrow_mut().label = "mill".into();

        let redrawn = Rc::new(RefCell::new(false));
        let flag = Rc::clone(&redrawn);
        let record = record.on_undo(move || *flag.borrow_mut() = true);
        // JSON has no NaN to go back to.
        assert!(!record.undo());
        assert_eq!(machine.borrow().speed, 2.0);
        assert_eq!(machine.borrow().label, "press", "the rest still does");
        assert!(*redrawn.borrow());
    }

    #[test]
    fn the_superclass_comes_first_and_each_type_has_its_own_group() {
        let accessors = Rc::new(ConfiguratorAccessors::with_builtins());
        let one_field = |type_name, field: ManagedKey<_, Machine>| {
            let mut fields = FieldHolder::<Machine>::new(type_name);
            fields.push(Rc::new(field.persisted()));
            Rc::new(fields)
        };
        let label = key("label", |m: &Machine| m.label.clone(), |m, v| m.label = v);
        let base = ConfiguratorParser::new(one_field("Base", label), Rc::clone(&accessors))
            .field("label", TypeDesc::Named("String"), Configurable::default())
            .unwrap()
            .grouped(Configurable::default());
        let mode = key("mode", |m: &Machine| m.mode.clone(), |m, v| m.mode = v);
        let derived = ConfiguratorParser::new(one_field("Derived", mode), accessors)
            .field("mode", TypeDesc::Named("String"), Configurable::default())
            .unwrap()
            .grouped(Configurable {
                name: "More".into(),
                tips: vec!["Everything else".into()],
                can_collapse: false,
                ..Configurable::default()
            })
            .extends(Rc::new(base));

        let machine = Rc::new(RefCell::new(Machine::default()));
        let derived = Rc::new(derived);
        let configured = derived.bind(&machine);
        let mut father = ConfiguratorGroup::default();
        configured.build_configurator(&mut father);
        assert_eq!(
            outline_of(&father),
            [
                r#"group "Base""#,
                r#"  text "label""#,
                r#"group "More""#,
                r#"  text "mode""#,
            ]
        );
        assert_eq!(father.configurators[1].tips, ["Everything else"]);
        assert!(!father.configurators[1].as_group().unwrap().can_collapse);

        let record = configured.create_history_recorder().unwrap()();
        assert_eq!(
            record.snapshot(),
            &json!({"label": "press", "mode": "slow"})
        );
    }

    #[test]
    fn a_search_takes_the_place_of_the_accessor() {
        let accessors = Rc::new(ConfiguratorAccessors::with_builtins());
        let parser = ConfiguratorParser::new(machine_fields(), accessors)
            .field(
                "label",
                TypeDesc::Named("String"),
                Configurable {
                    search: Some(ConfigSearch {
                        search: Arc::new(|word: &str, found: &ResultSink<'_, Value>| {
                            for name in ["press", "mill"] {
                                if name.contains(word) && !found.accept(json!(name)) {
                                    return;
                                }
                            }
                        }),
                        default: json!("press"),
                        result_text: Rc::new(|value| value.to_string()),
                    }),
                    ..Configurable::default()
                },
            )
            .unwrap();
        let machine = Rc::new(RefCell::new(Machine::default()));
        let mut father = ConfiguratorGroup::default();
        parser.create_configurators(&mut father, &machine);
        assert_eq!(outline_of(&father), [r#"search "label""#]);

        let label = value(&father, "label");
        let Editor::Search(search) = &label.editor else {
            panic!("it is a search");
        };
        assert_eq!((search.result_text)(&json!("mill")), "\"mill\"");
        label.edit(json!("mill")).unwrap();
        assert_eq!(machine.borrow().label, "mill");
    }

    #[test]
    fn accessors_are_found_by_shape() {
        let accessors = ConfiguratorAccessors::with_builtins();
        let boxed = |name| Box::new(TypeDesc::Named(name));
        let default_of = |desc: TypeDesc| {
            let accessor = accessors.find_by_type(&desc)?;
            Some(accessor.default_value(&Configurable::default()))
        };
        assert_eq!(default_of(TypeDesc::Named("Int")), Some(json!(0)));
        // A list of numbers is not a number, which is what the syncdata cascade would answer.
        assert_eq!(default_of(list_of("Int")), Some(json!([])));
        assert_eq!(default_of(TypeDesc::Set(boxed("Widget"))), Some(json!([])));
        assert_eq!(default_of(TypeDesc::Optional(boxed("Int"))), Some(json!(0)));
        assert_eq!(default_of(TypeDesc::Named("Widget")), None);
        assert_eq!(
            default_of(TypeDesc::Map(boxed("String"), boxed("Int"))),
            None
        );
        assert!(
            ConfiguratorAccessors::new()
                .find_by_type(&TypeDesc::Named("Int"))
                .is_none()
        );
    }

    #[test]
    fn a_later_registration_replaces_an_earlier_one() {
        let mut accessors = ConfiguratorAccessors::with_builtins();
        let ones = ValueAccessor::widget(json!(1), Editor::Text);
        accessors.register(TypeDesc::Named("Int"), Rc::new(ones));
        let config = Configurable::default();
        let int = accessors.find_by_type(&TypeDesc::Named("Int")).unwrap();
        assert_eq!(int.default_value(&config), json!(1));

        // Containers of it follow.
        let list = accessors.find_by_type(&list_of("Int")).unwrap();
        let row = list.create("", Binding::new(|| json!([5]), |_| {}), &config);
        let element = &row.as_value().unwrap().children()[0];
        assert!(matches!(element.as_value().unwrap().editor, Editor::Text));
    }
}
