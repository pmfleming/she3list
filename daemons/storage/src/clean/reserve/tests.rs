// What is in the place of the reserve and is not ours. Nothing here needs a full disk or a mount:
// the error of one is enough.
use super::*;
use rustix::fs::{CWD, mknodat};
use std::{
    fs,
    os::unix::fs::{PermissionsExt as _, symlink},
};

fn place() -> (tempfile::TempDir, Reserve) {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().canonicalize().unwrap().join("reserve");
    let user = crate::caches::uid();
    (temp, Reserve { path, user })
}
// Every name in a folder, with its inode and what is in it.
fn all(folder: &Path) -> Vec<(PathBuf, u64, Option<Vec<u8>>)> {
    let entry = |it: fs::DirEntry| {
        let inode = it.metadata().unwrap().ino();
        // A pipe would never end.
        let file = it.path().is_file();
        (it.path(), inode, file.then(|| fs::read(it.path()).unwrap()))
    };
    let mut all: Vec<_> = (fs::read_dir(folder).unwrap().flatten())
        .map(entry)
        .collect();
    all.sort();
    all
}
// As the disk says it on which there is nothing left.
fn full(reserve: &Reserve) -> bool {
    let act = || Err::<(), _>(Errno::NOSPC.into());
    reserve.with_room(act).is_err()
}

#[test]
fn a_folder_of_another_user_is_left_as_it_is() {
    let (_temp, Reserve { path, user }) = place();
    let count = || fs::read_dir(&path).unwrap().count();
    let reserve = |user| Reserve {
        path: path.clone(),
        user,
    };
    reserve(user).make();
    assert_eq!((count(), reserve(user).missing()), (FILES, None));
    // As that one would see it.
    let theirs = reserve(user + 1);
    fs::remove_file(path.join("3")).unwrap();
    theirs.make();
    assert_eq!((count(), theirs.give_up()), (FILES - 1, false));
    assert!(theirs.missing().unwrap().contains("is not private"));
    // And one that had to stop while it wrote is made good.
    fs::write(path.join(MAKING), &CONTENT[..100]).unwrap();
    reserve(user).make();
    assert_eq!((count(), reserve(user).missing()), (FILES, None));
    assert!(reserve(user).give_up() && count() == 0);
}

#[test]
fn a_full_disk_takes_nothing_from_a_reserve_that_has_something_in_it_that_is_not_ours() {
    type Put = fn(&Path, &Path);
    let cases: [(&str, Put); 12] = [
        ("something begun that is a pipe", |reserve, _| {
            let (pipe, mode) = (FileType::Fifo, Mode::RUSR | Mode::WUSR);
            mknodat(CWD, reserve.join(MAKING), pipe, mode, 0).unwrap();
        }),
        ("a link to the folder", |reserve, beside| {
            fs::rename(reserve, beside).unwrap();
            symlink(beside, reserve).unwrap();
        }),
        ("open to others", |reserve, _| {
            fs::set_permissions(reserve, fs::Permissions::from_mode(0o755)).unwrap();
        }),
        ("another name", |reserve, _| {
            fs::copy(reserve.join("3"), reserve.join("notes")).unwrap();
        }),
        ("other content of the same size", |reserve, _| {
            fs::write(reserve.join("3"), vec![b'x'; BYTES]).unwrap();
        }),
        ("another size", |reserve, _| {
            fs::write(reserve.join("3"), &CONTENT[..100]).unwrap();
        }),
        ("a second name of one of ours", |reserve, beside| {
            fs::hard_link(reserve.join("3"), beside).unwrap();
        }),
        ("a link to one of ours", |reserve, beside| {
            fs::rename(reserve.join("3"), beside).unwrap();
            symlink(beside, reserve.join("3")).unwrap();
        }),
        ("a folder", |reserve, _| {
            fs::remove_file(reserve.join("3")).unwrap();
            fs::create_dir(reserve.join("3")).unwrap();
        }),
        ("something begun that is not ours", |reserve, _| {
            fs::write(reserve.join(MAKING), "mine").unwrap();
        }),
        (
            "something begun that has a second name",
            |reserve, beside| {
                fs::write(reserve.join(MAKING), &CONTENT[..100]).unwrap();
                fs::hard_link(reserve.join(MAKING), beside).unwrap();
            },
        ),
        ("something begun that is a link", |reserve, beside| {
            fs::write(beside, &CONTENT[..100]).unwrap();
            symlink(beside, reserve.join(MAKING)).unwrap();
        }),
    ];
    for (case, put) in cases {
        let (temp, reserve) = place();
        reserve.make();
        assert_eq!(reserve.missing(), None, "{case}");
        put(&reserve.path, &temp.path().join("beside"));
        let now = || (all(&reserve.path), all(temp.path()));
        let before = now();
        assert!(full(&reserve), "{case}");
        assert!(now() == before, "given up with {case}");
        reserve.make();
        assert!(now() == before, "made with {case}");
        assert!(reserve.missing().is_some(), "{case}");
    }
    let (_temp, reserve) = place();
    let not_whole = || reserve.missing().unwrap().contains("reserve is not whole");
    assert!(not_whole());
    reserve.make();
    assert!(full(&reserve) && all(&reserve.path).is_empty() && not_whole());
}

// Somebody has put it there after the folder was looked through.
#[test]
fn what_is_in_the_way_of_one_that_is_being_written_stays() {
    let (_temp, reserve) = place();
    fs::create_dir(&reserve.path).unwrap();
    let theirs = reserve.path.join(MAKING);
    fs::write(&theirs, "mine").unwrap();
    let folder = File::open(&reserve.path).unwrap();
    assert!(keep(&folder, "0").is_err());
    assert_eq!(fs::read_to_string(theirs).unwrap(), "mine");
}

// A program that waits at a pipe until somebody reads from it is not let through: nothing but a
// plain file is opened.
#[test]
fn a_pipe_in_the_place_of_one_of_ours_is_not_opened() {
    for name in ["0", MAKING] {
        let (_temp, reserve) = place();
        fs::create_dir(&reserve.path).unwrap();
        fs::set_permissions(&reserve.path, fs::Permissions::from_mode(0o700)).unwrap();
        let (pipe, mode) = (FileType::Fifo, Mode::RUSR | Mode::WUSR);
        let path = reserve.path.join(name);
        mknodat(CWD, &path, pipe, mode, 0).unwrap();
        let waits = path.clone();
        let writer =
            std::thread::spawn(move || fs::File::options().write(true).open(waits).is_ok());
        // Long enough for it to have come there.
        for _ in 0..50 {
            assert!(reserve.missing().is_some());
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        let through = writer.is_finished();
        while !writer.is_finished() {
            let flags = OFlags::RDONLY | OFlags::NONBLOCK | OFlags::CLOEXEC;
            drop(openat(CWD, &path, flags, Mode::empty()).unwrap());
        }
        assert!(writer.join().unwrap());
        assert!(!through, "{name} was opened");
    }
}
