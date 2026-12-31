//! Compares the states of the sample panel with pictures of the design.
//!
//! The design's pages were drawn with real data, so neither they nor pictures of
//! them may enter this repository. Whoever has them names their folder:
//!
//! ```text
//! SHE3LIST_REFERENCE=/some/private/folder ./dev cargo test -p gallery --test reference -- --nocapture
//! ```
//!
//! The folder has a picture for every state, `main.png` and so on: the panel at its
//! own size with ten pixels of the desktop on every side. It may have a file
//! `words.tsv` with the design's word for each of the sample's, a tab between them,
//! so that only the drawing differs and not what is said.
//!
//! What this draws, and where it differs, is put into the folder `compared` there.
//! Without the variable the test says that it was skipped. It never fails on a
//! difference: how much is too much is for a person to say. It fails when a state
//! cannot be compared though the folder is there.

mod headless;

use std::path::{Path, PathBuf};

use gallery::{Scene, state};
use image::{Rgba, RgbaImage};
use sample::{Instead, SCENES};

/// The strip of desktop around the panel in a reference picture.
const EDGE: u32 = 10;
/// Two pixels are the same when no channel is further apart than this.
const CHANNEL: u8 = 24;

fn words(folder: &Path) -> Instead {
    let Ok(text) = std::fs::read_to_string(folder.join("words.tsv")) else {
        return Instead::new();
    };
    let pairs = text.lines().filter_map(|line| line.split_once('\t'));
    let whole = |text: &str| text.replace("\\n", "\n");
    pairs
        .map(|(ours, theirs)| (whole(ours), whole(theirs)))
        .collect()
}

/// How many pixels differ, and a picture of them: the reference in grey, what
/// differs in red.
fn compare(ours: &RgbaImage, theirs: &RgbaImage) -> (usize, RgbaImage) {
    let mut count = 0;
    let picture = RgbaImage::from_fn(ours.width(), ours.height(), |x, y| {
        let (a, b) = (ours.get_pixel(x, y), theirs.get_pixel(x + EDGE, y + EDGE));
        let far = (0..3).any(|at| a.0[at].abs_diff(b.0[at]) > CHANNEL);
        let grey = (b.0[..3].iter().map(|it| u32::from(*it)).sum::<u32>() / 6) as u8;
        if far {
            count += 1;
            Rgba([255, grey, grey, 255])
        } else {
            Rgba([grey, grey, grey, 255])
        }
    });
    (count, picture)
}

fn one(name: &'static str, folder: &Path, words: &Instead) -> Result<f64, String> {
    let theirs = folder.join(format!("{name}.png"));
    let theirs = image::open(&theirs).map_err(|error| format!("{}: {error}", theirs.display()))?;
    let theirs = theirs.into_rgba8();
    let scene: Scene = state(name, words.clone());
    let ours = headless::draw(&scene);
    let wanted = (ours.width() + 2 * EDGE, ours.height() + 2 * EDGE);
    if theirs.dimensions() != wanted {
        let is = theirs.dimensions();
        return Err(format!("{name}.png is {is:?}, not {wanted:?}"));
    }
    let (count, picture) = compare(&ours, &theirs);
    let out = folder.join("compared");
    let save = |image: &RgbaImage, file: String| {
        image
            .save(out.join(file))
            .map_err(|error| error.to_string())
    };
    save(&ours, format!("{name}.png"))?;
    save(&picture, format!("{name}-differs.png"))?;
    Ok(count as f64 * 100. / f64::from(ours.width() * ours.height()))
}

#[test]
fn states_look_like_the_design() {
    let Some(folder) = std::env::var_os("SHE3LIST_REFERENCE").map(PathBuf::from) else {
        eprintln!(
            "skipped: SHE3LIST_REFERENCE names no folder with pictures of the design. \
             They are private and never part of this repository."
        );
        return;
    };
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let inside = folder.canonicalize().expect("the folder of the references");
    assert!(
        !inside.starts_with(root.canonicalize().unwrap()),
        "pictures of the design must stay outside the repository"
    );
    std::fs::create_dir_all(folder.join("compared")).unwrap();
    let words = words(&folder);
    let only = std::env::var("SHE3LIST_STATE").ok();
    let wanted = SCENES
        .into_iter()
        .filter(|name| only.as_ref().is_none_or(|it| it == name));
    let mut wrong = Vec::new();
    for name in wanted {
        match one(name, &folder, &words) {
            Ok(share) => println!("{name:<12}{share:>6.2} % of the pixels differ"),
            Err(error) => wrong.push(error),
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}
