//! Which layout a directory has: one file for all namespaces, or one for each.
use crate::{
    files::{self, Layout},
    guard,
    live::locked,
    session::NotOpened,
};
use std::{fs, io, path::Path, sync::Mutex};
use store_logic::{
    directory::{Entry, Files, enter},
    lifecycle::Waiting,
};

const RECORD: &str = "she3list.layout";

fn name(files: Files) -> &'static str {
    match files {
        Files::Shared => "shared",
        Files::PerNamespace => "per-namespace",
    }
}

/// Whose file a database or a snapshot with this name is.
fn layout_of(file: &str, end: &str) -> Option<Files> {
    let rest = file.strip_prefix("she3list")?;
    if rest == ".db" || rest.starts_with('-') {
        return rest.starts_with(end).then_some(Files::Shared);
    }
    let (namespace, _) = rest.strip_prefix('.')?.split_once(end)?;
    guard::valid_namespace(namespace).then_some(Files::PerNamespace)
}

fn there(directory: &Path, end: &str, wanted: Files) -> io::Result<bool> {
    let entries = match fs::read_dir(directory) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(false),
        entries => entries?,
    };
    for entry in entries {
        let file = entry?.file_name();
        let file = file.to_str().filter(|file| file.ends_with(".db"));
        if file.is_some_and(|file| layout_of(file, end) == Some(wanted)) {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Make sure that this directory has the layout this process is set to use. The
/// first process to come writes it down.
pub(crate) fn agree(layout: &Layout) -> Result<(), NotOpened> {
    // A process with several namespaces has a thread for each file.
    static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());
    let _alone = locked(&ONE_AT_A_TIME);
    let wanted = match layout.only {
        None => Files::Shared,
        Some(_) => Files::PerNamespace,
    };
    let refuse = |detail| Err(NotOpened::new(Waiting::Unavailable, detail));
    let path = layout.directory.join(RECORD);
    // It is there after one round. More only if somebody deletes it.
    for _ in 0..3 {
        let mut recorded = None;
        if files::present(&path)? {
            let found = files::read_record(&path)?;
            let found = found.iter().find(|(name, _)| name == "files");
            let found = found.map_or("", |(_, value)| value.as_str());
            recorded = [Files::Shared, Files::PerNamespace]
                .into_iter()
                .find(|files| name(*files) == found);
            if recorded.is_none() {
                return refuse(format!(
                    "{} names a layout that this program does not know: `{found}`",
                    path.display()
                ));
            }
        }
        let (mut shared, mut separate) = (false, false);
        if recorded.is_none() {
            for (directory, end) in [(&layout.directory, ".db"), (&layout.snapshots(), "-")] {
                shared |= there(directory, end, Files::Shared)?;
                separate |= there(directory, end, Files::PerNamespace)?;
            }
        }
        match enter(recorded, shared, separate, wanted) {
            Entry::Go => return Ok(()),
            Entry::WriteDown => {
                files::write_first_record(&path, &[("files", name(wanted).to_owned())])?;
            }
            Entry::Refuse => {
                let has = match wanted {
                    Files::Shared => "one file per namespace",
                    Files::PerNamespace => "one file for all namespaces",
                };
                return refuse(format!(
                    "the databases in {} are laid out as {has}, and this process is set to use \
                     the other layout; every process must have the same setting",
                    layout.directory.display()
                ));
            }
        }
    }
    refuse(format!("{} does not stay where it is", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_belongs_to_one_layout() {
        for (file, end, layout) in [
            ("she3list.db", ".db", Some(Files::Shared)),
            ("she3list.notes.db", ".db", Some(Files::PerNamespace)),
            ("she3list.db.db", ".db", Some(Files::PerNamespace)),
            ("she3list-0001.db", "-", Some(Files::Shared)),
            ("she3list.notes-0001.db", "-", Some(Files::PerNamespace)),
            ("she3list.no_tes.db", ".db", None),
            ("notes.db", ".db", None),
            ("partial.db", "-", None),
        ] {
            assert_eq!(layout_of(file, end), layout, "{file}");
        }
    }
}
