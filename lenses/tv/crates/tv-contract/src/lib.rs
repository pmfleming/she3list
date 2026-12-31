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

use proc_macro::TokenStream;

/// States what a function or an inline module promises.
///
/// - `id`: a stable identifier, such as `"kit.focus.next"`.
/// - `promise`: one plain sentence.
/// - `statement`: the formal statement; or `statement_file`: a file below the
///   crate's directory that holds it.
/// - `tier`: `T0` baseline, `T1` tested, `T2` model-tested, `T3`
///   bounded-checked, `T4` proved, or `D` design.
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
