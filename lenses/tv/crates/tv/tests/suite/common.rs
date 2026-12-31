//! A small workspace, a ledger and keys in a temporary directory, driven
//! through the real `tv` program.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use tempfile::TempDir;

pub struct Fixture {
    directory: TempDir,
    /// The Cargo workspace, below the directory.
    pub workspace: String,
    /// A build directory outside the workspace, if any.
    pub target: Option<PathBuf>,
}

/// Stands in for the real macro crate, which would have to be built with its
/// dependencies for every fixture. The scanner sees no difference, and the real
/// macros have tests of their own.
const MACROS: &str = r#"
use proc_macro::TokenStream;
#[proc_macro_attribute]
pub fn contract(_: TokenStream, item: TokenStream) -> TokenStream { item }
#[proc_macro_attribute]
pub fn verifies(_: TokenStream, item: TokenStream) -> TokenStream { item }
#[proc_macro]
pub fn module_contract(_: TokenStream) -> TokenStream { TokenStream::new() }
"#;

const LIB: &str = r#"
use tv_contract::contract;

#[contract(
    id = "demo.double",
    promise = "Doubling a small number gives twice the number.",
    statement = "∀ x, x < 128 → double x = 2 * x",
    tier = T1,
)]
pub fn double(x: u8) -> u8 {
    add(x, x)
}

fn add(a: u8, b: u8) -> u8 {
    a.saturating_add(b)
}

pub fn unrelated() -> u8 {
    7
}

#[cfg(test)]
mod tests {
    #[tv_contract::verifies("demo.double")]
    #[test]
    fn doubles() {
        assert_eq!(super::double(4), 8);
    }

    #[test]
    fn round_trip_of_nothing() {
        assert_eq!(super::unrelated(), 7);
    }
}
"#;

impl Fixture {
    /// A workspace whose gate passes nothing yet: no scan, no approval, no run.
    pub fn new() -> Self {
        Self::with(LIB)
    }

    pub fn with(lib: &str) -> Self {
        let directory = tempfile::tempdir().expect("temporary directory");
        let fixture = Self {
            directory,
            workspace: "ws".to_owned(),
            target: None,
        };
        fixture.write(
            "tv-contract/Cargo.toml",
            "[package]\nname = \"tv-contract\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\
             [lib]\nproc-macro = true\n",
        );
        fixture.write("tv-contract/src/lib.rs", MACROS);
        fixture.write(
            "ws/Cargo.toml",
            "[package]\nname = \"demo\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\
             [lib]\ndoctest = false\n\
             [dependencies]\ntv-contract = { path = \"../tv-contract\" }\n",
        );
        fixture.write("ws/src/lib.rs", lib);
        let output = Command::new("cargo")
            .args(["generate-lockfile", "--offline"])
            .current_dir(fixture.path("ws"))
            .output()
            .expect("cargo");
        assert!(output.status.success(), "{output:?}");
        fixture.keys();
        fixture
    }

    /// One of the sample crates, with the toolchain and a folder for proofs that
    /// has none yet, in the same places as in the real repository. Slow to use:
    /// the checkers run.
    pub fn sample(name: &str) -> Self {
        let lens = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
        let fixture = Self {
            directory: tempfile::tempdir().expect("temporary directory"),
            workspace: format!("lenses/tv/examples/{name}"),
            target: None,
        };
        // The macro crates take their version and edition from the root manifest.
        copy(&lens.join("../../Cargo.toml"), &fixture.path("Cargo.toml"));
        for part in [
            "crates/tv-contract",
            "crates/tv-contract-syntax",
            "crates/tv-policy",
            "toolchain",
        ] {
            copy(&lens.join(part), &fixture.path("lenses/tv").join(part));
        }
        // Everything but build output.
        for part in ["Cargo.toml", "Cargo.lock", "src", "specs", "verification"] {
            let from = lens.join("examples").join(name).join(part);
            if from.exists() {
                copy(&from, &fixture.path(&fixture.workspace).join(part));
            }
        }
        copy(
            &lens.join("../../proofs/lakefile.toml"),
            &fixture.path("proofs/lakefile.toml"),
        );
        // The proofs are looked for up to the root of a repository.
        fixture.write(".git/HEAD", "");
        fixture.keys();
        fixture
    }

    /// The same state in a new place, to change without spoiling the original.
    pub fn copy(&self) -> Self {
        let copied = Self {
            directory: tempfile::tempdir().expect("temporary directory"),
            workspace: self.workspace.clone(),
            target: self.target.clone(),
        };
        copy(self.directory.path(), copied.directory.path());
        copied
    }

    /// A key for the owner, who may sign, and one for a stranger.
    fn keys(&self) {
        for name in ["owner", "stranger"] {
            self.key(name);
        }
        let public = self.read("owner.pub");
        self.write("allowed_signers", &format!("owner {public}"));
    }

    fn key(&self, name: &str) {
        let output = Command::new("ssh-keygen")
            .args(["-q", "-t", "ed25519", "-N", "", "-C", "test", "-f"])
            .arg(self.path(name))
            .output()
            .expect("ssh-keygen");
        assert!(output.status.success(), "{output:?}");
    }

    pub fn path(&self, name: &str) -> PathBuf {
        self.directory.path().join(name)
    }

    pub fn read(&self, name: &str) -> String {
        std::fs::read_to_string(self.path(name)).expect(name)
    }

    pub fn write(&self, name: &str, text: &str) {
        let path = self.path(name);
        std::fs::create_dir_all(path.parent().expect("parent")).expect("directory");
        std::fs::write(path, text).expect(name);
    }

    /// A script to run. Another process writes it: a program that is open for
    /// writing cannot start ("Text file busy"), and one written here would be open
    /// in every child that another test starts at the same moment.
    pub fn program(&self, name: &str, script: &str) -> PathBuf {
        let source = format!("{name}.source");
        self.write(&source, script);
        let path = self.path(name);
        let output = Command::new("install")
            .args(["-m", "755"])
            .args([&self.path(&source), &path])
            .output()
            .expect("install");
        assert!(output.status.success(), "{output:?}");
        path
    }

    /// Replaces text that must occur exactly once in the library.
    pub fn edit(&self, from: &str, to: &str) {
        self.edit_file("src/lib.rs", from, to);
    }

    /// The same for another file of the workspace.
    pub fn edit_file(&self, name: &str, from: &str, to: &str) {
        let name = format!("{}/{name}", self.workspace);
        let text = self.read(&name);
        assert_eq!(text.matches(from).count(), 1, "{from}");
        self.write(&name, &text.replace(from, to));
    }

    pub fn tv(&self, arguments: &[&str]) -> Run {
        self.tv_with(arguments, &[])
    }

    /// The same with more in the environment.
    pub fn tv_with(&self, arguments: &[&str], more: &[(&str, &std::ffi::OsStr)]) -> Run {
        let mut command = Command::new(env!("CARGO_BIN_EXE_tv"));
        command
            .args(arguments)
            .current_dir(self.path(&self.workspace))
            .env("TV_LEDGER", self.path("ledger.db"))
            .env("TV_ALLOWED_SIGNERS", self.path("allowed_signers"))
            .env("CARGO_BUILD_JOBS", "2")
            .env("CARGO_INCREMENTAL", "0")
            .env("CARGO_PROFILE_DEV_DEBUG", "0")
            .env_remove("TV_TOOLCHAIN")
            .env_remove("TV_PROOFS")
            .env_remove("CARGO_TARGET_DIR");
        if let Some(target) = &self.target {
            command.env("CARGO_TARGET_DIR", target);
        }
        command.envs(more.iter().copied());
        Run::from(command.output().expect("tv"))
    }

    pub fn approve(&self, id: &str, key: &str) -> Run {
        let key = self.path(key);
        let key = key.to_str().expect("UTF-8");
        self.tv(&["approve", id, "--key", key, "--as", "owner", "--yes"])
    }

    /// Approves `demo.double` and runs the tests, so that the gate passes.
    pub fn ready(self) -> Self {
        self.approve("demo.double", "owner").succeeds();
        self.tv(&["test"]).succeeds();
        self
    }

    /// Writes to the ledger directly, as an attacker with the file could.
    pub fn forge(&self, sql: &str) {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .build()
            .expect("runtime");
        runtime.block_on(async {
            let ledger = tv_ledger::Ledger::open(&self.path("ledger.db"))
                .await
                .expect("ledger");
            ledger.forge(sql).await.expect(sql);
        });
    }
}

fn copy(from: &Path, to: &Path) {
    std::fs::create_dir_all(to.parent().expect("parent")).expect("directory");
    let output = Command::new("cp")
        .args(["-rT"])
        .args([from, to])
        .output()
        .expect("cp");
    assert!(output.status.success(), "{output:?}");
}

pub struct Run {
    pub code: Option<i32>,
    /// Standard output, then standard error.
    pub text: String,
}

impl From<Output> for Run {
    fn from(output: Output) -> Self {
        let mut text = String::from_utf8_lossy(&output.stdout).into_owned();
        text.push_str(&String::from_utf8_lossy(&output.stderr));
        Self {
            code: output.status.code(),
            text,
        }
    }
}

impl Run {
    #[track_caller]
    pub fn succeeds(self) -> String {
        assert_eq!(self.code, Some(0), "{}", self.text);
        self.text
    }

    /// Fails with a verdict, not with a crash, and says why.
    #[track_caller]
    pub fn fails_with(self, reason: &str) -> String {
        self.ends_with(1, reason)
    }

    /// Gives no verdict, and says why.
    #[track_caller]
    pub fn breaks_with(self, reason: &str) -> String {
        self.ends_with(2, reason)
    }

    #[track_caller]
    fn ends_with(self, code: i32, reason: &str) -> String {
        assert_eq!(self.code, Some(code), "{}", self.text);
        assert!(
            self.text.contains(reason),
            "no {reason:?} in:\n{}",
            self.text
        );
        self.text
    }
}
