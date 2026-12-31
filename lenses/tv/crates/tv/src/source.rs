//! Reads one Cargo target: its module tree, the pieces a code hash is made of,
//! its contracts and its tests.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use proc_macro2::{Delimiter, TokenStream, TokenTree};
use quote::ToTokens;
use syn::spanned::Spanned;
use syn::visit::{self, Visit};
use syn::{Attribute, Item, Meta};
use tv_contract_syntax::{Contract, Verifies};
use tv_ledger::hashing;
use tv_policy::{Category, ContentHash, Digest, TestKind};

use crate::tokens::{Include, Summary, last_segment, plain};
use crate::workspace::{Target, TargetKind};

/// A piece of source that a code hash can include: an item with everything
/// inside it.
pub struct Piece {
    /// Such as `fn kit::focus::next`.
    pub label: String,
    /// The path of the module that holds it.
    pub module: Vec<String>,
    /// Mentioning any of these names may use this piece.
    pub names: Vec<String>,
    pub summary: Summary,
    pub file: PathBuf,
    /// The attributes of a module, which hold for everything inside it.
    pub header: bool,
    /// For code that only Kani compiles: its text, laid out in a standard way.
    pub kani: Option<String>,
}

/// What a contract is attached to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Subject {
    /// The piece with this index holds the function.
    Piece(usize),
    /// Everything in this module.
    Module(Vec<String>),
}

pub struct FoundContract {
    pub contract: Contract,
    /// The path of the item, such as `kit::focus::next`.
    pub item: String,
    pub subject: Subject,
    pub file: PathBuf,
    pub line: usize,
}

pub struct FoundTest {
    /// The name the test harness prints.
    pub name: String,
    pub kind: TestKind,
    pub links: Vec<Verifies>,
    pub hash: ContentHash,
}

/// A Kani harness: a claim about the code, written as code.
pub struct FoundHarness {
    /// The name Kani prints.
    pub name: String,
    /// The specifications it checks.
    pub specs: Vec<String>,
    pub category: Option<Category>,
    /// The piece with this index holds it.
    pub piece: usize,
    pub hash: ContentHash,
}

/// Everything found in one target.
#[derive(Default)]
pub struct Source {
    pub pieces: Vec<Piece>,
    pub contracts: Vec<FoundContract>,
    pub tests: Vec<FoundTest>,
    pub harnesses: Vec<FoundHarness>,
    /// Anything that could hide a contract or a dependency from the scanner.
    pub problems: Vec<String>,
    files: Vec<Digest>,
}

impl Source {
    pub fn read(target: &Target) -> Result<Self> {
        let mut reader = Reader {
            source: Self::default(),
            crate_name: target.crate_name(),
            product: target.is_product(),
            kind: match target.kind {
                TargetKind::Test | TargetKind::Bench => TestKind::Integration,
                _ => TestKind::Unit,
            },
            path: Vec::new(),
            modules: 0,
            test_depth: 0,
            kani_depth: 0,
            file: PathBuf::new(),
            directory: PathBuf::new(),
            holder: None,
            marks_seen: 0,
            marks_read: 0,
        };
        let directory = target
            .source
            .parent()
            .context("a source file has no directory")?;
        reader.file(&target.source, directory)?;
        if reader.marks_seen != reader.marks_read {
            reader.source.problems.push(format!(
                "{}: a contract is attached to something that is not a function or module",
                target.source.display()
            ));
        }
        Ok(reader.source)
    }

    /// One hash for all files of the target, for tests that cannot be located.
    pub fn files_hash(&self) -> ContentHash {
        let files: Vec<String> = self.files.iter().map(ToString::to_string).collect();
        let files: Vec<&str> = files.iter().map(String::as_str).collect();
        ContentHash(hashing::fields_digest(&files))
    }
}

struct Reader {
    source: Source,
    crate_name: String,
    product: bool,
    kind: TestKind,
    /// Modules, then the items around the current one.
    path: Vec<String>,
    /// How much of `path` is modules.
    modules: usize,
    /// Above zero inside `#[cfg(test)]`.
    test_depth: usize,
    /// Above zero inside `#[cfg(kani)]`.
    kani_depth: usize,
    file: PathBuf,
    /// Where the files of child modules are.
    directory: PathBuf,
    /// The impl or trait around the current function.
    holder: Option<usize>,
    /// Marks met anywhere, and marks understood. They must agree.
    marks_seen: usize,
    marks_read: usize,
}

/// Whether the attributes hold `#[cfg(condition)]`.
fn is_only_for(condition: &str, attributes: &[Attribute]) -> bool {
    attributes.iter().any(|a| match &a.meta {
        Meta::List(list) => {
            list.path.is_ident("cfg") && list.tokens.to_string().trim() == condition
        }
        _ => false,
    })
}

fn segment(attribute: &Attribute) -> String {
    attribute
        .path()
        .segments
        .last()
        .map(|s| plain(&s.ident))
        .unwrap_or_default()
}

/// `#[kani::proof]` and `#[kani::proof_for_contract(...)]`.
fn is_harness_attribute(attribute: &Attribute) -> bool {
    let path: Vec<String> = attribute
        .path()
        .segments
        .iter()
        .map(|s| plain(&s.ident))
        .collect();
    matches!(path.as_slice(), [krate, name] if krate == "kani" && name.starts_with("proof"))
}

/// The text of a piece as a person signs it: comments are gone, and the layout
/// does not depend on how the source was typed.
fn standard_text(tokens: &TokenStream) -> String {
    match syn::parse2::<syn::File>(tokens.clone()) {
        Ok(file) => prettyplease::unparse(&file),
        Err(_) => tokens.to_string(),
    }
}

fn is_test_attribute(name: &str) -> bool {
    matches!(
        name,
        "test" | "rstest" | "test_case" | "property_test" | "quickcheck"
    )
}

const BUILT_IN_TYPES: &[&str] = &[
    "bool", "char", "f32", "f64", "i8", "i16", "i32", "i64", "i128", "isize", "str", "u8", "u16",
    "u32", "u64", "u128", "usize",
];

/// Tokens as short text: a space only between two words.
fn compact(tokens: TokenStream) -> String {
    fn write(tokens: TokenStream, out: &mut String) {
        for token in tokens {
            let text = match &token {
                TokenTree::Group(group) => {
                    let (open, close) = match group.delimiter() {
                        Delimiter::Parenthesis => ("(", ")"),
                        Delimiter::Brace => ("{", "}"),
                        Delimiter::Bracket => ("[", "]"),
                        Delimiter::None => ("", ""),
                    };
                    out.push_str(open);
                    write(group.stream(), out);
                    out.push_str(close);
                    continue;
                }
                other => other.to_string(),
            };
            let word = |c: char| c.is_alphanumeric() || c == '_';
            if out.ends_with(word) && text.starts_with(word) {
                out.push(' ');
            }
            out.push_str(&text);
        }
    }
    let mut out = String::new();
    write(tokens, &mut out);
    out
}

/// The names that items inside a macro definition or call may be given.
fn defined_names(tokens: TokenStream, names: &mut Vec<String>) {
    let mut after_keyword = false;
    for token in tokens {
        match token {
            TokenTree::Ident(ident) => {
                let name = plain(&ident);
                if after_keyword {
                    names.push(name.clone());
                }
                after_keyword = matches!(
                    name.as_str(),
                    "fn" | "struct"
                        | "enum"
                        | "union"
                        | "trait"
                        | "type"
                        | "const"
                        | "static"
                        | "mod"
                ) || (after_keyword
                    && matches!(name.as_str(), "mut" | "unsafe" | "async"));
            }
            TokenTree::Group(group) => {
                after_keyword = false;
                defined_names(group.stream(), names);
            }
            TokenTree::Punct(_) | TokenTree::Literal(_) => after_keyword = false,
        }
    }
}

impl Reader {
    fn path_of(&self, last: Option<&str>) -> String {
        std::iter::once(self.crate_name.as_str())
            .chain(self.path.iter().map(String::as_str))
            .chain(last)
            .collect::<Vec<_>>()
            .join("::")
    }

    fn problem(&mut self, line: usize, message: &str) {
        let place = format!("{}:{line}", self.file.display());
        self.source.problems.push(format!("{place}: {message}"));
    }

    fn file(&mut self, file: &Path, directory: &Path) -> Result<()> {
        let bytes =
            std::fs::read(file).with_context(|| format!("cannot read {}", file.display()))?;
        self.source.files.push(hashing::digest(&bytes));
        let text =
            String::from_utf8(bytes).with_context(|| format!("{} is not UTF-8", file.display()))?;
        let parsed = syn::parse_file(&text).map_err(|error| {
            let start = error.span().start();
            anyhow::anyhow!("{}:{}: {error}", file.display(), start.line)
        })?;
        let outer_file = std::mem::replace(&mut self.file, file.to_owned());
        let outer_directory = std::mem::replace(&mut self.directory, directory.to_owned());

        // Attributes such as `#![no_std]` hold for everything in the file.
        let mut header = TokenStream::new();
        for attribute in &parsed.attrs {
            self.visit_attribute(attribute);
            attribute.to_tokens(&mut header);
        }
        self.module_header(header);
        for item in &parsed.items {
            self.visit_item(item);
        }
        self.file = outer_file;
        self.directory = outer_directory;
        Ok(())
    }

    /// The attributes of the current module. Any use of the module's name, or
    /// of anything in the crate if this is its root, depends on them.
    fn module_header(&mut self, attributes: TokenStream) {
        let name = self.path.last().cloned().unwrap_or_default();
        if !attributes.is_empty() {
            let label = format!("mod {}", self.path_of(None));
            if let Some(index) = self.piece(label, vec![name], attributes) {
                self.source.pieces[index].header = true;
            }
        }
    }

    /// Adds a piece, unless this is test code, and returns its index.
    fn piece(&mut self, label: String, names: Vec<String>, tokens: TokenStream) -> Option<usize> {
        if !self.product || self.test_depth > 0 {
            return None;
        }
        let kani = (self.kani_depth > 0).then(|| standard_text(&tokens));
        self.source.pieces.push(Piece {
            label,
            module: self.path[..self.modules].to_vec(),
            names,
            summary: Summary::of(tokens),
            file: self.file.clone(),
            header: false,
            kani,
        });
        Some(self.source.pieces.len() - 1)
    }

    fn contracts(&mut self, attributes: &[Attribute], item: &str, subject: Option<&Subject>) {
        for attribute in attributes.iter().filter(|a| segment(a) == "contract") {
            self.marks_read += 1;
            let line = attribute.span().start().line;
            match attribute.parse_args::<Contract>() {
                Ok(contract) => self.contract(contract, item, subject, line),
                Err(error) => self.problem(line, &format!("the contract is not valid: {error}")),
            }
        }
    }

    fn contract(&mut self, contract: Contract, item: &str, subject: Option<&Subject>, line: usize) {
        let Some(subject) = subject.filter(|_| self.product && self.test_depth == 0) else {
            let message = format!("{} is a contract on test code", contract.id);
            return self.problem(line, &message);
        };
        self.source.contracts.push(FoundContract {
            contract,
            item: item.to_owned(),
            subject: subject.clone(),
            file: self.file.clone(),
            line,
        });
    }

    /// Everything a function can be: a piece, the holder of contracts, a test.
    fn function(
        &mut self,
        attributes: &[Attribute],
        name: &str,
        tokens: TokenStream,
        subject: Option<usize>,
    ) {
        let item = self.path_of(Some(name));
        self.contracts(attributes, &item, subject.map(Subject::Piece).as_ref());

        let line = tokens.span().start().line;
        let is_test = attributes.iter().any(|a| is_test_attribute(&segment(a)));
        let is_harness = attributes.iter().any(is_harness_attribute);
        let mut links = Vec::new();
        for attribute in attributes.iter().filter(|a| segment(a) == "verifies") {
            match attribute.parse_args::<Verifies>() {
                Ok(link) if is_test || is_harness => links.push(link),
                Ok(_) => self.problem(
                    line,
                    &format!("{item} has `verifies` but is not a test or a harness"),
                ),
                Err(error) => self.problem(line, &format!("`verifies` is not valid: {error}")),
            }
        }
        if is_harness {
            let Some(piece) = subject else {
                return self.problem(line, &format!("{item} is a harness on test code"));
            };
            // Also outside `#[cfg(kani)]`, what a harness says is a claim.
            self.source.pieces[piece]
                .kani
                .get_or_insert_with(|| standard_text(&tokens));
            let name = self.path.iter().map(String::as_str).chain([name]);
            self.source.harnesses.push(FoundHarness {
                name: name.collect::<Vec<_>>().join("::"),
                category: links.iter().find_map(|l| l.category),
                specs: links.into_iter().map(|l| l.id).collect(),
                piece,
                hash: ContentHash(Summary::of(tokens).digest()),
            });
            return;
        }
        if is_test {
            let property = attributes
                .iter()
                .any(|a| matches!(segment(a).as_str(), "property_test" | "quickcheck"));
            self.test(name, links, tokens, property);
        }
    }

    fn test(&mut self, name: &str, links: Vec<Verifies>, tokens: TokenStream, property: bool) {
        let kind = links.iter().find_map(|l| l.kind).unwrap_or(if property {
            TestKind::Property
        } else {
            self.kind
        });
        let name = self.path.iter().map(String::as_str).chain([name]);
        self.source.tests.push(FoundTest {
            name: name.collect::<Vec<_>>().join("::"),
            kind,
            links,
            hash: ContentHash(Summary::of(tokens).digest()),
        });
    }

    fn module(&mut self, module: &syn::ItemMod) {
        let name = plain(&module.ident);
        let item = self.path_of(Some(&name));
        let mut subject = self.path[..self.modules].to_vec();
        subject.push(name.clone());
        self.contracts(&module.attrs, &item, Some(&Subject::Module(subject)));

        let depth = usize::from(is_only_for("test", &module.attrs));
        let kani_depth = usize::from(is_only_for("kani", &module.attrs));
        self.test_depth += depth;
        self.kani_depth += kani_depth;
        self.path.push(name.clone());
        let outer_modules = std::mem::replace(&mut self.modules, self.path.len());
        let mut header = TokenStream::new();
        for attribute in &module.attrs {
            self.visit_attribute(attribute);
            attribute.to_tokens(&mut header);
        }
        self.module_header(header);

        let explicit = module.attrs.iter().find_map(|a| match &a.meta {
            Meta::NameValue(pair) if pair.path.is_ident("path") => match &pair.value {
                syn::Expr::Lit(syn::ExprLit {
                    lit: syn::Lit::Str(path),
                    ..
                }) => Some(path.value()),
                _ => None,
            },
            _ => None,
        });
        if let Some((_, items)) = &module.content {
            let inner = self.directory.join(explicit.as_deref().unwrap_or(&name));
            let outer = std::mem::replace(&mut self.directory, inner);
            for item in items {
                self.visit_item(item);
            }
            self.directory = outer;
        } else {
            self.module_file(module, &name, explicit);
        }
        self.modules = outer_modules;
        self.path.pop();
        self.test_depth -= depth;
        self.kani_depth -= kani_depth;
    }

    fn module_file(&mut self, module: &syn::ItemMod, name: &str, explicit: Option<String>) {
        let line = module.span().start().line;
        let found = match explicit {
            // An explicit path starts at the current file, and its children sit
            // beside it.
            Some(path) => {
                let base = self.file.parent().unwrap_or(Path::new(""));
                let file = base.join(path);
                let directory = file.parent().unwrap_or(Path::new("")).to_owned();
                Some((file, directory))
            }
            None => {
                let inside = self.directory.join(name);
                [
                    self.directory.join(format!("{name}.rs")),
                    inside.join("mod.rs"),
                ]
                .into_iter()
                .find(|file| file.is_file())
                .map(|file| (file, inside))
            }
        };
        let result = match found {
            Some((file, directory)) => self.file(&file, &directory),
            None => Err(anyhow::anyhow!("no file for `mod {name}`")),
        };
        if let Err(error) = result {
            self.problem(line, &format!("{error:#}"));
        }
    }

    fn implementation(&mut self, item: &syn::ItemImpl) {
        let mut header = TokenStream::new();
        item.generics.to_tokens(&mut header);
        item.generics.where_clause.to_tokens(&mut header);
        let mut path = TokenStream::new();
        if let Some((bang, of, _)) = &item.trait_ {
            bang.to_tokens(&mut path);
            of.to_tokens(&mut path);
        }
        path.to_tokens(&mut header);
        item.self_ty.to_tokens(&mut header);

        // The impl may be used by naming its type, its trait or one of its
        // functions, or silently through a value of its type. Its own type
        // parameters say nothing. Nor do built-in types: an impl for one needs
        // a local trait, which cannot be used silently.
        let mut names = Summary::of(header).names;
        names.retain(|name| !BUILT_IN_TYPES.contains(&name.as_str()));
        for parameter in item.generics.type_params() {
            names.remove(&plain(&parameter.ident));
        }
        let mut names: Vec<String> = names.into_iter().collect();
        names.extend(item.items.iter().filter_map(|member| match member {
            syn::ImplItem::Fn(f) => Some(plain(&f.sig.ident)),
            syn::ImplItem::Const(c) => Some(plain(&c.ident)),
            syn::ImplItem::Type(t) => Some(plain(&t.ident)),
            _ => None,
        }));
        if names.is_empty() {
            names = Summary::of(item.to_token_stream())
                .names
                .into_iter()
                .collect();
        }
        let this = compact(item.self_ty.to_token_stream());
        let segment = if path.is_empty() {
            format!("<{this}>")
        } else {
            format!("<{this} as {}>", compact(path))
        };
        let label = format!("impl {}", self.path_of(Some(&segment)));
        let index = self.piece(label, names, item.to_token_stream());
        self.inside(segment, index, |reader| {
            visit::visit_item_impl(reader, item)
        });
    }

    /// Visits what is inside an item, with the item's name on the path.
    fn inside(&mut self, name: String, holder: Option<usize>, visit: impl FnOnce(&mut Self)) {
        self.path.push(name);
        let outer = std::mem::replace(&mut self.holder, holder);
        visit(self);
        self.holder = outer;
        self.path.pop();
    }

    /// `use a::b as c`: mentioning `c` uses `b`.
    fn renames(&mut self, tree: &syn::UseTree, tokens: &TokenStream) {
        match tree {
            syn::UseTree::Path(path) => self.renames(&path.tree, tokens),
            syn::UseTree::Group(group) => {
                for tree in &group.items {
                    self.renames(tree, tokens);
                }
            }
            syn::UseTree::Rename(rename) => {
                let original = plain(&rename.ident);
                if matches!(
                    original.as_str(),
                    "contract" | "verifies" | "module_contract"
                ) {
                    let line = rename.span().start().line;
                    self.problem(line, &format!("`{original}` must not be renamed"));
                }
                let name = plain(&rename.rename);
                if name != "_" {
                    let label = format!("use {}", self.path_of(Some(&name)));
                    self.piece(label, vec![name], tokens.clone());
                }
            }
            syn::UseTree::Name(_) | syn::UseTree::Glob(_) => {}
        }
    }

    fn macro_call(&mut self, call: &syn::Macro) {
        let name = call.path.segments.last().map(|s| plain(&s.ident));
        if name.as_deref() == Some("module_contract") {
            self.marks_read += 1;
            let line = call.span().start().line;
            let item = self.path_of(None);
            let subject = Subject::Module(self.path[..self.modules].to_vec());
            match call.parse_body::<Contract>() {
                Ok(contract) if self.path.len() == self.modules => {
                    self.contract(contract, &item, Some(&subject), line);
                }
                Ok(_) => self.problem(line, "`module_contract!` belongs directly in a module"),
                Err(error) => self.problem(line, &format!("the contract is not valid: {error}")),
            }
            return;
        }
        let property = matches!(name.as_deref(), Some("proptest" | "quickcheck"));
        self.macro_tokens(call.tokens.clone(), property);
    }

    /// Finds test functions among the arguments of a macro call, such as
    /// `proptest!`, and refuses contracts there.
    fn macro_tokens(&mut self, tokens: TokenStream, property: bool) {
        let tokens: Vec<TokenTree> = tokens.into_iter().collect();
        let mut attributes: Vec<TokenStream> = Vec::new();
        for (index, token) in tokens.iter().enumerate() {
            match token {
                TokenTree::Punct(p) if p.as_char() == '#' => {}
                TokenTree::Group(group) => {
                    let after_hash = index > 0
                        && matches!(&tokens[index - 1], TokenTree::Punct(p) if p.as_char() == '#');
                    if after_hash && group.delimiter() == Delimiter::Bracket {
                        attributes.push(group.stream());
                    } else {
                        self.macro_tokens(group.stream(), property);
                    }
                }
                TokenTree::Ident(word) if word == "fn" => {
                    let name = match tokens.get(index + 1) {
                        Some(TokenTree::Ident(name)) => plain(name),
                        _ => continue,
                    };
                    self.macro_function(&name, &attributes, &tokens[index..], property);
                    attributes.clear();
                }
                TokenTree::Ident(word) => {
                    if word == "module_contract" {
                        self.problem(word.span().start().line, "a contract is hidden in a macro");
                    }
                }
                _ => attributes.clear(),
            }
        }
    }

    fn macro_function(
        &mut self,
        name: &str,
        attributes: &[TokenStream],
        rest: &[TokenTree],
        property: bool,
    ) {
        let line = rest.first().map_or(0, |t| t.span().start().line);
        let names: Vec<_> = attributes.iter().filter_map(last_segment).collect();
        if names.iter().any(|n| n == "contract") {
            self.problem(
                line,
                &format!("the contract on `{name}` is hidden in a macro"),
            );
        }
        let is_test = names.iter().any(|n| is_test_attribute(n));
        let mut links = Vec::new();
        for attribute in attributes {
            if last_segment(attribute).as_deref() != Some("verifies") {
                continue;
            }
            let arguments = attribute.clone().into_iter().find_map(|t| match t {
                TokenTree::Group(group) => Some(group.stream()),
                _ => None,
            });
            match syn::parse2::<Verifies>(arguments.unwrap_or_default()) {
                Ok(link) if is_test => links.push(link),
                Ok(_) => self.problem(line, &format!("`{name}` has `verifies` but is no test")),
                Err(error) => self.problem(line, &format!("`verifies` is not valid: {error}")),
            }
        }
        if is_test {
            // The function ends with its body, the first block after its name.
            let end = rest
                .iter()
                .position(|t| matches!(t, TokenTree::Group(g) if g.delimiter() == Delimiter::Brace))
                .map_or(rest.len(), |i| i + 1);
            let tokens = rest[..end].iter().cloned().collect();
            self.test(name, links, tokens, property);
        }
    }
}

impl<'ast> Visit<'ast> for Reader {
    fn visit_attribute(&mut self, attribute: &'ast Attribute) {
        match segment(attribute).as_str() {
            "contract" => self.marks_seen += 1,
            "cfg_attr" => {
                let text = attribute.to_token_stream();
                let names = Summary::of(text).names;
                let line = attribute.span().start().line;
                if names.contains("contract") || names.contains("verifies") {
                    self.problem(line, "a contract must not depend on `cfg_attr`");
                }
                if names.contains("path") {
                    self.problem(line, "the scanner cannot follow a conditional `path`");
                }
            }
            _ => {}
        }
    }

    fn visit_macro(&mut self, call: &'ast syn::Macro) {
        if call
            .path
            .segments
            .last()
            .is_some_and(|s| s.ident == "module_contract")
        {
            self.marks_seen += 1;
        }
        self.macro_call(call);
    }

    fn visit_item(&mut self, item: &'ast Item) {
        let attributes: &[Attribute] = match item {
            Item::Const(i) => &i.attrs,
            Item::Enum(i) => &i.attrs,
            Item::Fn(i) => &i.attrs,
            Item::ForeignMod(i) => &i.attrs,
            Item::Impl(i) => &i.attrs,
            Item::Macro(i) => &i.attrs,
            Item::Mod(i) => return self.module(i),
            Item::Static(i) => &i.attrs,
            Item::Struct(i) => &i.attrs,
            Item::Trait(i) => &i.attrs,
            Item::Type(i) => &i.attrs,
            Item::Union(i) => &i.attrs,
            Item::Use(i) => &i.attrs,
            _ => &[],
        };
        let depth = usize::from(is_only_for("test", attributes));
        let kani_depth = usize::from(is_only_for("kani", attributes));
        self.test_depth += depth;
        self.kani_depth += kani_depth;
        self.visit_product_item(item);
        self.test_depth -= depth;
        self.kani_depth -= kani_depth;
    }

    fn visit_impl_item_fn(&mut self, function: &'ast syn::ImplItemFn) {
        let name = plain(&function.sig.ident);
        let holder = self.holder;
        self.function(&function.attrs, &name, function.to_token_stream(), holder);
        self.inside(name, None, |reader| {
            visit::visit_impl_item_fn(reader, function)
        });
    }

    fn visit_trait_item_fn(&mut self, function: &'ast syn::TraitItemFn) {
        let name = plain(&function.sig.ident);
        let holder = self.holder;
        self.function(&function.attrs, &name, function.to_token_stream(), holder);
        self.inside(name, None, |reader| {
            visit::visit_trait_item_fn(reader, function)
        });
    }
}

impl Reader {
    fn visit_product_item(&mut self, item: &Item) {
        let tokens = item.to_token_stream();
        let mut simple = |kind: &str, ident: &proc_macro2::Ident, more: Vec<String>| {
            let name = plain(ident);
            let label = format!("{kind} {}", self.path_of(Some(&name)));
            let names = std::iter::once(name)
                .chain(more)
                .filter(|n| n != "_")
                .collect();
            self.piece(label, names, tokens.clone())
        };
        match item {
            Item::Fn(function) => {
                // `#[proc_macro_derive(Name)]` makes the function known by
                // another name.
                let derives = function
                    .attrs
                    .iter()
                    .filter(|a| segment(a) == "proc_macro_derive")
                    .flat_map(|a| Summary::of(a.to_token_stream()).names)
                    .collect();
                let index = simple("fn", &function.sig.ident, derives);
                let name = plain(&function.sig.ident);
                self.function(&function.attrs, &name, tokens, index);
                self.inside(name, None, |reader| visit::visit_item_fn(reader, function));
            }
            Item::Impl(item) => self.implementation(item),
            Item::Trait(item) => {
                let members = item.items.iter().filter_map(|member| match member {
                    syn::TraitItem::Fn(f) => Some(plain(&f.sig.ident)),
                    _ => None,
                });
                let index = simple("trait", &item.ident, members.collect());
                let name = plain(&item.ident);
                self.inside(name, index, |reader| visit::visit_item_trait(reader, item));
            }
            Item::Use(item) => self.renames(&item.tree, &tokens),
            Item::Macro(item) => {
                let mut names = Vec::new();
                let label = match &item.ident {
                    Some(ident) => {
                        defined_names(item.mac.tokens.clone(), &mut names);
                        names.push(plain(ident));
                        format!("macro {}", self.path_of(Some(&plain(ident))))
                    }
                    // A call may define anything it mentions.
                    None => {
                        names.extend(Summary::of(tokens.clone()).names);
                        let name = compact(item.mac.path.to_token_stream());
                        format!("call {}", self.path_of(Some(&name)))
                    }
                };
                let is_contract = item
                    .mac
                    .path
                    .segments
                    .last()
                    .is_some_and(|s| s.ident == "module_contract");
                if !is_contract
                    && let Some(index) = self.piece(label, names, tokens)
                    && let Some(ident) = &item.ident
                {
                    // A macro that defines a fixed name does so where it is
                    // called, so using the name must reach the calls too.
                    self.source.pieces[index].summary.names.insert(plain(ident));
                }
                visit::visit_item_macro(self, item);
            }
            Item::Struct(i) => drop(simple("struct", &i.ident, vec![])),
            Item::Union(i) => drop(simple("union", &i.ident, vec![])),
            Item::Type(i) => drop(simple("type", &i.ident, vec![])),
            Item::Const(i) => drop(simple("const", &i.ident, vec![])),
            Item::Static(i) => drop(simple("static", &i.ident, vec![])),
            Item::TraitAlias(i) => drop(simple("trait", &i.ident, vec![])),
            Item::Enum(i) => {
                let variants = i.variants.iter().map(|v| plain(&v.ident)).collect();
                simple("enum", &i.ident, variants);
            }
            Item::ExternCrate(_) | Item::Mod(_) => {}
            // `extern` blocks, and syntax that syn does not know.
            _ => {
                let names = Summary::of(tokens.clone()).names.into_iter().collect();
                let label = format!("item {}", self.path_of(None));
                self.piece(label, names, tokens);
            }
        }
        // Nested items in constants and types, attributes, and macro calls.
        if !matches!(
            item,
            Item::Fn(_) | Item::Impl(_) | Item::Trait(_) | Item::Macro(_) | Item::Mod(_)
        ) {
            visit::visit_item(self, item);
        }
    }
}

/// Reads a file that a piece includes at compile time.
pub fn read_include(piece: &Piece, include: &Include) -> Result<(String, Vec<u8>, bool)> {
    let (path, is_source) = match include {
        Include::Source(path) => (path, true),
        Include::Data(path) => (path, false),
        Include::Unknown(call) => anyhow::bail!(
            "{} includes a file that the scanner cannot follow: {call}",
            piece.label
        ),
    };
    let file = piece.file.parent().unwrap_or(Path::new("")).join(path);
    let bytes = std::fs::read(&file).with_context(|| format!("cannot read {}", file.display()))?;
    Ok((path.clone(), bytes, is_source))
}
