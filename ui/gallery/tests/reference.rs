//! Compares the states of the panels with pictures of the design.
//!
//! The design's pages were drawn with real data, so neither they nor pictures of
//! them may enter this repository. Whoever has them names their folder:
//!
//! ```text
//! SHE3LIST_REFERENCE=/some/private/folder ./dev cargo test -p gallery --test reference -- --nocapture
//! ```
//!
//! That is the folder of the sample. Every other panel has a variable of its own, see
//! [`media_looks_like_the_design`].
//!
//! The folder has a picture for every state, `main.png` and so on: the panel at its
//! own size with ten pixels of the desktop on every side. It may have a file
//! `words.tsv` with the design's word for each of the sample's, a tab between them,
//! so that only the drawing differs and not what is said. It may have a file
//! `apart.tsv` with the parts of a picture that can never match, such as artwork:
//! the state or `*`, then the left, the top, the width and the height within the
//! panel. The second number of a state leaves them out.
//!
//! What this draws, and where it differs, is put into the folder `compared` there.
//! Without the variable the test says that it was skipped. It never fails on a
//! difference: how much is too much is for a person to say. It fails when a state
//! cannot be compared though the folder is there.

mod headless;

use std::path::{Path, PathBuf};

use gallery::{Scene, audio_state, battery_state, media_state, state, time_state};
use image::{Rgba, RgbaImage};
use sample::Instead;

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

/// A part of a state that can never match.
struct Apart {
    state: String,
    area: [u32; 4],
}

impl Apart {
    fn has(&self, name: &str, x: u32, y: u32) -> bool {
        let [left, top, width, height] = self.area;
        (self.state == "*" || self.state == name)
            && (left..left + width).contains(&x)
            && (top..top + height).contains(&y)
    }
}

fn aparts(folder: &Path) -> Vec<Apart> {
    let text = std::fs::read_to_string(folder.join("apart.tsv")).unwrap_or_default();
    let line = |line: &str| {
        let mut parts = line.split('\t');
        let state = parts.next()?.to_owned();
        let mut number = || parts.next()?.parse().ok();
        let area = [number()?, number()?, number()?, number()?];
        Some(Apart { state, area })
    };
    let lines = text.lines().filter(|it| !it.is_empty());
    lines
        .map(|it| line(it).unwrap_or_else(|| panic!("not a part of a state: {it}")))
        .collect()
}

/// How many pixels differ, in all and outside of what can never match.
#[derive(Default)]
struct Count {
    all: usize,
    rest: usize,
}

/// How many pixels differ, and a picture of them: the reference in grey, what
/// differs in red.
fn compare(
    name: &str,
    ours: &RgbaImage,
    theirs: &RgbaImage,
    apart: &[Apart],
) -> (Count, RgbaImage) {
    let mut count = Count::default();
    let picture = RgbaImage::from_fn(ours.width(), ours.height(), |x, y| {
        let (a, b) = (ours.get_pixel(x, y), theirs.get_pixel(x + EDGE, y + EDGE));
        let far = (0..3).any(|at| a.0[at].abs_diff(b.0[at]) > CHANNEL);
        let grey = (b.0[..3].iter().map(|it| u32::from(*it)).sum::<u32>() / 6) as u8;
        if far {
            count.all += 1;
            count.rest += usize::from(!apart.iter().any(|it| it.has(name, x, y)));
            Rgba([255, grey, grey, 255])
        } else {
            Rgba([grey, grey, grey, 255])
        }
    });
    (count, picture)
}

/// The two shares of one state, in per cent.
fn one(name: &str, scene: &Scene, folder: &Path, apart: &[Apart]) -> Result<(f64, f64), String> {
    let theirs = folder.join(format!("{name}.png"));
    let theirs = image::open(&theirs).map_err(|error| format!("{}: {error}", theirs.display()))?;
    let theirs = theirs.into_rgba8();
    let ours = headless::draw(scene);
    let wanted = (ours.width() + 2 * EDGE, ours.height() + 2 * EDGE);
    if theirs.dimensions() != wanted {
        let is = theirs.dimensions();
        return Err(format!("{name}.png is {is:?}, not {wanted:?}"));
    }
    let (count, picture) = compare(name, &ours, &theirs, apart);
    let out = folder.join("compared");
    let save = |image: &RgbaImage, file: String| {
        image
            .save(out.join(file))
            .map_err(|error| error.to_string())
    };
    save(&ours, format!("{name}.png"))?;
    save(&picture, format!("{name}-differs.png"))?;
    let share = |count: usize| count as f64 * 100. / f64::from(ours.width() * ours.height());
    Ok((share(count.all), share(count.rest)))
}

/// Compares every state of a panel but those that the design never drew.
fn all(
    variable: &str,
    states: &[&'static str],
    undrawn: &[&str],
    scene: fn(&'static str, Instead) -> Scene,
) {
    let Some(folder) = std::env::var_os(variable).map(PathBuf::from) else {
        eprintln!(
            "skipped: {variable} names no folder with pictures of the design. \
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
    let (words, apart) = (words(&folder), aparts(&folder));
    let only = std::env::var("SHE3LIST_STATE").ok();
    let wanted = states
        .iter()
        .filter(|name| !undrawn.contains(name))
        .filter(|name| only.as_ref().is_none_or(|it| it == *name));
    let mut wrong = Vec::new();
    for name in wanted {
        match one(name, &scene(name, words.clone()), &folder, &apart) {
            Ok((all, rest)) if apart.is_empty() => {
                assert_eq!(all, rest);
                println!("{name:<12}{all:>6.2} % of the pixels differ");
            }
            Ok((all, rest)) => println!(
                "{name:<12}{all:>6.2} % of the pixels differ, {rest:>5.2} % outside of the artwork"
            ),
            Err(error) => wrong.push(error),
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[test]
fn states_look_like_the_design() {
    all("SHE3LIST_REFERENCE", &sample::SCENES, &[], state);
}

/// The folder of the Media panel is named by `SHE3LIST_REFERENCE_MEDIA`. The design
/// has no drawing of its messages.
#[test]
fn media_looks_like_the_design() {
    let undrawn = ["messages"];
    all(
        "SHE3LIST_REFERENCE_MEDIA",
        &media::SCENES,
        &undrawn,
        media_state,
    );
}

/// The folder of the Time and weather panel is named by `SHE3LIST_REFERENCE_TIME`. The
/// design has no drawing of its messages.
#[test]
fn time_and_weather_looks_like_the_design() {
    let undrawn = ["messages"];
    all(
        "SHE3LIST_REFERENCE_TIME",
        &time_weather::SCENES,
        &undrawn,
        time_state,
    );
}

/// The folder of the Audio panel is named by `SHE3LIST_REFERENCE_AUDIO`. The design has
/// no drawing of its messages.
#[test]
fn audio_looks_like_the_design() {
    let undrawn = ["messages"];
    all(
        "SHE3LIST_REFERENCE_AUDIO",
        &audio::SCENES,
        &undrawn,
        audio_state,
    );
}

/// The folder of the Battery panel is named by `SHE3LIST_REFERENCE_BATTERY`. Its
/// `words.tsv` can also have a whole computer for a state, as `scene main`. The design
/// has no drawing of its messages, nor of a power service that does not answer.
#[test]
fn battery_looks_like_the_design() {
    let undrawn = ["messages", "down"];
    all(
        "SHE3LIST_REFERENCE_BATTERY",
        &battery::SCENES,
        &undrawn,
        battery_state,
    );
}
