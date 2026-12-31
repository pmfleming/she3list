//! Specifications that live on the code.
//!
//! ```
//! use tv_contract::contract;
//!
//! #[contract(
//!     id = "kit.focus.next",
//!     promise = "Moving focus forward never leaves the list.",
//!     statement = "∀ (len i : Nat), i < len → next len i < len",
//!     tier = T4,
//! )]
//! pub fn next(len: usize, i: usize) -> usize {
//!     if i + 1 < len { i + 1 } else { i }
//! }
//! assert_eq!(next(3, 2), 2);
//! ```
//!
//! The macros check their fields and return the item token for token. They add
//! nothing to the compiled program, and nothing to what Charon translates.
//!
//! A mistake is a compile error:
//!
//! ```compile_fail
//! #[tv_contract::contract(id = "kit.focus.next", tier = T9)]
//! fn next() {}
//! ```
//!
//! ```compile_fail
//! #[tv_contract::contract(id = "a.b", promise = "P.", statement = "s", tier = T1)]
//! struct NotAFunction;
//! ```
#![forbid(unsafe_code)]

mod overflow;

use proc_macro::TokenStream;

/// States what a function or an inline module promises.
///
/// - `id`: a stable identifier, such as `"kit.focus.next"`.
/// - `promise`: one plain sentence.
/// - `statement`: the formal statement; or `statement_file`: a file below the
///   crate's directory that holds it.
/// - `tier`: `T0` baseline, `T1` tested, `T2` model-tested, `T3`
///   bounded-checked, `T4` proved, or `D` design.
/// - `definitions`, optional: a Lean file below the crate's directory with
///   definitions that the statement uses.
///
/// At T4 the statement is one Lean proposition about the function as Charon and
/// Aeneas translate it.
///
/// Stable Rust does not allow attribute macros on `mod name;`. For a module in
/// its own file, use [`module_contract!`] inside that file.
#[proc_macro_attribute]
pub fn contract(args: TokenStream, item: TokenStream) -> TokenStream {
    tv_contract_syntax::expand_contract(args.into(), item.into()).into()
}

/// States what the module that contains it promises. Takes the same fields as
/// [`macro@contract`] and expands to nothing.
///
/// ```
/// mod focus {
///     tv_contract::module_contract! {
///         id = "kit.focus",
///         promise = "Focus is always on an item that exists.",
///         statement = "∀ s, valid s",
///         tier = T1,
///     }
/// }
/// ```
#[proc_macro]
pub fn module_contract(args: TokenStream) -> TokenStream {
    tv_contract_syntax::expand_module_contract(args.into()).into()
}

/// Links a test to the specification it supports.
///
/// ```text
/// #[verifies("kit.focus.next", kind = conformance, category = invariant)]
/// #[test]
/// fn agrees_with_the_model() {}
/// ```
///
/// `kind` and `category` are optional; the check runner derives them otherwise.
#[proc_macro_attribute]
pub fn verifies(args: TokenStream, item: TokenStream) -> TokenStream {
    tv_contract_syntax::expand_verifies(args.into(), item.into()).into()
}

/// Refuses to compile the crate that contains it unless overflow checks are on.
/// Takes nothing and expands to nothing.
///
/// A proof is about code that stops at an overflow. Only the root of a workspace
/// can set `overflow-checks`, so a proved crate cannot rely on its own manifest:
/// this asks the compiler that is compiling it.
///
/// ```
/// tv_contract::require_overflow_checks!();
/// # fn main() {}
/// ```
///
/// It reads the command line of the compiler. `rustdoc` and editors expand
/// macros too, but produce no program, so there it accepts everything.
#[proc_macro]
pub fn require_overflow_checks(input: TokenStream) -> TokenStream {
    let problem = if input.is_empty() {
        overflow::problem(std::env::args_os())
    } else {
        Some("`require_overflow_checks!` takes no arguments")
    };
    match problem {
        None => TokenStream::new(),
        Some(message) => format!("::core::compile_error!({message:?});")
            .parse()
            .unwrap_or_default(),
    }
}

/// The attribute in every position it is meant for. This is a documentation test
/// because the scanner reads test files, and would take the samples for real
/// contracts.
///
/// ```
/// use tv_contract::{contract, module_contract, verifies};
///
/// struct Counter(u8);
///
/// impl Counter {
///     #[contract(
///         id = "test.counter.add",
///         promise = "Adding never wraps.",
///         statement = "∀ c n, c ≤ add c n",
///         tier = T1
///     )]
///     const fn add(&self, n: u8) -> Self {
///         Self(self.0.saturating_add(n))
///     }
/// }
///
/// #[contract(
///     id = "test.identity",
///     promise = "The result is the argument.",
///     statement = r#"
///         ∀ (α : Type) (x : α), identity x = x
///     "#,
///     tier = T4,
/// )]
/// #[contract(
///     id = "test.identity_borrow",
///     promise = "A borrow passes through.",
///     statement_file = "specs/identity.lean",
///     tier = D
/// )]
/// fn identity<T: ?Sized>(x: &T) -> &T {
///     x
/// }
///
/// #[contract(id = "test.inline", promise = "It holds one.", statement = "one = 1", tier = T0)]
/// mod inline {
///     super::module_contract! {
///         id = "test.inside", promise = "It holds one.", statement = "one = 1", tier = T2
///     }
///     pub const ONE: u8 = 1;
/// }
///
/// #[contract(id = "test.later", promise = "It waits.", statement = "True", tier = T1)]
/// async fn later() {}
///
/// #[verifies("test.counter.add")]
/// fn main() {
///     const SUM: Counter = Counter(250).add(10);
///     assert_eq!(SUM.0, 255);
///     assert_eq!(identity("x"), "x");
///     assert_eq!(inline::ONE, 1);
///     assert_eq!(std::mem::size_of_val(&later()), 1);
/// }
/// ```
#[cfg(doctest)]
#[allow(dead_code)]
struct EveryPosition;
