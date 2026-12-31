//! The grammar of `#[contract(...)]`, `module_contract!{...}` and
//! `#[verifies(...)]`.
//!
//! The macros and the scanner both use this crate, so what compiles is exactly
//! what the scanner reads.
#![forbid(unsafe_code)]

use proc_macro2::{Delimiter, Span, TokenStream, TokenTree};
use syn::ext::IdentExt;
use syn::parse::{Parse, ParseStream};
use syn::{Error, Ident, LitStr, Token};
use tv_policy::{Category, TestKind, Tier, fields, lean};

/// Where the formal statement is written.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StatementSource {
    Inline(String),
    /// A file below the crate's directory.
    File(String),
}

/// The checked fields of a contract.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Contract {
    pub id: String,
    pub promise: String,
    pub statement: StatementSource,
    pub tier: Tier,
    /// A Lean file below the crate's directory with definitions that the
    /// statement uses. Its content is part of what a person signs.
    pub definitions: Option<String>,
}

/// The checked fields of a `#[verifies(...)]` mark on a test.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Verifies {
    pub id: String,
    pub kind: Option<TestKind>,
    pub category: Option<Category>,
}

const CONTRACT_FIELDS: &str = "a contract has the fields `id`, `promise`, `statement` (or \
     `statement_file`) and `tier`, and may have `definitions`";
const TIERS: &str = "`tier` must be T0 (baseline), T1 (tested), T2 (model-tested), \
     T3 (bounded-checked), T4 (proved) or D (design)";

/// Collects errors, so that one compile shows every mistake.
#[derive(Default)]
struct Errors(Option<Error>);

impl Errors {
    fn push(&mut self, error: Error) {
        match &mut self.0 {
            Some(first) => first.combine(error),
            None => self.0 = Some(error),
        }
    }

    fn check(&mut self, span: Span, result: Result<(), &'static str>) {
        if let Err(message) = result {
            self.push(Error::new(span, message));
        }
    }
}

fn set<T>(slot: &mut Option<T>, key: &Ident, value: T) -> syn::Result<()> {
    if slot.replace(value).is_some() {
        return Err(Error::new(key.span(), format!("`{key}` is given twice")));
    }
    Ok(())
}

fn comma(input: ParseStream) -> syn::Result<()> {
    if !input.is_empty() {
        input.parse::<Token![,]>()?;
    }
    Ok(())
}

impl Parse for Contract {
    fn parse(input: ParseStream) -> syn::Result<Self> {
        let (mut id, mut promise, mut inline, mut file) = (None, None, None, None);
        let (mut tier, mut definitions) = (None, None);
        while !input.is_empty() {
            let key = input.call(Ident::parse_any)?;
            input.parse::<Token![=]>()?;
            match key.to_string().as_str() {
                "id" => set(&mut id, &key, input.parse::<LitStr>()?)?,
                "promise" => set(&mut promise, &key, input.parse::<LitStr>()?)?,
                "statement" => set(&mut inline, &key, input.parse::<LitStr>()?)?,
                "statement_file" => set(&mut file, &key, input.parse::<LitStr>()?)?,
                "definitions" => set(&mut definitions, &key, input.parse::<LitStr>()?)?,
                "tier" => {
                    let value = input
                        .parse::<Ident>()
                        .map_err(|error| Error::new(error.span(), TIERS))?;
                    set(&mut tier, &key, value)?;
                }
                _ => {
                    let message = format!("unknown field `{key}`: {CONTRACT_FIELDS}");
                    return Err(Error::new(key.span(), message));
                }
            }
            comma(input)?;
        }

        let mut errors = Errors::default();
        let mut missing = |field: &str| {
            let message = format!("the contract has no `{field}`: {CONTRACT_FIELDS}");
            errors.push(Error::new(Span::call_site(), message));
        };
        if id.is_none() {
            missing("id");
        }
        if promise.is_none() {
            missing("promise");
        }
        if inline.is_none() && file.is_none() {
            missing("statement");
        }
        if tier.is_none() {
            missing("tier");
        }
        if let Some(id) = &id {
            errors.check(id.span(), fields::check_id(&id.value()));
        }
        if let Some(promise) = &promise {
            errors.check(promise.span(), fields::check_promise(&promise.value()));
        }
        if let Some(statement) = &inline {
            errors.check(
                statement.span(),
                fields::check_statement(&statement.value()),
            );
        }
        if let Some(path) = &file {
            errors.check(path.span(), fields::check_file(&path.value()));
            if inline.is_some() {
                let message = "give either `statement` or `statement_file`, not both";
                errors.push(Error::new(path.span(), message));
            }
        }
        if let Some(path) = &definitions {
            errors.check(path.span(), fields::check_file(&path.value()));
        }
        let parsed_tier = tier.as_ref().and_then(|t| t.to_string().parse().ok());
        if let (Some(statement), Some(Tier::T4)) = (&inline, parsed_tier)
            && let Err(message) = lean::check_statement(&statement.value())
        {
            errors.push(Error::new(statement.span(), message));
        }
        if let (Some(tier), None) = (&tier, parsed_tier) {
            errors.push(Error::new(tier.span(), TIERS));
        }
        if let Some(error) = errors.0 {
            return Err(error);
        }
        let statement = match (inline, file) {
            (Some(text), _) => Some(StatementSource::Inline(text.value())),
            (None, Some(path)) => Some(StatementSource::File(path.value())),
            (None, None) => None,
        };
        match (id, promise, statement, parsed_tier) {
            (Some(id), Some(promise), Some(statement), Some(tier)) => Ok(Self {
                id: id.value(),
                promise: promise.value(),
                statement,
                tier,
                definitions: definitions.map(|path| path.value()),
            }),
            _ => Err(Error::new(Span::call_site(), CONTRACT_FIELDS)),
        }
    }
}

fn one_of<T: std::str::FromStr>(value: &Ident, field: &str, all: &[&str]) -> syn::Result<T> {
    value.to_string().parse().map_err(|_| {
        let message = format!("`{field}` must be one of {}", all.join(", "));
        Error::new(value.span(), message)
    })
}

impl Parse for Verifies {
    fn parse(input: ParseStream) -> syn::Result<Self> {
        let id: LitStr = input.parse().map_err(|error| {
            let message = "start with the identifier of the specification: \
                           #[verifies(\"kit.focus.next\")]";
            Error::new(error.span(), message)
        })?;
        fields::check_id(&id.value()).map_err(|message| Error::new(id.span(), message))?;
        comma(input)?;
        let (mut kind, mut category) = (None, None);
        while !input.is_empty() {
            let key: Ident = input.parse()?;
            input.parse::<Token![=]>()?;
            let value: Ident = input.parse()?;
            match key.to_string().as_str() {
                "kind" => {
                    let all: Vec<_> = TestKind::ALL.iter().map(|k| k.as_str()).collect();
                    set(&mut kind, &key, one_of(&value, "kind", &all)?)?;
                }
                "category" => {
                    let all: Vec<_> = Category::ALL.iter().map(|c| c.as_str()).collect();
                    set(&mut category, &key, one_of(&value, "category", &all)?)?;
                }
                _ => {
                    let message = format!(
                        "unknown field `{key}`: a `verifies` mark takes `kind` and `category`"
                    );
                    return Err(Error::new(key.span(), message));
                }
            }
            comma(input)?;
        }
        Ok(Self {
            id: id.value(),
            kind,
            category,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ItemKind {
    Function,
    Module,
    Other,
}

/// Reads only the head of the item, so the item is never parsed and printed
/// again.
fn item_kind(item: &TokenStream) -> ItemKind {
    let mut tokens = item.clone().into_iter().peekable();
    while let Some(token) = tokens.next() {
        match token {
            // An attribute: `#`, then `[...]`.
            TokenTree::Punct(p) if p.as_char() == '#' => {
                tokens.next();
            }
            TokenTree::Ident(word) => match word.to_string().as_str() {
                "fn" => return ItemKind::Function,
                "mod" => return ItemKind::Module,
                "pub" => {
                    if let Some(TokenTree::Group(g)) = tokens.peek()
                        && g.delimiter() == Delimiter::Parenthesis
                    {
                        tokens.next();
                    }
                }
                "const" | "async" | "unsafe" | "safe" | "extern" | "default" => {}
                _ => return ItemKind::Other,
            },
            // The ABI in `extern "C" fn`.
            TokenTree::Literal(_) => {}
            // A visibility or item passed through a macro arrives in a group
            // without visible delimiters.
            TokenTree::Group(g) if g.delimiter() == Delimiter::None => {
                match item_kind(&g.stream()) {
                    ItemKind::Other => {}
                    found => return found,
                }
            }
            _ => return ItemKind::Other,
        }
    }
    ItemKind::Other
}

/// The item exactly as given, or a compile error followed by the item, so that
/// one mistake in a contract does not hide the function from the rest of the
/// crate.
fn unchanged_or_error(result: syn::Result<()>, item: TokenStream) -> TokenStream {
    match result {
        Ok(()) => item,
        Err(error) => {
            let mut out = error.into_compile_error();
            out.extend(item);
            out
        }
    }
}

/// The body of the `contract` attribute macro.
pub fn expand_contract(args: TokenStream, item: TokenStream) -> TokenStream {
    let result = syn::parse2::<Contract>(args).and_then(|_| match item_kind(&item) {
        ItemKind::Function | ItemKind::Module => Ok(()),
        ItemKind::Other => Err(Error::new(
            Span::call_site(),
            "a contract belongs on a function or a module",
        )),
    });
    unchanged_or_error(result, item)
}

/// The body of the `module_contract` macro. It expands to nothing.
pub fn expand_module_contract(args: TokenStream) -> TokenStream {
    let result = syn::parse2::<Contract>(args).map(drop);
    unchanged_or_error(result, TokenStream::new())
}

/// The body of the `verifies` attribute macro.
pub fn expand_verifies(args: TokenStream, item: TokenStream) -> TokenStream {
    let result = syn::parse2::<Verifies>(args).and_then(|_| match item_kind(&item) {
        ItemKind::Function => Ok(()),
        ItemKind::Module | ItemKind::Other => Err(Error::new(
            Span::call_site(),
            "`verifies` belongs on a test function",
        )),
    });
    unchanged_or_error(result, item)
}

#[cfg(test)]
mod tests {
    use super::*;

    const GOOD: &str = r#"id = "kit.focus.next", promise = "Focus stays in the list.",
        statement = "∀ s, valid s → valid (next s)", tier = T4"#;

    fn tokens(text: &str) -> TokenStream {
        text.parse().expect("tokens")
    }

    fn error(args: &str) -> String {
        syn::parse2::<Contract>(tokens(args))
            .expect_err(args)
            .into_iter()
            .map(|e| e.to_string())
            .collect::<Vec<_>>()
            .join("\n")
    }

    #[test]
    fn reads_every_field() {
        let contract: Contract = syn::parse2(tokens(GOOD)).expect("contract");
        assert_eq!(contract.id, "kit.focus.next");
        assert_eq!(contract.promise, "Focus stays in the list.");
        assert_eq!(contract.tier, Tier::T4);
        assert_eq!(
            contract.statement,
            StatementSource::Inline("∀ s, valid s → valid (next s)".into())
        );
    }

    #[test]
    fn errors_name_the_mistake() {
        for (from, to, expected) in [
            ("id = \"kit.focus.next\",", "", "no `id`"),
            ("tier = T4", "", "no `tier`"),
            ("tier = T4", "tier = T5", "`tier` must be"),
            ("tier = T4", "tier = \"T4\"", "`tier` must be"),
            ("tier = T4", "tier = T4, tier = T3", "given twice"),
            (
                "tier = T4",
                "tier = T4, owner = \"x\"",
                "unknown field `owner`",
            ),
            ("kit.focus.next", "Focus", "lowercase words"),
            ("list.", "list", "full stop"),
            ("∀ s, valid s → valid (next s)", " ", "statement is empty"),
            (
                "tier = T4",
                "tier = T4, statement_file = \"a.lean\"",
                "not both",
            ),
            ("statement =", "statement_file =", "relative path"),
            (
                "tier = T4",
                "tier = T4, definitions = \"../a.lean\"",
                "relative path",
            ),
            (
                "valid (next s)",
                "valid (next s) := by simp",
                "one proposition",
            ),
        ] {
            let args = GOOD.replace(from, to);
            // An absolute path for the last case.
            let args = args.replace("statement_file = \"∀", "statement_file = \"/∀");
            assert_ne!(args, GOOD);
            let message = error(&args);
            assert!(message.contains(expected), "{args}\n{message}");
        }
        assert_eq!(error("").lines().count(), 4, "all four fields are reported");
    }

    #[test]
    fn definitions_are_optional() {
        let args = format!("{GOOD}, definitions = \"specs/focus.lean\"");
        let contract: Contract = syn::parse2(tokens(&args)).expect("contract");
        assert_eq!(contract.definitions.as_deref(), Some("specs/focus.lean"));
        // Only a proof needs a statement in Lean.
        let args = GOOD.replace("T4", "T1").replace("valid (next s)", "a := b");
        assert!(syn::parse2::<Contract>(tokens(&args)).is_ok());
    }

    #[test]
    fn expansion_is_the_item_itself() {
        for item in [
            "fn f() {}",
            "/// Doc.\n#[inline] pub(crate) const unsafe extern \"C\" fn f(x: &'static str) -> u8 { 1 }",
            "async fn f<T: Copy>(&self, t: T) where T: Send {}",
            "pub mod m { fn f() {} }",
        ] {
            let item = tokens(item);
            let out = expand_contract(tokens(GOOD), item.clone());
            assert_eq!(out.to_string(), item.to_string());
        }
        assert!(expand_module_contract(tokens(GOOD)).is_empty());
    }

    #[test]
    fn other_items_are_rejected() {
        for item in [
            "struct S;",
            "const X: u8 = 1;",
            "impl S {}",
            "trait T {}",
            "pub static S: u8 = 0;",
            "let x = 1;",
        ] {
            let out = expand_contract(tokens(GOOD), tokens(item)).to_string();
            assert!(out.contains("belongs on a function or a module"), "{item}");
        }
    }

    #[test]
    fn verifies_marks() {
        let mark: Verifies = syn::parse2(tokens(
            r#""kit.focus.next", kind = conformance, category = round_trip"#,
        ))
        .expect("mark");
        assert_eq!(mark.kind, Some(TestKind::Conformance));
        assert_eq!(mark.category, Some(Category::RoundTrip));
        for bad in [
            "",
            "\"Kit\"",
            "\"a.b\", kind = magic",
            "\"a.b\", x = y",
            "\"a.b\" \"c.d\"",
        ] {
            assert!(syn::parse2::<Verifies>(tokens(bad)).is_err(), "{bad}");
        }
        let out = expand_verifies(tokens("\"a.b\""), tokens("mod m {}")).to_string();
        assert!(out.contains("belongs on a test function"));
    }
}
