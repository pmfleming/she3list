//! The attribute in every position it is meant for.

use tv_contract::{contract, module_contract, verifies};

struct Counter(u8);

impl Counter {
    #[contract(
        id = "test.counter.add",
        promise = "Adding never wraps.",
        statement = "∀ c n, c ≤ add c n",
        tier = T1
    )]
    const fn add(&self, n: u8) -> Self {
        Self(self.0.saturating_add(n))
    }
}

#[contract(
    id = "test.identity",
    promise = "The result is the argument.",
    statement = r#"
        ∀ (α : Type) (x : α), identity x = x
    "#,
    tier = T4,
)]
#[contract(
    id = "test.identity_borrow",
    promise = "A borrow passes through.",
    statement_file = "specs/identity.lean",
    tier = D
)]
fn identity<T: ?Sized>(x: &T) -> &T {
    x
}

#[contract(id = "test.inline", promise = "It holds one.", statement = "one = 1", tier = T0)]
mod inline {
    super::module_contract! {
        id = "test.inside", promise = "It holds one.", statement = "one = 1", tier = T2
    }
    pub const ONE: u8 = 1;
}

#[contract(id = "test.later", promise = "It waits.", statement = "True", tier = T1)]
async fn later() {}

#[verifies("test.counter.add")]
#[test]
fn contracts_change_nothing() {
    const SUM: Counter = Counter(250).add(10);
    assert_eq!(SUM.0, 255);
    assert_eq!(identity("x"), "x");
    assert_eq!(inline::ONE, 1);
    assert_eq!(std::mem::size_of_val(&later()), 1);
}
