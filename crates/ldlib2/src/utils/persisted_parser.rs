//! `utils.PersistedParser` — saving an object by its declared fields, and loading it back.
//!
//! The Java walks a class by reflection, reads `@Persisted` and `@Configurable` off each field, and
//! writes the result through whatever `DynamicOps` it is handed. Here the fields are already
//! declared, on a [`FieldHolder`], and there is one representation to write. What is left for
//! [`PersistedParser`] is what the annotations say *beyond* a single field: which fields hold an
//! object with fields of its own, when a field is left out, and what runs around a load.
//!
//! [`PersistedParser::bind`] joins that to one holder, and the result is a
//! [`PersistedSerializable`]. So an object saved by its fields and one that saves itself by hand
//! can hold each other, where the Java has to branch on `INBTSerializable` at every turn.
//!
//! # Where each part went
//!
//! | Java | Rust |
//! |---|---|
//! | `serializeNBT`, `serialize`, a codec's `encode` | `parser.bind(&holder).to_value()` |
//! | `deserializeNBT`, `deserialize` | `parser.bind(&holder).load_value(&saved)` |
//! | `createCodec(supplier)`'s `decode` | [`PersistedParser::decode`] |
//! | `createMapCodec` | the same two; a saved object is always a map |
//! | `writeBuff`, `readBuff`, `createStreamCodec` | the same two, through [`Writer::write_value`] and [`Reader::read_value`] |
//! | `persistedKey(field)`, `isPersistedFlat(field)` | [`PersistedParser::persisted_key`], [`PersistedParser::is_persisted_flat`] |
//! | `@Persisted(key = …)` | [`ManagedKey::persistent_key`] |
//! | `@Configurable(persisted = false)` | a key that is not [`ManagedKey::persisted`] |
//! | `subPersisted`, `subConfigurable` | [`PersistedParser::sub_field`] |
//! | `subFlattenPersisted` | [`SubField::flat`] |
//! | `@SkipPersistedValue` | [`PersistedParser::skip`] |
//! | `@ConfigSetter` | the key's own `set` closure, which can call the setter itself |
//! | `beforeDeserialize`, `afterDeserialize` | [`PersistedParser::before_load`], [`PersistedParser::after_load`] |
//! | `serializeAdditionalNBT`, `deserializeAdditionalNBT` | [`PersistedParser::additional`] |
//! | the superclass's fields, which go first | an earlier call to [`PersistedParser::fields`] |
//!
//! None of this is for a plain value nobody shares. That derives `Serialize` and `Deserialize`,
//! where `rename`, `flatten`, `skip_serializing_if` and `default` already say the same things, and
//! is then the type of an ordinary [`ManagedKey`].
//!
//! # What was dropped
//!
//! - `HolderLookup.Provider`, threaded through every method, resolves registry entries. There are
//!   no registries here.
//! - `beforeSerialize` and `afterSerialize`. Nothing in the Java tree overrides either.
//!
//! # Deviations
//!
//! - A null is written as JSON's own. The Java writes `"_NULL_"`, and that is still read as one.
//! - A value of the wrong type leaves its field as it was, which is [`ManagedKey`]'s rule. The Java
//!   does that for a number, a boolean or a string. For anything else it throws, with the fields
//!   before it already loaded.
//! - JSON cannot hold a NaN or an infinity. What is saved instead is up to
//!   [`encode`](crate::syncdata::encode), and an infinite `f32` comes back.
//! - A stream carries the saved form, names included, so the two ends need not agree on the fields.
//!   The Java sends values by position. It also sends a field [`PersistedParser::skip`] leaves out
//!   of a save, and that is not done here, so the receiver has to be reset first. A save has the
//!   same need: see [`PersistedParser::before_load`].
//!
//! [`ManagedKey`]: crate::syncdata::ManagedKey
//! [`ManagedKey::persisted`]: crate::syncdata::ManagedKey::persisted
//! [`ManagedKey::persistent_key`]: crate::syncdata::ManagedKey::persistent_key
//! [`Reader::read_value`]: crate::syncdata::Reader::read_value
//! [`Writer::write_value`]: crate::syncdata::Writer::write_value

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use serde_json::{Map, Value};

use super::codecs::is_empty_or_string_null;
use crate::syncdata::{DynManagedKey, FieldHolder, PersistedSerializable};

/// The key [`PersistedParser::additional`] saves under.
pub const ADDITIONAL_KEY: &str = "_additional";

/// Finds an object to save inside a holder. `None` is a field that is null.
type GetObject<H> = Box<dyn Fn(&Rc<RefCell<H>>) -> Option<Box<dyn PersistedSerializable>>>;

/// `beforeDeserialize` or `afterDeserialize`.
type Hook<H> = Box<dyn Fn(&Rc<RefCell<H>>)>;

/// A method carrying `@SkipPersistedValue`.
type SkipFn<H> = Box<dyn Fn(&Rc<RefCell<H>>) -> bool>;

/// A shared object saves as the object it shares, so a [`SubField`] can hand one out.
///
/// For a type with a [`PersistedParser`] this is only its [additional](PersistedParser::additional)
/// data. [`PersistedParser::bind`] is all of it.
impl<S: PersistedSerializable> PersistedSerializable for Rc<RefCell<S>> {
    fn save_to(&self, out: &mut Map<String, Value>) {
        self.borrow().save_to(out);
    }

    fn load_from(&mut self, data: &Map<String, Value>) {
        self.borrow_mut().load_from(data);
    }

    fn mark_dirty(&mut self) {
        self.borrow_mut().mark_dirty();
    }
}

/// `@Persisted(subPersisted = true)` — a field holding an object that is saved from the inside.
///
/// The object itself is never replaced. Loading writes into the one that is there, which is what
/// this is for: a `final` field, or an object something else also holds.
///
/// One the holder owns outright does not need this. It is a
/// [`ManagedKey`](crate::syncdata::ManagedKey) whose value is its own `to_value()` and whose setter
/// is `load_value`.
pub struct SubField<H> {
    name: String,
    persistent_key: Option<String>,
    flat: bool,
    get: GetObject<H>,
}

impl<H> SubField<H> {
    /// Declare the field. `get` finds the object, which is either one that saves itself or a
    /// [`PersistedParser::bind`] of one that has fields. A `None` is neither saved nor loaded.
    pub fn new<S: PersistedSerializable + 'static>(
        name: impl Into<String>,
        get: impl Fn(&Rc<RefCell<H>>) -> Option<S> + 'static,
    ) -> Self {
        Self {
            name: name.into(),
            persistent_key: None,
            flat: false,
            get: Box::new(move |holder| {
                get(holder).map(|object| Box::new(object) as Box<dyn PersistedSerializable>)
            }),
        }
    }

    /// `@Persisted(key = …)` — the name it is saved under.
    pub fn persistent_key(mut self, key: impl Into<String>) -> Self {
        self.persistent_key = Some(key.into());
        self
    }

    /// `subFlattenPersisted` — write the object's values in among its owner's.
    ///
    /// Data that does have the field's own key is read from there, so what was saved before the
    /// field became flat still loads. Where two names meet, whichever field was declared later is
    /// the one saved. That includes [`ADDITIONAL_KEY`]: only one of the two objects can have
    /// additional data, and it is the owner's that is kept.
    pub fn flat(mut self) -> Self {
        self.flat = true;
        self
    }
}

enum Entry<H> {
    Key(Rc<dyn DynManagedKey<H>>),
    Sub(SubField<H>),
}

impl<H> Entry<H> {
    fn name(&self) -> &str {
        match self {
            Entry::Key(key) => key.name(),
            Entry::Sub(sub) => &sub.name,
        }
    }

    /// The declared key, or the field's name where that is missing or empty.
    fn persisted_key(&self) -> &str {
        match self {
            Entry::Key(key) => key.persistent_key(),
            Entry::Sub(sub) => sub.persistent_key.as_deref(),
        }
        .filter(|key| !key.is_empty())
        .unwrap_or_else(|| self.name())
    }
}

/// `PersistedParser` — how one type is saved, declared once and shared by [`Rc`].
///
/// Fields are saved and loaded in the order they are declared. For loading that can matter: a
/// setter that clamps to a range wants the range set first.
///
/// No closure is ever called with the holder borrowed, so each is free to borrow it either way.
pub struct PersistedParser<H> {
    entries: Vec<Entry<H>>,
    skips: HashMap<String, SkipFn<H>>,
    additional: Option<GetObject<H>>,
    before_load: Option<Hook<H>>,
    after_load: Option<Hook<H>>,
}

impl<H> Default for PersistedParser<H> {
    fn default() -> Self {
        Self {
            entries: Vec::new(),
            skips: HashMap::new(),
            additional: None,
            before_load: None,
            after_load: None,
        }
    }
}

impl<H: 'static> PersistedParser<H> {
    /// A type with nothing to save.
    pub fn new() -> Self {
        Self::default()
    }

    /// Add every `@Persisted` key of `fields`. The others are left alone, so one [`FieldHolder`]
    /// serves both this and [`FieldHolder::create_refs`].
    ///
    /// [`FieldHolder::merge`] puts the parent's keys last, and the Java saves a superclass first.
    /// Call this for the parent and then for the child instead.
    pub fn fields(mut self, fields: &FieldHolder<H>) -> Self {
        let persisted = fields.fields().iter().filter(|key| key.flags().persisted);
        self.entries.extend(persisted.cloned().map(Entry::Key));
        self
    }

    /// Add a field holding an object of its own.
    pub fn sub_field(mut self, field: SubField<H>) -> Self {
        self.entries.push(Entry::Sub(field));
        self
    }

    /// `@SkipPersistedValue(field = …)` — leave a field out of a save while `when` is true, usually
    /// because it has its default value. `field` is the field's name, not the key it is saved
    /// under.
    ///
    /// A later call for the same field replaces the earlier one, as a subclass's method does.
    pub fn skip(
        mut self,
        field: impl Into<String>,
        when: impl Fn(&Rc<RefCell<H>>) -> bool + 'static,
    ) -> Self {
        self.skips.insert(field.into(), Box::new(when));
        self
    }

    /// `beforeDeserialize` — runs before anything is loaded.
    ///
    /// A type that [skips](PersistedParser::skip) defaults has to set them again here. Loading
    /// leaves a field that was not saved as it is, whatever it is. The Java's `FluidSlot` forgets
    /// to do this for its `capacity`, and so keeps an old one when a default is loaded over it.
    pub fn before_load(mut self, hook: impl Fn(&Rc<RefCell<H>>) + 'static) -> Self {
        self.before_load = Some(Box::new(hook));
        self
    }

    /// `afterDeserialize` — runs once everything is loaded, the additional data included.
    pub fn after_load(mut self, hook: impl Fn(&Rc<RefCell<H>>) + 'static) -> Self {
        self.after_load = Some(Box::new(hook));
        self
    }

    /// Join this to one holder, ready to save or load.
    pub fn bind(self: &Rc<Self>, holder: &Rc<RefCell<H>>) -> PersistedObject<H> {
        PersistedObject {
            parser: Rc::clone(self),
            holder: Rc::clone(holder),
        }
    }

    /// `createCodec(creator)`'s `decode` — load into a new instance. Whatever `data` does not
    /// mention is as `create` left it.
    ///
    /// `None` when `data` is not a map. The Java calls that a success and returns the instance with
    /// nothing read into it, so a broken file cannot be told from an empty one.
    pub fn decode(
        self: &Rc<Self>,
        create: impl FnOnce() -> H,
        data: &Value,
    ) -> Option<Rc<RefCell<H>>> {
        let data = data.as_object()?;
        let holder = Rc::new(RefCell::new(create()));
        self.bind(&holder).load_from(data);
        Some(holder)
    }

    /// `persistedKey(field)` — the key a field is saved under, or `None` when it is not saved at
    /// all.
    ///
    /// For finding a field's value in what an object saved, as an editor does to mark the rows that
    /// differ from a template.
    pub fn persisted_key(&self, field: &str) -> Option<&str> {
        self.find(field).map(Entry::persisted_key)
    }

    /// `isPersistedFlat(field)` — whether a field's values are saved in among its owner's, so that
    /// a path to one of them has no segment for the field.
    pub fn is_persisted_flat(&self, field: &str) -> bool {
        matches!(self.find(field), Some(Entry::Sub(sub)) if sub.flat)
    }

    /// The last field of that name, which is the subclass's when it hides one of its parent's.
    fn find(&self, field: &str) -> Option<&Entry<H>> {
        self.entries.iter().rfind(|entry| entry.name() == field)
    }

    fn is_skipped(&self, entry: &Entry<H>, holder: &Rc<RefCell<H>>) -> bool {
        self.skips
            .get(entry.name())
            .is_some_and(|when| when(holder))
    }
}

impl<H: PersistedSerializable + 'static> PersistedParser<H> {
    /// `serializeAdditionalNBT` and `deserializeAdditionalNBT` — also save what the holder writes
    /// by hand, as its own [`PersistedSerializable`], under [`ADDITIONAL_KEY`].
    ///
    /// It is loaded after every field. The Java can return any tag here, and every override in the
    /// library returns a compound.
    pub fn additional(mut self) -> Self {
        self.additional = Some(Box::new(|holder| Some(Box::new(Rc::clone(holder)))));
        self
    }
}

/// One holder and the [`PersistedParser`] of its type, made by [`PersistedParser::bind`].
///
/// This is what an `IPersistedSerializable` is in Java. Saving and loading are the methods of
/// [`PersistedSerializable`].
pub struct PersistedObject<H> {
    parser: Rc<PersistedParser<H>>,
    holder: Rc<RefCell<H>>,
}

impl<H: 'static> PersistedSerializable for PersistedObject<H> {
    fn save_to(&self, out: &mut Map<String, Value>) {
        let Self { parser, holder } = self;
        for entry in &parser.entries {
            if parser.is_skipped(entry, holder) {
                continue;
            }
            let value = match entry {
                Entry::Key(key) => key.get_value(holder),
                Entry::Sub(sub) => match (sub.get)(holder) {
                    Some(object) if sub.flat => {
                        object.save_to(out);
                        continue;
                    }
                    Some(object) => object.to_value(),
                    None => continue,
                },
            };
            out.insert(entry.persisted_key().to_owned(), value);
        }
        if let Some(object) = parser.additional.as_ref().and_then(|get| get(holder)) {
            out.insert(ADDITIONAL_KEY.to_owned(), object.to_value());
        }
    }

    fn load_from(&mut self, data: &Map<String, Value>) {
        let Self { parser, holder } = self;
        if let Some(hook) = &parser.before_load {
            hook(holder);
        }
        for entry in &parser.entries {
            let saved = data.get(entry.persisted_key());
            match (entry, saved) {
                (Entry::Key(key), Some(value)) => {
                    let is_null = is_empty_or_string_null(value);
                    key.set_value(holder, if is_null { Value::Null } else { value.clone() });
                }
                (Entry::Key(_), None) => {}
                (Entry::Sub(sub), saved) => {
                    let Some(mut object) = (sub.get)(holder) else {
                        continue;
                    };
                    match saved {
                        Some(value) => object.load_value(value),
                        None if sub.flat => object.load_from(data),
                        None => {}
                    }
                }
            }
        }
        if let Some(value) = data.get(ADDITIONAL_KEY)
            && let Some(mut object) = parser.additional.as_ref().and_then(|get| get(holder))
        {
            object.load_value(value);
        }
        if let Some(hook) = &parser.after_load {
            hook(holder);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::syncdata::{Accessor, ManagedKey, Reader, Writer};
    use serde::Serialize;
    use serde::de::DeserializeOwned;
    use serde_json::json;

    /// A `@Persisted` key over a plain field.
    fn key<H: 'static, T>(name: &str, get: fn(&H) -> T, set: fn(&mut H, T)) -> ManagedKey<T, H>
    where
        T: Clone + Serialize + DeserializeOwned + 'static,
    {
        ManagedKey::new(
            name,
            move |holder: &Rc<RefCell<H>>| get(&holder.borrow()),
            Some(move |holder: &Rc<RefCell<H>>, value: T| set(&mut holder.borrow_mut(), value)),
            Accessor::unique(),
        )
        .persisted()
    }

    fn fields<H: 'static, const N: usize>(keys: [Rc<dyn DynManagedKey<H>>; N]) -> FieldHolder<H> {
        let mut fields = FieldHolder::new("Test");
        for key in keys {
            fields.push(key);
        }
        fields
    }

    fn shared<T>(value: T) -> Rc<RefCell<T>> {
        Rc::new(RefCell::new(value))
    }

    #[derive(Debug, Default, PartialEq)]
    struct Tank {
        fluid: String,
        amount: i32,
    }

    fn tank_parser() -> Rc<PersistedParser<Tank>> {
        Rc::new(PersistedParser::new().fields(&fields([
            Rc::new(key("fluid", |t: &Tank| t.fluid.clone(), |t, v| t.fluid = v)),
            Rc::new(key("amount", |t: &Tank| t.amount, |t, v| t.amount = v)),
        ])))
    }

    /// Saves itself by hand, like an `ItemStackHandler`.
    #[derive(Debug, Default, PartialEq)]
    struct Slots(Vec<String>);

    impl PersistedSerializable for Slots {
        fn save_to(&self, out: &mut Map<String, Value>) {
            out.insert("Items".into(), json!(self.0));
        }

        fn load_from(&mut self, data: &Map<String, Value>) {
            if let Some(items) = data.get("Items").and_then(Value::as_array) {
                self.0 = items
                    .iter()
                    .filter_map(|item| Some(item.as_str()?.to_owned()))
                    .collect();
            }
        }
    }

    /// One field of every kind.
    #[derive(Debug, Default, PartialEq)]
    struct Machine {
        energy: i64,
        label: Option<String>,
        cache: i32,
        input: Rc<RefCell<Tank>>,
        output: Option<Rc<RefCell<Tank>>>,
        slots: Rc<RefCell<Slots>>,
        notes: Vec<String>,
    }

    impl PersistedSerializable for Machine {
        fn save_to(&self, out: &mut Map<String, Value>) {
            out.insert("notes".into(), json!(self.notes));
        }

        fn load_from(&mut self, data: &Map<String, Value>) {
            if let Some(notes) = data.get("notes") {
                self.notes = serde_json::from_value(notes.clone()).unwrap_or_default();
            }
        }
    }

    fn machine_parser() -> Rc<PersistedParser<Machine>> {
        let cache = ManagedKey::new(
            "cache",
            |m: &Rc<RefCell<Machine>>| m.borrow().cache,
            Some(|m: &Rc<RefCell<Machine>>, v: i32| m.borrow_mut().cache = v),
            Accessor::unique(),
        );
        let (input, output) = (tank_parser(), tank_parser());
        Rc::new(
            PersistedParser::new()
                .fields(&fields([
                    Rc::new(key("energy", |m: &Machine| m.energy, |m, v| m.energy = v)),
                    Rc::new(
                        key("label", |m: &Machine| m.label.clone(), |m, v| m.label = v)
                            .persistent_key("name"),
                    ),
                    Rc::new(cache.dest_sync()),
                ]))
                .sub_field(SubField::new("input", move |m: &Rc<RefCell<Machine>>| {
                    Some(input.bind(&m.borrow().input))
                }))
                .sub_field(
                    SubField::new("output", move |m: &Rc<RefCell<Machine>>| {
                        m.borrow().output.as_ref().map(|tank| output.bind(tank))
                    })
                    .persistent_key("out"),
                )
                .sub_field(
                    SubField::new("slots", |m: &Rc<RefCell<Machine>>| {
                        Some(Rc::clone(&m.borrow().slots))
                    })
                    .flat(),
                )
                .additional(),
        )
    }

    fn full_machine() -> Machine {
        Machine {
            energy: i64::MAX,
            label: Some("ชื่อ".into()),
            cache: 7,
            input: shared(Tank {
                fluid: "water".into(),
                amount: 1000,
            }),
            output: Some(shared(Tank {
                fluid: "steam".into(),
                amount: -1,
            })),
            slots: shared(Slots(vec!["stone".into(), "dirt".into()])),
            notes: vec!["by hand".into()],
        }
    }

    fn saved_machine() -> Value {
        json!({
            "energy": i64::MAX,
            "name": "ชื่อ",
            "input": { "fluid": "water", "amount": 1000 },
            "out": { "fluid": "steam", "amount": -1 },
            "Items": ["stone", "dirt"],
            "_additional": { "notes": ["by hand"] },
        })
    }

    #[test]
    fn every_kind_of_field_round_trips() {
        let parser = machine_parser();
        let saved = parser.bind(&shared(full_machine())).to_value();
        assert_eq!(saved, saved_machine());

        let input = shared(Tank::default());
        let blank = shared(Machine {
            input: Rc::clone(&input),
            output: Some(Rc::default()),
            ..Machine::default()
        });
        parser.bind(&blank).load_value(&saved);
        let expected = Machine {
            cache: 0, // Synced, but not saved.
            ..full_machine()
        };
        assert_eq!(*blank.borrow(), expected);
        assert_eq!(input.borrow().amount, 1000, "written into, not replaced");
    }

    #[test]
    fn an_empty_type_saves_an_empty_map() {
        struct Nothing;
        let parser = Rc::new(PersistedParser::<Nothing>::new());
        let mut nothing = parser.bind(&shared(Nothing));
        assert_eq!(nothing.to_value(), json!({}));
        nothing.load_value(&saved_machine());
    }

    #[test]
    fn what_the_data_does_not_mention_is_kept() {
        let parser = machine_parser();
        let machine = shared(full_machine());
        parser.bind(&machine).load_value(&json!({}));
        assert_eq!(*machine.borrow(), full_machine());

        let partial = json!({ "energy": 1, "input": { "amount": 2 }, "cache": 99, "other": 3 });
        parser.bind(&machine).load_value(&partial);
        // Only a flat object looks among its owner's values.
        let beside = json!({ "fluid": "stray", "amount": 0 });
        parser.bind(&machine).load_value(&beside);
        let machine = machine.borrow();
        assert_eq!(machine.energy, 1);
        assert_eq!(machine.input.borrow().amount, 2);
        assert_eq!(machine.input.borrow().fluid, "water");
        assert_eq!(machine.cache, 7, "not persisted, so not read either");
    }

    #[test]
    fn a_broken_value_costs_only_its_own_field() {
        let parser = machine_parser();
        let machine = shared(full_machine());
        for not_a_map in [json!(null), json!(5), json!([1]), json!("{}")] {
            parser.bind(&machine).load_value(&not_a_map);
            assert_eq!(*machine.borrow(), full_machine());
        }

        parser.bind(&machine).load_value(&json!({
            "energy": "lots",
            "name": "new",
            "input": 5,
            "out": { "fluid": [], "amount": 3 },
            "_additional": "gone",
        }));
        let expected = Machine {
            label: Some("new".into()),
            output: Some(shared(Tank {
                fluid: "steam".into(),
                amount: 3,
            })),
            ..full_machine()
        };
        assert_eq!(*machine.borrow(), expected);
    }

    #[test]
    fn a_null_field_is_saved_and_clears_what_was_there() {
        let parser = machine_parser();
        let saved = parser.bind(&shared(Machine::default())).to_value();
        assert_eq!(saved["name"], Value::Null);
        assert!(saved.as_object().unwrap().contains_key("name"));

        // The second is how the Java spells it.
        for spelling in [json!(null), json!("_NULL_")] {
            let machine = shared(full_machine());
            parser
                .bind(&machine)
                .load_value(&json!({ "name": spelling }));
            assert_eq!(machine.borrow().label, None);
        }
        // A field that cannot be null keeps its value rather than taking the marker as text.
        let tank = shared(Tank {
            fluid: "water".into(),
            amount: 1,
        });
        let nulls = json!({ "fluid": "_NULL_", "amount": null });
        tank_parser().bind(&tank).load_value(&nulls);
        assert_eq!(tank.borrow().fluid, "water");
        assert_eq!(tank.borrow().amount, 1);
    }

    #[test]
    fn a_null_object_is_not_saved_and_not_loaded_into() {
        let parser = machine_parser();
        let machine = shared(Machine::default());
        let saved = parser.bind(&machine).to_value();
        assert!(!saved.as_object().unwrap().contains_key("out"));

        parser.bind(&machine).load_value(&saved_machine());
        assert_eq!(machine.borrow().output, None);
        assert_eq!(machine.borrow().energy, i64::MAX, "the rest still loads");
    }

    #[test]
    fn a_flat_object_reads_its_own_key_when_there_is_one() {
        let parser = machine_parser();
        let machine = shared(Machine::default());
        // Saved before the field became flat. The stray value beside it is not looked at.
        let old = json!({ "slots": { "Items": ["old"] }, "Items": ["stray"] });
        parser.bind(&machine).load_value(&old);
        assert_eq!(machine.borrow().slots.borrow().0, ["old"]);
    }

    /// A tank flattened into its owner, both with an `amount` and additional data.
    #[derive(Default)]
    struct Pump {
        amount: i32,
        tank: Rc<RefCell<Leaky>>,
    }

    #[derive(Default)]
    struct Leaky {
        amount: i32,
        additional: i32,
    }

    impl PersistedSerializable for Leaky {
        fn save_to(&self, out: &mut Map<String, Value>) {
            out.insert("leak".into(), json!(self.additional));
        }

        fn load_from(&mut self, data: &Map<String, Value>) {
            self.additional = data.get("leak").and_then(Value::as_i64).unwrap_or(-1) as i32;
        }
    }

    impl PersistedSerializable for Pump {
        fn save_to(&self, out: &mut Map<String, Value>) {
            out.insert("pump".into(), json!(true));
        }

        fn load_from(&mut self, _data: &Map<String, Value>) {}
    }

    #[test]
    fn where_flat_names_meet_the_later_field_is_saved() {
        let amount = || {
            fields([Rc::new(key(
                "amount",
                |p: &Pump| p.amount,
                |p, v| p.amount = v,
            ))])
        };
        let leaky = Rc::new(
            PersistedParser::new()
                .fields(&fields([Rc::new(key(
                    "amount",
                    |t: &Leaky| t.amount,
                    |t, v| t.amount = v,
                ))]))
                .additional(),
        );
        let tank = || {
            let leaky = Rc::clone(&leaky);
            SubField::new("tank", move |p: &Rc<RefCell<Pump>>| {
                Some(leaky.bind(&p.borrow().tank))
            })
            .flat()
        };
        let pump = shared(Pump {
            amount: 1,
            tank: shared(Leaky {
                amount: 2,
                additional: 3,
            }),
        });

        let tank_last = Rc::new(PersistedParser::new().fields(&amount()).sub_field(tank()));
        assert_eq!(
            tank_last.bind(&pump).to_value(),
            json!({ "amount": 2, "_additional": { "leak": 3 } })
        );
        let owner_last = Rc::new(PersistedParser::new().sub_field(tank()).fields(&amount()));
        assert_eq!(owner_last.bind(&pump).to_value()["amount"], json!(1));

        // Loading gives the one value to both.
        tank_last.bind(&pump).load_value(&json!({ "amount": 9 }));
        assert_eq!(
            (pump.borrow().amount, pump.borrow().tank.borrow().amount),
            (9, 9)
        );

        // The owner's additional data takes the place of the tank's, which then reads the wrong
        // map.
        let both = Rc::new(PersistedParser::new().sub_field(tank()).additional());
        let saved = both.bind(&pump).to_value();
        assert_eq!(saved[ADDITIONAL_KEY], json!({ "pump": true }));
        both.bind(&pump).load_value(&saved);
        assert_eq!(pump.borrow().tank.borrow().additional, -1);
    }

    fn skipping_parser() -> PersistedParser<Tank> {
        PersistedParser::new()
            .fields(&fields([
                Rc::new(key("fluid", |t: &Tank| t.fluid.clone(), |t, v| t.fluid = v)),
                Rc::new(
                    key("amount", |t: &Tank| t.amount, |t, v| t.amount = v).persistent_key("mb"),
                ),
            ]))
            .skip("amount", |tank| tank.borrow().amount == 0)
            .skip("no such field", |_| true)
    }

    #[test]
    fn a_skipped_field_needs_the_reset_to_come_back() {
        let saved = |amount| {
            let tank = shared(Tank {
                fluid: String::new(),
                amount,
            });
            Rc::new(skipping_parser()).bind(&tank).to_value()
        };
        assert_eq!(saved(0), json!({ "fluid": "" }));
        assert_eq!(saved(5), json!({ "fluid": "", "mb": 5 }));

        let load_over = |parser: PersistedParser<Tank>| {
            let tank = shared(Tank {
                fluid: "water".into(),
                amount: 8,
            });
            Rc::new(parser).bind(&tank).load_value(&saved(0));
            tank.borrow().amount
        };
        assert_eq!(load_over(skipping_parser()), 8, "stale");
        let resetting = skipping_parser().before_load(|tank| *tank.borrow_mut() = Tank::default());
        assert_eq!(load_over(resetting), 0);
    }

    #[test]
    fn a_later_skip_replaces_the_earlier_one() {
        let parser = Rc::new(skipping_parser().skip("amount", |tank| tank.borrow().amount == 1));
        let saved = |amount| {
            let tank = Tank {
                fluid: String::new(),
                amount,
            };
            parser.bind(&shared(tank)).to_value()
        };
        assert_eq!(saved(0), json!({ "fluid": "", "mb": 0 }));
        assert_eq!(saved(1), json!({ "fluid": "" }));
    }

    #[test]
    fn a_skip_applies_to_an_object_field_too() {
        let tank = tank_parser();
        let parser = Rc::new(
            PersistedParser::new()
                .sub_field(SubField::new("input", move |m: &Rc<RefCell<Machine>>| {
                    Some(tank.bind(&m.borrow().input))
                }))
                .skip("input", |m| *m.borrow().input.borrow() == Tank::default()),
        );
        let saved = |machine| parser.bind(&shared(machine)).to_value();
        assert_eq!(saved(Machine::default()), json!({}));
        assert_eq!(saved(full_machine())["input"]["amount"], json!(1000));
    }

    /// Two setters like `ProgressBar`'s, where the second clamps to what the first set. The keys
    /// sort the other way round.
    #[derive(Default)]
    struct Bar {
        max: i32,
        value: i32,
        seen: Vec<String>,
    }

    impl PersistedSerializable for Bar {
        fn save_to(&self, _out: &mut Map<String, Value>) {}

        fn load_from(&mut self, _data: &Map<String, Value>) {
            self.seen.push("additional".into());
        }
    }

    #[test]
    fn a_load_runs_in_order() {
        let set_max = |bar: &mut Bar, max| {
            bar.max = max;
            bar.seen.push(format!("max {max}"));
        };
        let set_value = |bar: &mut Bar, value: i32| {
            bar.value = value.min(bar.max);
            bar.seen.push(format!("amount {value}"));
        };
        let parent = fields([Rc::new(key("max", |b: &Bar| b.max, set_max))]);
        let own = fields([Rc::new(key("amount", |b: &Bar| b.value, set_value))]);
        let hook = |name: &'static str| {
            move |bar: &Rc<RefCell<Bar>>| bar.borrow_mut().seen.push(name.into())
        };
        let parser = Rc::new(
            PersistedParser::new()
                .after_load(hook("after"))
                .additional()
                .before_load(hook("before"))
                .fields(&parent)
                .fields(&own),
        );

        let bar = shared(Bar::default());
        let data = json!({ "amount": 50, "max": 20, "_additional": {} });
        parser.bind(&bar).load_value(&data);
        assert_eq!(
            bar.borrow().seen,
            ["before", "max 20", "amount 50", "additional", "after"]
        );
        assert_eq!(bar.borrow().value, 20);

        // Additional data that was never saved is not reported as empty. The hooks still run.
        bar.borrow_mut().seen.clear();
        parser.bind(&bar).load_value(&json!({}));
        assert_eq!(bar.borrow().seen, ["before", "after"]);

        // Nothing runs for data that is not a map.
        bar.borrow_mut().seen.clear();
        parser.bind(&bar).load_value(&json!(1));
        assert!(bar.borrow().seen.is_empty());
    }

    #[test]
    fn decoding_starts_from_what_the_creator_made() {
        let parser = tank_parser();
        let create = || Tank {
            fluid: "water".into(),
            amount: 3,
        };
        let decoded = parser.decode(create, &json!({ "amount": 4 })).unwrap();
        assert_eq!(decoded.borrow().fluid, "water");
        assert_eq!(decoded.borrow().amount, 4);
        let untouched = parser.decode(create, &json!({})).unwrap();
        assert_eq!(*untouched.borrow(), create());

        for not_a_map in [json!(null), json!([]), json!("water")] {
            assert!(parser.decode(create, &not_a_map).is_none());
        }
    }

    #[test]
    fn a_stream_carries_the_saved_form() {
        let parser = machine_parser();
        let mut writer = Writer::new();
        writer.write_value(&parser.bind(&shared(full_machine())).to_value());
        writer.write_str("next");

        let bytes = writer.into_bytes();
        let mut reader = Reader::new(&bytes);
        // This end has no output tank. The Java leaves the tank's bytes unread there, and
        // everything after them is misread.
        let received = shared(Machine::default());
        parser.bind(&received).load_value(&reader.read_value());
        assert_eq!(received.borrow().notes, ["by hand"]);
        assert_eq!(received.borrow().output, None);
        assert_eq!(reader.read_str(), "next");

        let kept = shared(full_machine());
        parser
            .bind(&kept)
            .load_value(&Reader::new(&[]).read_value());
        assert_eq!(*kept.borrow(), full_machine(), "nothing arrived");
    }

    #[test]
    fn a_field_can_be_looked_up_in_what_was_saved() {
        let parser = machine_parser();
        assert_eq!(parser.persisted_key("energy"), Some("energy"));
        assert_eq!(parser.persisted_key("label"), Some("name"));
        assert_eq!(parser.persisted_key("output"), Some("out"));
        for unsaved in ["cache", "name", ""] {
            assert_eq!(parser.persisted_key(unsaved), None);
        }
        assert!(parser.is_persisted_flat("slots"));
        for not_flat in ["input", "energy", "cache"] {
            assert!(!parser.is_persisted_flat(not_flat));
        }

        // An empty key is no key, and a subclass's field hides its parent's.
        let amount = |saved_as: &str| {
            fields([Rc::new(
                key("amount", |t: &Tank| t.amount, |t, v| t.amount = v).persistent_key(saved_as),
            )])
        };
        let parent = PersistedParser::new().fields(&amount(""));
        assert_eq!(parent.persisted_key("amount"), Some("amount"));
        let child = parent.fields(&amount("mb"));
        assert_eq!(child.persisted_key("amount"), Some("mb"));
    }

    /// What [`SubField`]'s documentation says to do with an object the holder owns.
    #[test]
    fn an_owned_object_is_an_ordinary_key() {
        #[derive(Default)]
        struct Chest {
            slots: Slots,
        }
        let parser = Rc::new(PersistedParser::new().fields(&fields([Rc::new(key(
            "slots",
            |c: &Chest| c.slots.to_value(),
            |c, saved| c.slots.load_value(&saved),
        ))])));
        let full = shared(Chest {
            slots: Slots(vec!["stone".into()]),
        });
        let saved = parser.bind(&full).to_value();
        assert_eq!(saved, json!({ "slots": { "Items": ["stone"] } }));

        let loaded = parser.decode(Chest::default, &saved).unwrap();
        assert_eq!(loaded.borrow().slots, full.borrow().slots);
    }
}
