//! Ranking for who types: a caller gives a list once, and then asks with every letter which
//! entries fit. The daemon keeps the lists of a caller until it goes away, and nobody else sees
//! them.
use serde::{Deserialize, Serialize};
use shelllist_daemon_core::{ExecutionMode, MethodPolicy, Sensitivity};

/// The most entries of a list.
pub const MOST_ITEMS: u32 = 20_000;
/// The most bytes of the name of a list.
pub const MOST_OWNER: u32 = 128;
/// The most bytes of what somebody types.
pub const MOST_QUERY: u32 = 4096;
/// The most bytes of all lists of one caller. Every entry counts with a little more than its
/// text.
pub const MOST_BYTES: usize = 4 * 1024 * 1024;

/// What can be found.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Item {
    /// What the answers have of it.
    pub key: String,
    pub title: String,
    pub subtitle: String,
    pub keywords: Vec<String>,
    /// The higher, the earlier, where the text fits as well.
    pub score: f64,
    pub provider_priority: f64,
}

/// A list. It takes the place of an older one with the same name.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Catalog {
    /// The name that the caller gives it.
    pub owner: String,
    /// From 1, and higher each time. The same list may come twice with one number.
    pub revision: u64,
    pub items: Vec<Item>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Query {
    pub owner: String,
    /// Of the list that is meant.
    pub revision: u64,
    pub text: String,
}

/// The entries that fit, and the best of them first.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Found {
    pub keys: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Name {
    pub owner: String,
}

/// Why the list is not there.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum NotKept {
    /// There is another list with this number, or one with a higher one.
    NotNewer,
    /// It was given up, or a newer one came, before it was ready.
    Superseded,
    /// A caller has at most 128 lists with [`MOST_BYTES`], and 64 callers have some.
    Full,
}

/// Why there is no answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum NotRanked {
    /// The caller gave none with this name, or gave it up.
    NoCatalog,
    /// The list has another number.
    OtherRevision,
}

/// A list has more bytes in the daemon than on the way to it, so this is enough.
const KEEP: MethodPolicy = MethodPolicy {
    request_bytes: MOST_BYTES + 4096,
    ..MethodPolicy::new(ExecutionMode::Read, Sensitivity::SensitiveRead, "search")
};
const READ: MethodPolicy =
    MethodPolicy::new(ExecutionMode::Read, Sensitivity::SensitiveRead, "search");

fn example() -> Catalog {
    Catalog {
        owner: "launcher".into(),
        revision: 3,
        items: vec![Item {
            key: "com.example.Editor".into(),
            title: "Éditeur".into(),
            subtitle: "Text editor".into(),
            keywords: vec!["write".into()],
            score: 0.25,
            provider_priority: 2.0,
        }],
    }
}

shelllist_daemon_core::declare_api! {
    on: socket;
    daemons: [super::BarDaemon];
    table: 22;
    methods {
        /// A caller that goes away loses its lists.
        Keep {
            name: "search.catalog", params: Catalog, result: (), refuses: NotKept,
            handler: keep, policy: KEEP, example: example(),
        }
        Rank {
            name: "search.query", params: Query, result: Found, refuses: NotRanked,
            handler: rank, policy: READ,
            example: Query { owner: "launcher".into(), revision: 3, text: "edit".into() },
            result_example: Found { keys: vec!["com.example.Editor".into()] },
        }
        /// Also of one that is not ready yet, and of one that never was.
        Release {
            name: "search.release", params: Name, result: (), handler: release, policy: READ,
            example: Name { owner: "launcher".into() },
        }
    }
}
