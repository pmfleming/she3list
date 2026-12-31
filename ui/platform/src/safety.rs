//! Taking the keyboard is a decision, not a default.
//!
//! A panel that grabs the keyboard on a desktop somebody is working on swallows
//! what they type. So a window that wants the keyboard needs a
//! [`KeyboardPermit`], and there is one way to get it: the environment variable
//! [`VARIABLE`] set to exactly `take`. The unit that starts the finished shell
//! sets it; a program started by hand for a look does not have it, and its
//! windows let every key and press through.

use std::ffi::OsStr;

/// Set to `take` to let the program take the keyboard.
pub const VARIABLE: &str = "SHE3LIST_KEYBOARD";

/// Proof that this process may take the keyboard.
///
/// It cannot be made outside this module, so code that takes the keyboard cannot
/// be reached without the decision:
///
/// ```compile_fail
/// let permit = platform::safety::KeyboardPermit { private: () };
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KeyboardPermit {
    private: (),
}

impl KeyboardPermit {
    /// The permit, if the environment gives it.
    pub fn from_environment() -> Option<Self> {
        Self::decide(std::env::var_os(VARIABLE).as_deref())
    }

    /// For tests, which run on GPUI's pretend platform.
    #[cfg(test)]
    pub(crate) fn for_tests() -> Self {
        Self { private: () }
    }

    fn decide(value: Option<&OsStr>) -> Option<Self> {
        (value? == "take").then_some(Self { private: () })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_exact_word_is_a_permit() {
        for refused in ["", "1", "true", "yes", "Take", "take ", "refuse"] {
            assert_eq!(KeyboardPermit::decide(Some(refused.as_ref())), None);
        }
        assert_eq!(KeyboardPermit::decide(None), None);
        assert!(KeyboardPermit::decide(Some("take".as_ref())).is_some());
    }
}
