//! The components of the kit and the scenes of the gallery belong together.

use std::collections::BTreeSet;

use kit::declare::components;

#[test]
fn every_component_has_a_scene() {
    let scenes = gallery::scenes().into_iter();
    let scenes: BTreeSet<_> = scenes.map(|it| it.name.to_string()).collect();
    let mut wrong = Vec::new();
    for it in components() {
        let (file, name) = (it.file(), it.type_name());
        if it.scenes.is_empty() {
            wrong.push(format!(
                "ui/kit/src/{file}: `{name}` names no scene. Show it in a scene of \
                 ui/gallery/src/scenes.rs, and name that in its `SCENES`."
            ));
        }
        for scene in it.scenes.iter().filter(|it| !scenes.contains(**it)) {
            wrong.push(format!(
                "ui/kit/src/{file}: `{name}` names the scene {scene:?}, which is not in the \
                 gallery. Name one that `nix run .#gallery` lists, or add it to `scenes()` in \
                 ui/gallery/src/scenes.rs."
            ));
        }
    }
    assert!(wrong.is_empty(), "\n{}", wrong.join("\n"));
}
