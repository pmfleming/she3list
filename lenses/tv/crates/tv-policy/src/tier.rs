//! Assurance tiers.

use std::fmt;
use std::str::FromStr;

/// The tier an item claims. T0 to T4 are ordered by strength, and a higher tier
/// makes the lower ones unnecessary; `D` is outside that order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Tier {
    /// Crate-wide baseline: no unsafe code, panic lints, overflow checks, audit.
    T0,
    /// Unit, property, simulation or UI tests pass.
    T1,
    /// The implementation agrees with a reference model.
    T2,
    /// Exhaustively checked within a stated bound.
    T3,
    /// Proved for all inputs, checked by the Lean kernel.
    T4,
    /// A design model, checked before coding.
    D,
}

impl Tier {
    pub const ALL: [Self; 6] = [Self::T0, Self::T1, Self::T2, Self::T3, Self::T4, Self::D];

    pub const fn code(self) -> &'static str {
        match self {
            Self::T0 => "T0",
            Self::T1 => "T1",
            Self::T2 => "T2",
            Self::T3 => "T3",
            Self::T4 => "T4",
            Self::D => "D",
        }
    }

    pub const fn title(self) -> &'static str {
        match self {
            Self::T0 => "Baseline",
            Self::T1 => "Tested",
            Self::T2 => "Model-tested",
            Self::T3 => "Bounded-checked",
            Self::T4 => "Proved",
            Self::D => "Design",
        }
    }
}

impl fmt::Display for Tier {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} {}", self.code(), self.title())
    }
}

impl FromStr for Tier {
    type Err = ();

    fn from_str(text: &str) -> Result<Self, ()> {
        Self::ALL
            .into_iter()
            .find(|tier| tier.code() == text)
            .ok_or(())
    }
}
