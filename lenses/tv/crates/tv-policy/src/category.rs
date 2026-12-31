//! The fixed list of categories for proofs and tests, and the rule that gives
//! every test one.

use std::fmt;
use std::str::FromStr;

macro_rules! named_enum {
    ($(#[$doc:meta])* $name:ident { $($(#[$vdoc:meta])* $variant:ident = $text:literal,)+ }) => {
        $(#[$doc])*
        #[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
        pub enum $name { $($(#[$vdoc])* $variant,)+ }

        impl $name {
            pub const ALL: &'static [Self] = &[$(Self::$variant,)+];
            pub const fn as_str(self) -> &'static str {
                match self { $(Self::$variant => $text,)+ }
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(self.as_str())
            }
        }

        impl FromStr for $name {
            type Err = ();
            fn from_str(text: &str) -> Result<Self, ()> {
                Self::ALL.iter().copied().find(|v| v.as_str() == text).ok_or(())
            }
        }
    };
}

named_enum! {
    /// What a proof or test is about.
    Category {
        PanicFreedom = "panic_freedom",
        Invariant = "invariant",
        Refinement = "refinement",
        RoundTrip = "round_trip",
        Conformance = "conformance",
        SpecificationSanity = "specification_sanity",
        /// The expected result; the category of last resort.
        Behaviour = "behaviour",
    }
}

named_enum! {
    /// How a test exercises the code.
    TestKind {
        Unit = "unit",
        Integration = "integration",
        Doc = "doc",
        Property = "property",
        Simulation = "simulation",
        Ui = "ui",
        /// Agrees with the reference model on generated operation sequences.
        Conformance = "conformance",
        /// Agrees with another implementation on the same inputs.
        Differential = "differential",
        /// A test program with its own harness, recorded as one test.
        Custom = "custom",
    }
}

impl TestKind {
    /// Whether a pass supports the claim "model-tested".
    pub const fn compares_with_a_model(self) -> bool {
        matches!(self, Self::Conformance | Self::Differential)
    }
}

/// Suggests a category for a test, harness or proof that declares none, from the
/// words in its name. It always answers, so nothing is left without a category; a reviewer confirms or corrects it.
pub fn categorise(name: &str, kind: Option<TestKind>) -> Category {
    if kind.is_some_and(TestKind::compares_with_a_model) {
        return Category::Conformance;
    }
    let function = name.rsplit("::").next().unwrap_or(name);
    let words: Vec<String> = function
        .split(|c: char| !c.is_alphanumeric())
        .map(str::to_lowercase)
        .collect();
    let has = |options: &[&str]| words.iter().any(|w| options.contains(&w.as_str()));
    let round_trip = words
        .windows(2)
        .any(|w| w[0] == "round" && w[1].starts_with("trip"));
    if round_trip || has(&["roundtrip", "roundtrips"]) {
        Category::RoundTrip
    } else if has(&["panic", "panics"]) {
        Category::PanicFreedom
    } else if has(&["mutant", "mutants", "vacuous", "witness"]) {
        Category::SpecificationSanity
    } else if has(&["refines", "refinement"]) {
        Category::Refinement
    } else if has(&["conforms", "conformance", "differential"]) {
        Category::Conformance
    } else if has(&["invariant", "invariants", "preserves"]) {
        Category::Invariant
    } else {
        Category::Behaviour
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_name_gets_a_category() {
        for (name, expected) in [
            ("codec::tests::round_trip_of_frames", Category::RoundTrip),
            ("never_panics", Category::PanicFreedom),
            ("step_preserves_order", Category::Invariant),
            ("rejects_mutant_two", Category::SpecificationSanity),
            ("panic::opens_file", Category::Behaviour),
            ("", Category::Behaviour),
        ] {
            assert_eq!(categorise(name, Some(TestKind::Unit)), expected, "{name}");
        }
        assert_eq!(
            categorise("undo.never_panics", None),
            Category::PanicFreedom
        );
        assert_eq!(
            categorise("x", Some(TestKind::Differential)),
            Category::Conformance
        );
    }

    #[test]
    fn names_round_trip() {
        for category in Category::ALL {
            assert_eq!(category.as_str().parse(), Ok(*category));
        }
        for kind in TestKind::ALL {
            assert_eq!(kind.as_str().parse(), Ok(*kind));
        }
    }
}
