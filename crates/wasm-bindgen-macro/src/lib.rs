//! `#[wasm_bindgen]`, on a block of functions JavaScript would have. Each becomes one that calls the function of
//! its name in `wasm_bindgen::host`, and does not compile when there is none.

use proc_macro::{Delimiter, TokenStream, TokenTree};

/// Turns `extern "C" { fn now() -> f64; }` into `fn now() -> f64 { ::wasm_bindgen::host::now() }`.
#[proc_macro_attribute]
pub fn wasm_bindgen(_: TokenStream, item: TokenStream) -> TokenStream {
    let block = item.into_iter().find_map(|token| match token {
        TokenTree::Group(group) if group.delimiter() == Delimiter::Brace => Some(group.stream()),
        _ => None,
    });
    let Some(block) = block else {
        return r#"compile_error!("only a block of imports can be given to this wasm_bindgen");"#
            .parse()
            .expect("it is Rust");
    };
    let is_end =
        |token: &TokenTree| matches!(token, TokenTree::Punct(mark) if mark.as_char() == ';');
    let tokens: Vec<_> = block.into_iter().collect();
    tokens
        .split(is_end)
        .filter(|declaration| !declaration.is_empty())
        .flat_map(with_body)
        .collect()
}

/// One declaration, without its `#[wasm_bindgen(...)]` and with a body.
fn with_body(declaration: &[TokenTree]) -> TokenStream {
    let mut own = Vec::new();
    let mut tokens = declaration.iter().peekable();
    while let Some(token) = tokens.next() {
        let attribute = match (token, tokens.peek()) {
            (TokenTree::Punct(mark), Some(TokenTree::Group(group))) if mark.as_char() == '#' => {
                group.stream().to_string()
            }
            _ => String::new(),
        };
        if attribute.starts_with("wasm_bindgen") {
            tokens.next();
        } else {
            own.push(token.clone());
        }
    }
    let name = own
        .iter()
        .skip_while(|token| token.to_string() != "fn")
        .nth(1)
        .map(ToString::to_string)
        .unwrap_or_default();
    let arguments = own.iter().find_map(|token| match token {
        TokenTree::Group(group) if group.delimiter() == Delimiter::Parenthesis => Some(group),
        _ => None,
    });
    let arguments: Vec<_> = arguments
        .map(|group| group.stream().into_iter().collect())
        .unwrap_or_default();
    let is_comma =
        |token: &TokenTree| matches!(token, TokenTree::Punct(mark) if mark.as_char() == ',');
    let first = |argument: &[TokenTree]| argument.first().map(ToString::to_string);
    let names: Vec<_> = arguments.split(is_comma).filter_map(first).collect();
    let body = format!("{{ ::wasm_bindgen::host::{name}({}) }}", names.join(", "));
    let body: TokenStream = body.parse().expect("it is Rust");
    own.into_iter().chain(body).collect()
}
