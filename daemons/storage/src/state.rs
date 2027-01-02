// What the daemon keeps: files of JSON that nobody but this daemon reads, until they are
// in the store. Everything here needs the `Owner`, which only the daemon has that holds
// the folder. The configuration is JSON too, because Nix writes it.
//
// Nothing that the daemon removes by itself rests on a file that may say something else
// than what a person was told. Three rules keep it so:
//   - Every file has the number of its format in it, and one that is not exactly what
//     this daemon writes is set aside.
//   - Before a policy is saved, a mark says that one is being saved. It goes when the new
//     policy is on the disk and was read back. While it is there, and after any other
//     doubt, everything that the daemon does by itself is off, until a person saves a
//     policy.
//   - Before the daemon begins something by itself, a mark says so. Whoever finds it there
//     at the start does not know how that ended, and waits.
// A mark is an empty file, which has room also on a full disk.
use crate::{
    model::{
        Config, Policy, Report as _, Run, Snapshot, attended_only, now, now_ms, resolved, valid,
    },
    units::Membership,
};
use anyhow::{Context, Result, ensure};
use rustix::fs::{FlockOperation, Mode, OFlags};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use shelllist_daemon_core::{AtomicFilePolicy, read_bytes_bounded, write_bytes_atomic};
use std::{
    fs::{self, File},
    os::unix::fs::{DirBuilderExt as _, PermissionsExt as _},
    path::{Path, PathBuf},
    sync::{Mutex, PoisonError},
};

// How many runs the history has at most.
pub(crate) const RUNS: usize = 50;
const MOST_BYTES: u64 = 16 * 1024 * 1024;

// The format of all files here. Another number is another daemon's.
const FORMAT: u32 = 3;
// It says whose folder this is, and in which format.
const MARK: &str = "she3list-storage-format";
// Marks of the daemon that had the socket first. One of them beside ours says something
// else than ours.
const OLDER_MARK: &str = "generation-";
// What is on its way out of a cache. See `clean::vault`.
const REMOVALS: &str = "removals";
// Room for the record of a removal. See `clean::reserve`.
const RESERVE: &str = "reserve";
// A policy is being saved, or something else is in doubt. What it says is why.
const DOUBT: &str = "policy.in-doubt";
// Something that the daemon has begun by itself goes on.
const BEGUN: &str = "begun";

// The files that are written. The name of one is never a caller's to choose.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Kept {
    Policy,
    Snapshot,
    // Which units each band of the saved snapshot holds; no method answers with it.
    Units,
    History,
    Running,
    Quiet,
    Tending,
}
impl Kept {
    pub(crate) const fn name(self) -> &'static str {
        match self {
            Self::Policy => "policy.json",
            Self::Snapshot => "snapshot.json",
            Self::Units => "units.json",
            Self::History => "history.json",
            Self::Running => "running.json",
            Self::Quiet => "quiet.json",
            Self::Tending => "tend.json",
        }
    }
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Envelope<T> {
    format: u32,
    is: T,
}

// Not the `storage-daemon` beside it, which is from before the socket. That one
// stays as it is, and nothing reads it: no deletion may rest on a switch that was
// turned on for the older daemon. It is refused too where the configuration names it.
pub(crate) fn directory(config: &Config) -> PathBuf {
    match &config.state_directory {
        Some(path) => path.clone(),
        None => config.home.join(".local/state/she3list-storage"),
    }
}
// Configuration is administrator-owned and, on NixOS, /etc/<name> is always a
// symlink into /etc/static. Follow it, unlike private state files, which keep
// the no-follow reader.
pub fn load_config(path: &Path) -> Result<Config> {
    use std::io::Read;
    let mut bytes = Vec::new();
    File::open(path)
        .map_err(|error| anyhow::anyhow!("Storage configuration {}: {error}", path.display()))?
        .take(1024 * 1024 + 1)
        .read_to_end(&mut bytes)?;
    ensure!(
        bytes.len() <= 1024 * 1024,
        "Storage configuration exceeds limit"
    );
    let config: Config = serde_json::from_slice(&bytes)?;
    config.validate()?;
    Ok(config)
}
// The one daemon that reads and writes the state, for as long as this is held. A
// second one could plan from files that the first is replacing, or finish a
// removal that is still going on. Nothing is deleted without it: see `Cleanup`.
#[must_use = "another daemon may take the state once this is dropped"]
#[derive(Debug)]
pub struct Owner {
    config: Config,
    // The folder itself is locked, and no file in it: nothing that is saved can take the
    // place of the lock.
    folder: File,
    // Why everything is off that the daemon does by itself, when the disk may not have it.
    doubt: Mutex<Option<String>>,
}
impl Owner {
    // Whose state it is, and where that is.
    pub(crate) fn config(&self) -> &Config {
        &self.config
    }
    pub(crate) fn file(&self, kept: Kept) -> PathBuf {
        self.at(kept.name())
    }
    fn at(&self, name: &str) -> PathBuf {
        directory(&self.config).join(name)
    }
    pub(crate) fn removals(&self) -> PathBuf {
        self.at(REMOVALS)
    }
    pub(crate) fn reserve(&self) -> PathBuf {
        self.at(RESERVE)
    }
    fn doubt(&self) -> Option<String> {
        let doubt = self.doubt.lock().unwrap_or_else(PoisonError::into_inner);
        doubt.clone()
    }
    fn set_doubt(&self, why: Option<String>) {
        *self.doubt.lock().unwrap_or_else(PoisonError::into_inner) = why;
    }
    // For tests, which change the configuration from one cleanup to the next and look into
    // the state between them. It has no lock.
    #[cfg(test)]
    pub(crate) fn assumed(config: &Config) -> Self {
        let path = directory(config);
        private_directory(&path).unwrap();
        private_directory(&path.join(REMOVALS)).unwrap();
        let holder = Self {
            config: config.clone(),
            folder: File::open(&path).unwrap(),
            doubt: Mutex::new(None),
        };
        if !holder.at(MARK).exists() {
            write_mark(&holder).unwrap();
        }
        holder
    }
}
// Whether it is for want of room on the disk that something could not be done.
pub(crate) fn no_room(error: &anyhow::Error) -> bool {
    use rustix::io::Errno;
    error.chain().any(|it| {
        let errno = it.downcast_ref().copied();
        let errno = errno.or_else(|| Errno::from_io_error(it.downcast_ref()?));
        matches!(errno, Some(Errno::NOSPC | Errno::DQUOT))
    })
}
pub(crate) fn own(config: Config) -> Result<Owner> {
    let path = directory(&config);
    let names = claimed(&path)?;
    private_directory(&path)?;
    let flags = OFlags::DIRECTORY | OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::CLOEXEC;
    let folder = File::from(rustix::fs::open(&path, flags, Mode::empty())?);
    rustix::fs::flock(&folder, FlockOperation::NonBlockingLockExclusive)
        .with_context(|| format!("Another storage daemon has {}", path.display()))?;
    let holder = Owner {
        config,
        folder,
        doubt: Mutex::new(None),
    };
    if names.iter().any(|name| name == MARK) {
        check_marks(&holder, &names);
    } else {
        write_mark(&holder)?;
    }
    private_directory(&holder.removals())?;
    Ok(holder)
}
fn mark() -> String {
    format!("she3list-storage {FORMAT}\n")
}
fn write_mark(holder: &Owner) -> Result<()> {
    // By way of a name of its own, so that it takes the place also of something that is no
    // file. Without the mark, which is never away, nobody would know whose folder this is.
    let (policy, new) = (AtomicFilePolicy::PRIVATE, holder.at(&format!("{MARK}.new")));
    write_bytes_atomic(&new, mark().as_bytes(), policy)?;
    fs::rename(new, holder.at(MARK))?;
    holder.folder.sync_all()?;
    Ok(())
}
// What is in the folder, if it has our mark or has nothing in it, but perhaps the
// beginning of a mark. Any other one is left as it is, and one of another format too.
fn claimed(path: &Path) -> Result<Vec<String>> {
    let names = match fs::read_dir(path) {
        Ok(entries) => {
            let name = |it: fs::DirEntry| it.file_name().to_string_lossy().into_owned();
            let names = entries.map(|entry| entry.map(name));
            names.collect::<std::io::Result<Vec<_>>>()?
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => vec![],
        Err(error) => return Err(error).with_context(|| path.display().to_string()),
    };
    ensure!(
        names.iter().any(|name| name == MARK) || names.iter().all(|name| name.starts_with(MARK)),
        "{} is not of this daemon: it has files and no `{MARK}`. Nothing of it was read or \
         changed. Name another `state_directory`, or none",
        path.display()
    );
    let other = read_bytes_bounded(&path.join(MARK), 64).ok().flatten();
    let other = other.as_deref().and_then(|it| std::str::from_utf8(it).ok());
    let other = other.and_then(|it| {
        it.strip_prefix("she3list-storage ")?
            .trim_end()
            .parse()
            .ok()
    });
    ensure!(
        other.is_none_or(|format: u32| format == FORMAT),
        "{} has the format of another version of this daemon. Nothing of it was read or changed",
        path.display()
    );
    Ok(names)
}
// A mark that is not as it was written, or says something else than another one: the
// folder may hold anything, also a policy that nobody wants any more.
fn check_marks(holder: &Owner, names: &[String]) {
    let written = read_bytes_bounded(&holder.at(MARK), 64).ok().flatten();
    let older = || {
        names
            .iter()
            .filter(|name| name.starts_with(OLDER_MARK) && !name.contains(UNREADABLE))
    };
    if written.as_deref() == Some(mark().as_bytes()) && older().next().is_none() {
        return;
    }
    let why = "The state does not say clearly in which format it is";
    if !doubtful(holder, why) {
        // It is found like this again, until the doubt itself can be written down.
        return;
    }
    for name in older() {
        let _ = set_aside(&holder.at(name));
    }
    if let Err(error) = write_mark(holder) {
        tracing::error!("{MARK} not written anew: {error:#}");
    }
}

fn load<T: DeserializeOwned>(path: &Path) -> Result<Option<T>> {
    let Some(bytes) = read_bytes_bounded(path, MOST_BYTES)? else {
        return Ok(None);
    };
    let file: Envelope<T> = serde_json::from_slice(&bytes)?;
    ensure!(file.format == FORMAT, "It has format {}", file.format);
    Ok(Some(file.is))
}
// A state file that could not be used. It has been renamed to
// `<name>.unreadable-<unix-ms>` and kept; the caller continues from defaults.
#[derive(Debug)]
pub(crate) struct Unreadable(String);
impl std::fmt::Display for Unreadable {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}
impl std::error::Error for Unreadable {}
// Persisted state is this daemon's own cache of measurements and choices. One
// bad file must not stop the daemon or its cleanups for good: it is set aside, logged,
// and treated as absent.
pub(crate) fn read<T: DeserializeOwned>(
    holder: &Owner,
    kept: Kept,
) -> std::result::Result<Option<T>, Unreadable> {
    let path = holder.file(kept);
    load(&path).map_err(|error| quarantine(&path, &error))
}
// The persisted value, or None when it is absent or unreadable.
fn read_or_none<T: DeserializeOwned>(holder: &Owner, kept: Kept) -> Option<T> {
    read(holder, kept).ok().flatten()
}
pub(crate) fn snapshot(holder: &Owner) -> Option<Snapshot> {
    read_or_none(holder, Kept::Snapshot)
}
// A snapshot, after the unit membership of the scan that measured it. The
// membership goes first and names its scan: a snapshot that is not saved
// leaves the previous one, whose bands then find no membership of theirs and
// are not removed. An unsaved membership does the same and does not stop the
// inventory. A snapshot replanned from disk carries no membership and keeps
// the saved one.
//
// `generation` is that of the policy it was planned under.
pub(crate) fn save_snapshot(
    holder: &Owner,
    snapshot: &mut Snapshot,
    generation: u64,
) -> Result<()> {
    snapshot.policy_generation = generation;
    if let Some(membership) = &snapshot.membership {
        let saved = if membership.bands.is_empty() {
            forget(holder, Kept::Units)
        } else {
            save(holder, Kept::Units, membership)
        };
        if let Err(error) = saved {
            tracing::error!("unit membership not saved: {error:#}");
            let _ = forget(holder, Kept::Units);
        }
    }
    save(holder, Kept::Snapshot, snapshot)
}
// The saved unit membership, when it belongs to the scan `revision` names. An
// unreadable one is set aside, and its bands wait for the next scan.
pub(crate) fn membership(holder: &Owner, revision: &str) -> Option<Membership> {
    read_or_none::<Membership>(holder, Kept::Units)
        .filter(|membership| membership.revision == revision)
}
pub(crate) fn history(holder: &Owner) -> Vec<Run> {
    read_or_none(holder, Kept::History).unwrap_or_default()
}

// The quiet hour: since when the daemon begins nothing by itself, for a while.

// At the start. What was begun and not ended counts as ended now, and so does what
// cannot be read: nobody knows that a person has not ended it.
pub(crate) fn quiet_since(holder: &Owner, at: u64) -> Option<u64> {
    let unended = !matches!(fs::symlink_metadata(holder.at(BEGUN)),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound);
    let saved = match load::<u64>(&holder.file(Kept::Quiet)) {
        Ok(saved) if !unended => return saved,
        Ok(_) => "what the daemon had begun by itself has not ended as usual".into(),
        Err(error) => format!("{} unreadable: {error:#}", Kept::Quiet.name()),
    };
    tracing::warn!("nothing is begun for a while: {saved}");
    end_begun(holder, Some(at));
    Some(at)
}
// Before the daemon begins something by itself.
pub(crate) fn save_begun(holder: &Owner) -> Result<()> {
    touch(holder, BEGUN, "")
}
// When that is over. With `quiet`, the hour counts from then. What cannot be written
// leaves the mark, and the next daemon waits.
pub(crate) fn end_begun(holder: &Owner, quiet: Option<u64>) {
    let saved = match quiet {
        Some(at) => confirmed(holder, Kept::Quiet, &at),
        None => Ok(()),
    };
    if let Err(error) = saved.and_then(|()| remove(&holder.at(BEGUN))) {
        tracing::error!("the next daemon waits before it begins something: {error:#}");
    }
}

const UNREADABLE: &str = ".unreadable-";
fn set_aside(path: &Path) -> std::io::Result<PathBuf> {
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(format!("{UNREADABLE}{}", now_ms()));
    let aside = path.with_file_name(name);
    fs::rename(path, &aside).map(|()| aside)
}
fn quarantine(path: &Path, error: &anyhow::Error) -> Unreadable {
    let shown = path.display();
    let message = match set_aside(path) {
        Ok(aside) => format!(
            "{shown} unreadable ({error:#}); kept as {}, using defaults",
            aside.display()
        ),
        Err(rename) => format!("{shown} unreadable ({error:#}); not set aside: {rename}"),
    };
    tracing::error!("{message}");
    Unreadable(message)
}
#[cfg(test)]
thread_local! {
    // State file names whose writes fail with ENOSPC on this test thread.
    pub(crate) static FULL: std::cell::RefCell<Vec<&'static str>> =
        const { std::cell::RefCell::new(Vec::new()) };
    // Names whose writes arrive, and fail with EIO when they are to be confirmed.
    pub(crate) static UNCONFIRMED: std::cell::RefCell<Vec<&'static str>> =
        const { std::cell::RefCell::new(Vec::new()) };
}
#[cfg(test)]
fn faulty(
    names: &'static std::thread::LocalKey<std::cell::RefCell<Vec<&'static str>>>,
    name: &str,
    error: i32,
) -> Result<()> {
    match names.with_borrow(|names| names.contains(&name)) {
        true => Err(std::io::Error::from_raw_os_error(error).into()),
        false => Ok(()),
    }
}
fn private_directory(path: &Path) -> Result<()> {
    let mut builder = fs::DirBuilder::new();
    builder.recursive(true).mode(0o700).create(path)?;
    ensure!(fs::canonicalize(path)? == path, "Symlinked state directory");
    fs::set_permissions(path, fs::Permissions::from_mode(0o700))?;
    Ok(())
}
pub(crate) fn save<T: Serialize>(holder: &Owner, kept: Kept, value: &T) -> Result<()> {
    #[cfg(test)]
    faulty(&FULL, kept.name(), 28)?;
    let data = serde_json::to_vec(&Envelope {
        format: FORMAT,
        is: value,
    })?;
    ensure!(
        data.len() as u64 <= MOST_BYTES,
        "Storage state exceeds limit"
    );
    write_bytes_atomic(&holder.file(kept), &data, AtomicFilePolicy::PRIVATE)?;
    #[cfg(test)]
    faulty(&UNCONFIRMED, kept.name(), 5)?;
    Ok(())
}
// Saved, and found on the disk as it was meant.
fn confirmed<T>(holder: &Owner, kept: Kept, value: &T) -> Result<()>
where
    T: Serialize + DeserializeOwned + PartialEq,
{
    save(holder, kept, value)?;
    let found: Option<T> = load(&holder.file(kept))?;
    ensure!(
        found.as_ref() == Some(value),
        "{} was not read back as it was written",
        kept.name()
    );
    Ok(())
}
// A mark, on the disk when this returns without an error.
fn touch(holder: &Owner, name: &str, text: &str) -> Result<()> {
    use std::io::Write as _;
    #[cfg(test)]
    faulty(&FULL, name, 28)?;
    let flags =
        OFlags::WRONLY | OFlags::CREATE | OFlags::TRUNC | OFlags::NOFOLLOW | OFlags::CLOEXEC;
    let path = holder.at(name);
    let mut file = File::from(rustix::fs::open(&path, flags, Mode::RUSR | Mode::WUSR)?);
    // That it is there is what counts. There may be no room for what it says.
    let _ = file.write_all(text.as_bytes());
    file.sync_all()?;
    holder.folder.sync_all()?;
    Ok(())
}
pub(crate) fn forget(holder: &Owner, kept: Kept) -> Result<()> {
    remove(&holder.file(kept))
}
fn remove(path: &Path) -> Result<()> {
    match fs::remove_file(path) {
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(error.into()),
        _ => Ok(()),
    }
}
// A checkpoint is only a report: it never selects anything for deletion. It is
// either the last progress of a run that died (a lower bound), or the final
// result of a run whose history write failed (finished_at is set). A run that
// already reached history is never recorded again. Only between cleanups: the
// checkpoint of one that is going on is its own.
pub(crate) fn recover(holder: &Owner) -> Result<()> {
    if let Ok(Some(mut run)) = read::<Run>(holder, Kept::Running) {
        if !history(holder).iter().any(|h| h.id == run.id) {
            if run.finished_at == 0 {
                run.cancelled = true;
                run.finished_at = now();
                run.insist("Previous cleanup interrupted; recorded bytes are a lower bound".into());
            }
            record(holder, &run)?;
        }
        forget(holder, Kept::Running)?;
    }
    Ok(())
}

// A policy with its number, as it is in the file.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Numbered {
    // It only grows. A plan holds for one number, also when a later policy is the same.
    generation: u64,
    policy: Policy,
}
// The policy that holds.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Standing {
    pub(crate) policy: Policy,
    pub(crate) generation: u64,
    // Why everything is off that the daemon does by itself, if the daemon has done that.
    pub(crate) switched_off: Option<String>,
}
// The saved policy, else the configured limits. Only the owner's saved policy
// can permit unattended deletion, and only when everything about it is certain.
// What is not exactly what this daemon writes is set aside: another format, a field too
// few or too many, a value out of its limits.
pub(crate) fn policy(holder: &Owner) -> Standing {
    let path = holder.file(Kept::Policy);
    let saved = match load_policy(&path) {
        Ok(saved) => saved,
        Err(error) => {
            // In this order: a policy that is gone without a word would be none at all.
            if doubtful(holder, "The saved policy cannot be read") {
                quarantine(&path, &error);
            }
            None
        }
    };
    let doubt = holder.doubt().or_else(|| read_doubt(holder));
    let Numbered { generation, policy } = saved.unwrap_or_else(|| Numbered {
        // None has this number that was saved, and no plan of one.
        generation: 0,
        policy: Policy {
            excluded_projects: (holder.config.policy.excluded_projects.iter())
                .map(|path| resolved(path).unwrap_or_else(|_| path.clone()))
                .collect(),
            ..attended_only(&holder.config.policy)
        },
    });
    Standing {
        policy: match &doubt {
            Some(_) => attended_only(&policy),
            None => policy,
        },
        generation,
        switched_off: doubt,
    }
}
fn load_policy(path: &Path) -> Result<Option<Numbered>> {
    let Some(bytes) = read_bytes_bounded(path, MOST_BYTES)? else {
        return Ok(None);
    };
    let Envelope { format, is: saved } = serde_json::from_slice::<Envelope<Numbered>>(&bytes)?;
    // To the letter. A field that is missing would have its default.
    ensure!(
        format == FORMAT && serde_json::to_vec(&Envelope { format, is: &saved })? == bytes,
        "It is not what this daemon has written"
    );
    valid(&saved.policy)?;
    Ok(Some(saved))
}
fn read_doubt(holder: &Owner) -> Option<String> {
    match read_bytes_bounded(&holder.at(DOUBT), 1024) {
        Ok(None) => None,
        Ok(Some(text)) if !text.is_empty() => Some(String::from_utf8_lossy(&text).into_owned()),
        _ => Some(UNCONFIRMED_POLICY.into()),
    }
}
const UNCONFIRMED_POLICY: &str = "A change of the policy was not confirmed by the disk";
// Everything that the daemon does by itself is off from now on, until a person saves a
// policy. Whether the disk knows that too.
fn doubtful(holder: &Owner, why: &str) -> bool {
    tracing::error!("everything that is done unasked is switched off: {why}");
    holder.set_doubt(Some(why.into()));
    match touch(holder, DOUBT, why) {
        Ok(()) => true,
        Err(error) => {
            tracing::error!("only this session knows that: {error:#}");
            false
        }
    }
}
// Saves what a person has decided. Whatever fails after the first step leaves everything
// off that the daemon does by itself: the disk may have the old policy, or this one.
pub(crate) fn save_policy(holder: &Owner, policy: &Policy) -> Result<Standing> {
    let known = [
        load_policy(&holder.file(Kept::Policy)).ok().flatten(),
        // The file of the policy may be lost, and a plan of it not.
        snapshot(holder).map(|it| Numbered {
            generation: it.policy_generation,
            policy: Policy::default(),
        }),
    ];
    let last = known.iter().flatten().map(|it| it.generation).max();
    let next = Numbered {
        generation: last.unwrap_or(0) + 1,
        policy: policy.clone(),
    };
    let save = || -> Result<()> {
        touch(holder, DOUBT, UNCONFIRMED_POLICY)?;
        confirmed(holder, Kept::Policy, &next)?;
        remove(&holder.at(DOUBT))
    };
    if let Err(error) = save() {
        holder.set_doubt(Some(UNCONFIRMED_POLICY.into()));
        return Err(error);
    }
    holder.set_doubt(None);
    Ok(Standing {
        policy: next.policy,
        generation: next.generation,
        switched_off: None,
    })
}
// Unreadable history is set aside and restarted, so a cleanup that already
// deleted is still recorded.
pub(crate) fn record(holder: &Owner, run: &Run) -> Result<()> {
    let mut history = history(holder);
    // Unattended runs with nothing to clean keep one row per trigger among
    // the newest idle rows, with the latest time, rather than pushing real
    // cleanups out of the bounded history.
    let mut idle = history.iter().take_while(|h| h.idle());
    let previous = idle.position(|h| h.trigger == run.trigger);
    if run.idle()
        && let Some(previous) = previous
    {
        history.remove(previous);
    }
    history.insert(0, run.clone());
    history.truncate(RUNS);
    save(holder, Kept::History, &history)
}

// The state of a made-up home folder, before, between and after the daemons of a test.
#[cfg(test)]
pub(crate) mod made {
    use super::{Config, DeserializeOwned, PathBuf, Policy, Run, Serialize, Snapshot};
    pub(crate) use super::{FULL, Kept, Owner, UNCONFIRMED, directory, load_config};

    fn holder(config: &Config) -> Owner {
        Owner::assumed(config)
    }
    pub(crate) fn file(config: &Config, kept: Kept) -> PathBuf {
        holder(config).file(kept)
    }
    pub(crate) fn load<T: DeserializeOwned>(config: &Config, kept: Kept) -> Option<T> {
        super::load(&file(config, kept)).unwrap()
    }
    pub(crate) fn save<T: Serialize>(config: &Config, kept: Kept, value: &T) {
        super::save(&holder(config), kept, value).unwrap();
    }
    pub(crate) fn snapshot(config: &Config) -> Option<Snapshot> {
        super::snapshot(&holder(config))
    }
    // Planned under the policy that holds.
    pub(crate) fn save_snapshot(config: &Config, snapshot: &Snapshot) {
        let holder = holder(config);
        let generation = super::policy(&holder).generation;
        super::save_snapshot(&holder, &mut snapshot.clone(), generation).unwrap();
    }
    pub(crate) fn policy(config: &Config) -> Policy {
        super::policy(&holder(config)).policy
    }
    pub(crate) fn save_policy(config: &Config, policy: &Policy) {
        super::save_policy(&holder(config), policy).unwrap();
    }
    pub(crate) fn history(config: &Config) -> Vec<Run> {
        super::history(&holder(config))
    }
    pub(crate) fn record(config: &Config, run: &Run) {
        super::record(&holder(config), run).unwrap();
    }
    pub(crate) fn recover(config: &Config) {
        super::recover(&holder(config)).unwrap();
    }
    // Where what goes is on its way.
    pub(crate) fn removals(config: &Config) -> PathBuf {
        holder(config).removals()
    }
}
