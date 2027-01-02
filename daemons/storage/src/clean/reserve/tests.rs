// What is in the place of the reserve and is not ours. Nothing here needs a full disk or a mount:
// the error of one is enough.
use super::*;
use rustix::fs::{FileType, mknodat};
use std::{
    fs,
    os::unix::fs::{PermissionsExt as _, symlink},
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU32, Ordering},
    },
};

fn place() -> (tempfile::TempDir, Reserve) {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().canonicalize().unwrap().join("reserve");
    let holder = |path| Reserve {
        path,
        user: crate::caches::uid(),
        handles: "/proc/self/fd",
    };
    (temp, holder(path))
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
    let (
        _temp,
        Reserve {
            path,
            user,
            handles,
        },
    ) = place();
    let count = || fs::read_dir(&path).unwrap().count();
    let reserve = |user| Reserve {
        path: path.clone(),
        user,
        handles,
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

// A program that waits at a pipe until somebody reads from it.
struct Waiting {
    task: PathBuf,
    through: Arc<AtomicBool>,
    thread: std::thread::JoinHandle<()>,
    pipe: PathBuf,
}
impl Waiting {
    // Comes back when it waits there, and not before.
    fn at(pipe: PathBuf) -> Self {
        mknodat(CWD, &pipe, FileType::Fifo, Mode::RUSR | Mode::WUSR, 0).unwrap();
        let (number, through) = (
            Arc::new(AtomicU32::new(0)),
            Arc::new(AtomicBool::new(false)),
        );
        let (at, says, done) = (pipe.clone(), Arc::clone(&number), Arc::clone(&through));
        let thread = std::thread::spawn(move || {
            let task = fs::read_link("/proc/thread-self").unwrap();
            let task = task.file_name().unwrap().to_str().unwrap().parse();
            // From here on there is nothing but the pipe that it could sleep for.
            says.store(task.unwrap(), Ordering::SeqCst);
            let opened = fs::File::options().write(true).open(at);
            done.store(true, Ordering::SeqCst);
            opened.unwrap();
        });
        let begun = std::time::Instant::now();
        let soon = |what: &str| {
            assert!(begun.elapsed().as_secs() < 60, "{what}");
            std::thread::yield_now();
        };
        while number.load(Ordering::SeqCst) == 0 {
            soon("it does not begin");
        }
        let task = format!("/proc/self/task/{}/stat", number.load(Ordering::SeqCst)).into();
        let waiting = Self {
            task,
            through,
            thread,
            pipe,
        };
        while !waiting.waits() {
            soon("it does not wait");
        }
        waiting
    }
    // Who is let through is awake before the one that opened the other end has that.
    fn waits(&self) -> bool {
        let stat = fs::read_to_string(&self.task).unwrap_or_default();
        let sleeps = stat.rsplit(") ").next().unwrap().starts_with('S');
        sleeps && !self.through.load(Ordering::SeqCst)
    }
    fn let_through(self) {
        let flags = OFlags::RDONLY | OFlags::NONBLOCK | OFlags::CLOEXEC;
        let _reader = openat(CWD, &self.pipe, flags, Mode::empty()).unwrap();
        self.thread.join().unwrap();
    }
}

// Nothing but a plain file is opened, so whoever waits at a pipe is not let through.
#[test]
fn a_pipe_in_the_place_of_one_of_ours_is_not_opened() {
    for name in ["0", MAKING] {
        let (_temp, reserve) = place();
        reserve.make();
        let path = reserve.path.join(name);
        let _ = fs::remove_file(&path);
        let waiting = Waiting::at(path);
        assert!(reserve.missing().is_some());
        assert!(waiting.waits(), "{name} was opened");
        reserve.make();
        assert!(full(&reserve));
        assert!(waiting.waits(), "{name} was opened");
        waiting.let_through();
    }
}

// Also when it comes there after the look at what it is: what is read is what was looked at.
#[test]
fn a_pipe_that_comes_into_the_place_after_the_look_is_not_opened() {
    for name in ["0", MAKING] {
        let (_temp, reserve) = place();
        reserve.make();
        let path = reserve.path.join(name);
        fs::write(&path, CONTENT).unwrap();
        let folder = File::open(&reserve.path).unwrap();
        let mut waiting = None;
        let ours = reserve.is_ours(&folder, name, || {
            fs::rename(&path, reserve.path.with_file_name("away")).unwrap();
            waiting = Some(Waiting::at(path.clone()));
        });
        let waiting = waiting.unwrap();
        assert!(waiting.waits(), "{name} was opened");
        assert!(ours.unwrap(), "{name}");
        waiting.let_through();
    }
}

// What is made there could not be told from what somebody else has put there.
#[test]
fn where_the_system_does_not_show_what_is_held_nothing_is_made() {
    for there in [false, true] {
        let (temp, mut reserve) = place();
        // A folder that only looks like it is no better.
        for shows in ["nowhere", ""] {
            reserve.handles = temp.path().join(shows).display().to_string().leak();
            if there {
                fs::create_dir_all(&reserve.path).unwrap();
                fs::set_permissions(&reserve.path, fs::Permissions::from_mode(0o700)).unwrap();
            }
            let before = all(temp.path());
            reserve.make();
            assert!(all(temp.path()) == before, "{there} {shows}");
            assert!(!there || all(&reserve.path).is_empty());
            let why = reserve.missing().unwrap();
            assert!(
                why.contains(" does not show what the daemon has opened"),
                "{why}"
            );
        }
    }
}

#[test]
fn where_the_system_does_not_show_what_is_held_nothing_counts_as_ours() {
    let (temp, mut reserve) = place();
    reserve.make();
    let before = all(&reserve.path);
    let nowhere = temp.path().join("nowhere").display().to_string();
    reserve.handles = nowhere.leak();
    assert!(full(&reserve));
    reserve.make();
    assert!(
        reserve
            .missing()
            .unwrap()
            .contains(" does not show what the daemon has opened")
    );
    // Also when it stops to show it only after that was asked.
    let folder = File::open(&reserve.path).unwrap();
    assert!(reserve.is_ours(&folder, "0", || ()).is_err());
    assert!(all(&reserve.path) == before);
}
