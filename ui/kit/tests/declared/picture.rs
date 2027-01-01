use super::*;

#[gpui::test]
fn a_picture_says_what_it_shows(cx: &mut TestAppContext) {
    let told = told(cx, |_, _| {
        let artwork = Artwork {
            cover: Cover::Sign(Sign::Play),
            hue: Hue::Sand,
            faded: true,
            name: "Example song".into(),
        };
        assert_eq!(Artwork::describe(&artwork).states, [State::Gone]);
        vec![artwork.into_any_element()]
    });
    assert_eq!(told, ["Image label=Example song description=Gone"]);
}
