//! `TokenTypesTest` — what a piece of code is.
//!
//! Java compiles the pattern of a type and asks it for a match, anywhere in the text for what fits and of the
//! whole text for what does not. A type here is a function, for this crate has no regular expressions, and a
//! language is a list of them. So both are asked the stricter way: a token that starts where the text starts,
//! and is all of it.
//!
//! Dropped are `testTokenTypeEquality` and that a type of keywords is made from a list of them. A token says
//! what it is by a name, and nothing compares types. The first would catch a style that is looked up by a type
//! and not found because it is another instance of the same.

use ldlib2::gui::ui::elements::code::Language;

/// How long the token of a type is that `text` starts with.
#[track_caller]
fn length(language: &Language, kind: &str, text: &str) -> Option<usize> {
    let kind = language.types.iter().find(|own| own.name == kind);
    let length = (kind.expect("a type of the language").find)(text, 0);
    length.filter(|length| *length > 0)
}

#[track_caller]
fn are(language: &Language, kind: &str, texts: &[&str]) {
    for text in texts {
        let own = length(language, kind, text);
        assert_eq!(own, Some(text.len()), "{text:?} is a whole {kind}");
    }
}

#[track_caller]
fn are_not(language: &Language, kind: &str, texts: &[&str]) {
    for text in texts {
        let own = length(language, kind, text);
        assert_ne!(own, Some(text.len()), "{text:?} is no whole {kind}");
    }
}

/// `testKeyword`, `testIdentifier`, `testNumber`, `testOperator`.
#[test]
fn words_numbers_and_signs() {
    let js = Language::JAVASCRIPT;
    are(js, "Keyword", &["if", "else", "while", "for"]);
    are_not(js, "Keyword", &["iffy", "whileLoop"]);
    let names = ["variable", "_private", "myVar123", "CamelCase"];
    are(js, "Identifier", &names);
    are_not(js, "Identifier", &["123invalid"]);
    are(js, "Number", &["0", "123", "999"]);
    are_not(js, "Number", &["123abc"]);
    let signs = ["+", "-", "*", "/", "==", "!=", "<=", ">=", "&&", "||"];
    are(js, "Operator", &signs);
}

/// `testString`, `testComment`, `testWhitespace`, `testOther`.
#[test]
fn what_is_between_words() {
    let js = Language::JAVASCRIPT;
    let strings = [
        r#""hello world""#,
        r#""""#,
        r#""escaped \" quote""#,
        r#""line\nbreak""#,
    ];
    are(js, "String", &strings);
    are_not(js, "String", &[r#""unclosed"#]);
    let comments = [
        "// this is a comment",
        "//comment",
        "/* comment */",
        "/* multi\nline\ncomment */",
        "/**/",
    ];
    are(js, "Comment", &comments);
    are(js, "Whitespace", &[" ", "   ", "\t", "\n", " \t\n "]);
    are(js, "Other", &["@", "$", "%", "a"]);
    are_not(js, "Other", &["ab"]);
}

/// `testCssClassSelector`, `testCssIdSelector`, `testCssCombinator`, `testCssPseudo`, `testCssAttribute`.
#[test]
fn the_parts_of_a_selector() {
    let lss = Language::LSS;
    let classes = [".class-name", ".myClass", ".btn-primary", "._hidden"];
    are(lss, "CSSClassSelector", &classes);
    are_not(lss, "CSSClassSelector", &[".123invalid"]);
    are(
        lss,
        "CSSIdSelector",
        &["#main", "#header-section", "#_private"],
    );
    are_not(lss, "CSSIdSelector", &["#123", "#ffffff"]);
    are(lss, "CSSCombinator", &[">", "+", "~"]);
    let states = [
        ":hover",
        ":active",
        "::before",
        "::after",
        ":nth-child(2)",
        ":not(.class)",
    ];
    are(lss, "CSSPseudo", &states);
    let attributes = ["[type='text']", "[href]", "[data-value='123']", "[]"];
    are(lss, "CSSAttribute", &attributes);
}

/// `testCssProperty`, whose colon is not part of it, `testCssUnit`, `testCssColor`, `testCssImportant`.
#[test]
fn the_parts_of_a_declaration() {
    let lss = Language::LSS;
    for text in ["color:", "background-color:", "margin:", "font-size:"] {
        let name = text.len() - 1;
        assert_eq!(length(lss, "CSSProperty", text), Some(name), "{text}");
    }
    let units = [
        "10px", "1.5em", "100%", "50vh", "2rem", "90deg", "500ms", "0.5s",
    ];
    are(lss, "CSSUnit", &units);
    let colors = [
        "#fff",
        "#ffffff",
        "#12345678",
        "#FFF",
        "rgb(255, 0, 0)",
        "rgba(255, 0, 0, 0.5)",
        "rgb(100%, 50%, 0%)",
        "rgba(100%, 50%, 0%, 0.8)",
    ];
    are(lss, "CSSColor", &colors);
    are(lss, "CSSImportant", &["!important"]);
}
