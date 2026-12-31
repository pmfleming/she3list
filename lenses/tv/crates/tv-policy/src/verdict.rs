//! What the exit code of an outside checker means.

/// The answer of `lean-check` or `kani-check`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict {
    /// Proved, or verified within its bound.
    Good,
    /// A gate said no.
    Refused,
    /// The code or the statement could not be translated. Not a refutation.
    Unsupported,
    /// Bad usage or a broken tool. Not a verdict.
    Broken,
}

/// Reads the exit code of a checker together with the one in its own report.
/// An answer counts only if both agree: a shell that dies halfway also exits
/// with 1, and that is not a refusal.
pub const fn verdict(exit: Option<i32>, reported: Option<i32>) -> Verdict {
    match (exit, reported) {
        (Some(0), Some(0)) => Verdict::Good,
        (Some(1), Some(1)) => Verdict::Refused,
        (Some(2), Some(2)) => Verdict::Unsupported,
        _ => Verdict::Broken,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_an_agreed_answer_counts() {
        assert_eq!(verdict(Some(0), Some(0)), Verdict::Good);
        assert_eq!(verdict(Some(1), Some(1)), Verdict::Refused);
        assert_eq!(verdict(Some(2), Some(2)), Verdict::Unsupported);
        for (exit, reported) in [
            (Some(3), Some(3)),
            (Some(3), None),
            (Some(0), None),
            (Some(0), Some(1)),
            (Some(1), None),
            (Some(1), Some(0)),
            (Some(101), None),
            (None, Some(0)),
            (None, None),
        ] {
            assert_eq!(
                verdict(exit, reported),
                Verdict::Broken,
                "{exit:?} {reported:?}"
            );
        }
    }
}
