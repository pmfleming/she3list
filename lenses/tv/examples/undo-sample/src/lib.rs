//! An undo stack.

use tv_contract::contract;

/// Takes the newest revision off the stack, or returns `current` if there is none.
#[contract(
    id = "undo.newest_first",
    promise = "Undo returns the newest revision and removes only that one.",
    statement = r#"
        ∀ (stack : alloc.vec.Vec Std.U32) (current : Std.U32),
          ∃ rest, step_back stack current = .ok (newest_or stack current, rest) ∧
            rest.val = without_newest stack
    "#,
    definitions = "specs/undo.lean",
    tier = T4,
)]
pub fn step_back(stack: &mut Vec<u32>, current: u32) -> u32 {
    match stack.pop() {
        Some(revision) => revision,
        None => current,
    }
}
