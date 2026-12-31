//! Draws every scene without a compositor and compares it with the picture in
//! `ui/gallery/pictures`.
//!
//! After a wanted change, look at the new pictures and keep them:
//!
//! ```text
//! GALLERY_KEEP=1 ./dev cargo test -p gallery --test screenshots
//! ```
//!
//! `GALLERY_ONLY=charts,state-media` draws only the scenes whose names begin so, for
//! while one works on them.
//!
//! The development shell selects Mesa's software Vulkan driver, so the pictures
//! do not depend on the graphics card.

mod headless;

use std::path::{Path, PathBuf};

use gallery::scenes;
use image::RgbaImage;

/// A pixel differs when a channel is off by more than this.
const CHANNEL: u8 = 10;
/// How many pixels may differ: a few on the edges of letters.
const SHARE: f64 = 0.0005;

fn differing(a: &RgbaImage, b: &RgbaImage) -> usize {
    let far = |(a, b): (&u8, &u8)| a.abs_diff(*b) > CHANNEL;
    let pairs = a.pixels().zip(b.pixels());
    pairs.filter(|(a, b)| a.0.iter().zip(&b.0).any(far)).count()
}

/// `None` when the picture is as expected.
fn compare(picture: &RgbaImage, wanted: &Path) -> Option<String> {
    let wanted = match image::open(wanted) {
        Ok(image) => image.into_rgba8(),
        Err(error) => return Some(format!("no picture to compare with: {error}")),
    };
    if wanted.dimensions() != picture.dimensions() {
        return Some(format!(
            "is {:?}, was {:?}",
            picture.dimensions(),
            wanted.dimensions()
        ));
    }
    let differing = differing(picture, &wanted);
    let allowed = f64::from(picture.width() * picture.height()) * SHARE;
    (differing as f64 > allowed).then(|| format!("{differing} pixels differ"))
}

/// The scenes are drawn in four tests, which run side by side.
const PARTS: usize = 4;

#[test]
fn scenes_look_as_they_did_1() {
    look_as_they_did(0);
}

#[test]
fn scenes_look_as_they_did_2() {
    look_as_they_did(1);
}

#[test]
fn scenes_look_as_they_did_3() {
    look_as_they_did(2);
}

#[test]
fn scenes_look_as_they_did_4() {
    look_as_they_did(3);
}

/// Every fourth scene, from this one on.
fn look_as_they_did(part: usize) {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let pictures = root.join("pictures");
    let keep = std::env::var_os("GALLERY_KEEP").is_some();
    let now = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("gallery");
    std::fs::create_dir_all(&now).unwrap();
    std::fs::create_dir_all(&pictures).unwrap();

    let mut wrong = Vec::new();
    let only = std::env::var("GALLERY_ONLY").ok();
    let wanted = |name: &str| match &only {
        Some(only) => only.split(',').any(|begins| name.starts_with(begins)),
        None => true,
    };
    let scenes = scenes().into_iter().filter(|it| wanted(&it.name));
    for scene in scenes.skip(part).step_by(PARTS) {
        let picture = headless::draw(&scene);
        let file = format!("{}.png", scene.name);
        if keep {
            picture.save(pictures.join(&file)).unwrap();
        } else if let Some(reason) = compare(&picture, &pictures.join(&file)) {
            picture.save(now.join(&file)).unwrap();
            wrong.push(format!("{}: {reason}", scene.name));
        }
    }
    assert!(
        wrong.is_empty(),
        "{}\nThe new pictures are in {}",
        wrong.join("\n"),
        now.display()
    );
}

/// A comparison that accepts everything would be worse than none.
#[test]
fn a_change_is_noticed() {
    let scene = scenes().into_iter().find(|it| it.name == "switches");
    let mut picture = headless::draw(&scene.unwrap());
    let before = picture.clone();
    assert_eq!(differing(&picture, &before), 0);
    for (_, _, pixel) in picture.enumerate_pixels_mut().take(400) {
        pixel.0[0] = pixel.0[0].wrapping_add(90);
    }
    assert_eq!(differing(&picture, &before), 400);
    // Something was drawn at all.
    let first = *before.get_pixel(0, 0);
    assert!(before.pixels().any(|pixel| *pixel != first));
}
