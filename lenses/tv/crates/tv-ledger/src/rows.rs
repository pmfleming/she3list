//! Typed rows of the ledger.

use tv_policy::{
    Category, CodeHash, ContentHash, Evidence, Hashes, Record, StatementHash, TestKind, Tier,
    ToolchainHash, TrustedModel,
};

macro_rules! text_enum {
    ($(#[$doc:meta])* $name:ident { $($(#[$vdoc:meta])* $variant:ident = $text:literal,)+ }) => {
        $(#[$doc])*
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
        pub enum $name { $($(#[$vdoc])* $variant,)+ }

        impl $name {
            pub const fn as_str(self) -> &'static str {
                match self { $(Self::$variant => $text,)+ }
            }
        }

        impl std::str::FromStr for $name {
            type Err = ();
            fn from_str(text: &str) -> Result<Self, ()> {
                match text { $($text => Ok(Self::$variant),)+ _ => Err(()) }
            }
        }

        impl std::fmt::Display for $name {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str(self.as_str())
            }
        }
    };
}

text_enum! {
    DocumentKind {
        /// What a statement hash covers.
        Statement = "statement",
        /// What a human signs to retire a specification.
        Retirement = "retirement",
        /// What a code hash covers.
        Code = "code",
        /// What a toolchain hash covers.
        Toolchain = "toolchain",
        TestLog = "test_log",
        Proof = "proof",
        /// The Lean model that Charon and Aeneas extract.
        LeanModel = "lean_model",
        KernelTranscript = "kernel_transcript",
        AxiomList = "axiom_list",
        BoundedReport = "bounded_report",
        /// A hand-written Lean model, as a human signs it.
        Model = "model",
        /// Definitions or harness code that a statement relies on.
        Definitions = "definitions",
        /// The statements as Lean theorems without proofs.
        LeanSpecification = "lean_specification",
        /// Another generated Lean file.
        LeanSource = "lean_source",
        /// What `tv` asked a checker to check.
        CheckRequest = "check_request",
        /// The checker's own verdict.
        CheckResult = "check_result",
        CheckLog = "check_log",
    }
}

text_enum! {
    TestResult {
        Passed = "passed",
        Failed = "failed",
        Ignored = "ignored",
    }
}

text_enum! {
    CheckResult {
        Passed = "passed",
        Failed = "failed",
        /// The checker cannot handle the item. That is not a refutation.
        Unsupported = "unsupported",
    }
}

text_enum! {
    SubjectKind {
        Proof = "proof",
        /// A bounded-check harness.
        Harness = "harness",
        Test = "test",
    }
}

text_enum! {
    /// Who chose a category.
    CategorySource {
        /// The naming rule in `tv_policy::categorise`.
        Rule = "rule",
        /// The `verifies` mark on the test.
        Declared = "declared",
        Reviewer = "reviewer",
    }
}

text_enum! {
    ReviewState {
        Unreviewed = "unreviewed",
        Reviewed = "reviewed",
        Flagged = "flagged",
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Document {
    pub kind: DocumentKind,
    pub content: Vec<u8>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Spec {
    pub id: String,
    pub item: String,
    pub statement: StatementHash,
    pub code: CodeHash,
    pub tier: Tier,
    /// `file:line`, relative to the workspace.
    pub location: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Approval {
    /// The hash of a statement, retirement or model document.
    pub statement: StatementHash,
    pub approver: String,
    pub signature: String,
    pub approved_at: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Proof {
    pub spec_id: String,
    pub hashes: Hashes,
    pub document: ContentHash,
    /// Where the file was, for people.
    pub location: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ProofId(pub(crate) i64);

/// What a check examined.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CheckSubject {
    Proof(ProofId),
    Harness(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Check {
    pub spec_id: String,
    pub evidence: Evidence,
    pub subject: CheckSubject,
    pub checker: String,
    pub checker_version: String,
    pub hashes: Hashes,
    pub result: CheckResult,
    pub axioms: Vec<String>,
    pub models: Vec<TrustedModel>,
    pub detail: String,
    /// Everything the run left behind, by file name.
    pub documents: Vec<(String, ContentHash)>,
}

impl Check {
    /// `None` for a check that gave no verdict.
    pub fn record(&self) -> Option<Record> {
        (self.result != CheckResult::Unsupported).then(|| Record {
            evidence: self.evidence,
            hashes: self.hashes,
            passed: self.result == CheckResult::Passed,
            axioms: self.axioms.clone(),
            models: self.models.clone(),
        })
    }
}

/// The specification a test supports, at the version it ran against.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TestLink {
    pub spec_id: String,
    pub statement: StatementHash,
    pub code: CodeHash,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Test {
    pub package: String,
    /// The Cargo target, such as `lib` or `test:codec`.
    pub target: String,
    /// The name the test harness prints.
    pub name: String,
    pub kind: TestKind,
    pub link: Option<TestLink>,
    pub toolchain: ToolchainHash,
    /// Hash of the test itself.
    pub test: ContentHash,
    pub result: TestResult,
    pub log: ContentHash,
}

impl Test {
    /// The name of the test's review card.
    pub fn subject(&self) -> String {
        format!("{} {} {}", self.package, self.target, self.name)
    }

    /// The claims this test supports or refutes.
    pub fn records(&self) -> Vec<Record> {
        let Some(link) = &self.link else {
            return Vec::new();
        };
        let mut evidence = vec![Evidence::Tested];
        if self.kind.compares_with_a_model() {
            evidence.push(Evidence::ModelTested);
        }
        evidence
            .into_iter()
            .map(|evidence| Record {
                evidence,
                hashes: Hashes {
                    statement: link.statement,
                    code: link.code,
                    toolchain: self.toolchain,
                },
                passed: self.result == TestResult::Passed,
                axioms: Vec::new(),
                models: Vec::new(),
            })
            .collect()
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Review {
    pub subject_kind: SubjectKind,
    pub subject: String,
    pub subject_hash: ContentHash,
    pub category: Category,
    pub category_source: CategorySource,
    /// Written by an agent; never evidence.
    pub explanation: Option<String>,
    pub explained_by: Option<String>,
    pub state: ReviewState,
    pub reviewer: Option<String>,
    /// When it was reviewed. The ledger sets this.
    pub reviewed_at: Option<String>,
}

/// A row with the date the ledger gave it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Dated<T> {
    pub at: String,
    pub row: T,
}
