//! `utils.TypeUtils` and `utils.ReflectionUtils` — what is left once there is no `Class<?>`.
//!
//! Both classes ask the runtime about types, and Rust has no runtime to ask. The stand-in for a
//! `java.lang.reflect.Type` already exists as [`TypeDesc`], so this module adds no second one. What
//! survives is a single rule: whether a node graph may connect a port of one type to a port of
//! another, which is a real question at runtime and not a workaround.
//!
//! # What collapsed in `TypeUtils`
//!
//! - **The class hierarchy** is an argument. `Class.isAssignableFrom` reads it from the JVM; here the
//!   caller declares it, as a function from two types to a yes or no.
//! - **Boxing.** The primitive-to-wrapper map makes `int` accept `Integer`. Rust has one `i32`.
//! - **Wildcards.** `List<? extends Number>` accepts whatever `List<Number>` does under these rules,
//!   because type arguments are already compared covariantly. The wildcard branch adds nothing, so
//!   [`TypeDesc`] needs no wildcard.
//! - **A raw class against a parameterized one**, `List` against `List<String>`, goes to the declared
//!   hierarchy like any other pair whose shapes differ.
//!
//! # What was dropped from `ReflectionUtils`
//!
//! - `getRawType` strips a `Type` down to the `Class<?>` its callers use as a lookup key. A
//!   [`TypeDesc`] is that key already, and
//!   [`AccessorRegistries::find`](crate::syncdata::AccessorRegistries::find) is the walk to the element
//!   type.
//! - `findAnnotationClasses`, `findAnnotationStaticField` and `findAnnotationStaticMethod` scan every
//!   mod jar for an annotation. There is nothing to scan: whoever has something to register passes
//!   it to the registry. Their `onFinished` callback goes too, since the line after the registration
//!   is when it is finished.

use crate::syncdata::TypeDesc;

/// `TypeUtils`.
pub struct TypeUtils;

impl TypeUtils {
    /// `TypeUtils.isAssignableFrom(target, source)` — whether a `source` may go where a `target` is
    /// expected.
    ///
    /// Two types of one shape compare by their arguments, covariantly: a `List<Integer>` goes into a
    /// `List<Number>`. That is looser than Java's own compiler and is what the Java does here. Any
    /// other pair is decided by `is_subtype(target, source)`, which is only asked about types that
    /// are not equal. It has to answer for indirect supertypes too, as the JVM's does.
    pub fn is_assignable_from(
        target: &TypeDesc,
        source: &TypeDesc,
        is_subtype: &dyn Fn(&TypeDesc, &TypeDesc) -> bool,
    ) -> bool {
        if target == source {
            return true;
        }
        match (target, source) {
            (TypeDesc::List(t), TypeDesc::List(s))
            | (TypeDesc::Set(t), TypeDesc::Set(s))
            | (TypeDesc::Array(t), TypeDesc::Array(s))
            | (TypeDesc::Optional(t), TypeDesc::Optional(s)) => {
                Self::is_assignable_from(t, s, is_subtype)
            }
            (TypeDesc::Map(tk, tv), TypeDesc::Map(sk, sv)) => {
                Self::is_assignable_from(tk, sk, is_subtype)
                    && Self::is_assignable_from(tv, sv, is_subtype)
            }
            _ => is_subtype(target, source),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NUMBER: TypeDesc = TypeDesc::Named("Number");
    const INTEGER: TypeDesc = TypeDesc::Named("Integer");
    const STRING: TypeDesc = TypeDesc::Named("String");
    const OBJECT: TypeDesc = TypeDesc::Named("Object");

    /// `Integer` is a `Number`, and everything is an `Object`.
    fn hierarchy(target: &TypeDesc, source: &TypeDesc) -> bool {
        *target == OBJECT || (*target == NUMBER && *source == INTEGER)
    }

    fn assignable(target: &TypeDesc, source: &TypeDesc) -> bool {
        TypeUtils::is_assignable_from(target, source, &hierarchy)
    }

    fn list(of: TypeDesc) -> TypeDesc {
        TypeDesc::List(Box::new(of))
    }

    fn map(key: TypeDesc, value: TypeDesc) -> TypeDesc {
        TypeDesc::Map(Box::new(key), Box::new(value))
    }

    #[test]
    fn a_type_accepts_itself_without_asking_the_hierarchy() {
        let refuses_everything = |_: &TypeDesc, _: &TypeDesc| false;
        for desc in [STRING, list(STRING), map(STRING, list(INTEGER))] {
            assert!(TypeUtils::is_assignable_from(
                &desc,
                &desc,
                &refuses_everything
            ));
        }
    }

    #[test]
    fn assignability_only_goes_up() {
        assert!(assignable(&NUMBER, &INTEGER));
        assert!(!assignable(&INTEGER, &NUMBER));
        assert!(!assignable(&NUMBER, &STRING));
    }

    #[test]
    fn arguments_are_covariant_at_every_depth() {
        assert!(assignable(&list(NUMBER), &list(INTEGER)));
        assert!(!assignable(&list(INTEGER), &list(NUMBER)));
        assert!(assignable(&list(list(NUMBER)), &list(list(INTEGER))));
        for shape in [TypeDesc::Set, TypeDesc::Array, TypeDesc::Optional] {
            assert!(assignable(
                &shape(Box::new(NUMBER)),
                &shape(Box::new(INTEGER))
            ));
            assert!(!assignable(
                &shape(Box::new(NUMBER)),
                &shape(Box::new(STRING))
            ));
        }
    }

    #[test]
    fn a_map_needs_both_arguments_to_fit() {
        assert!(assignable(&map(STRING, NUMBER), &map(STRING, INTEGER)));
        assert!(!assignable(&map(STRING, NUMBER), &map(INTEGER, INTEGER)));
        assert!(!assignable(&map(STRING, NUMBER), &map(STRING, STRING)));
    }

    #[test]
    fn different_shapes_are_left_to_the_hierarchy() {
        assert!(assignable(&OBJECT, &list(STRING)));
        assert!(!assignable(&list(STRING), &OBJECT));
        // The same argument does not make a set a list.
        assert!(!assignable(&list(STRING), &TypeDesc::Set(Box::new(STRING))));
    }
}
