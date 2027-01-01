use super::*;

#[test]
fn a_page_without_anything_says_so() {
    let nothing = Nothing {
        pieces: Vec::new(),
        text: Some("Nothing yet".into()),
    };
    assert_eq!(words::<Nothing>(&nothing), "Nothing yet");
}

#[test]
fn a_gauge_is_told_in_words() {
    let gauges = Gauges(vec![Gauge {
        share: Some(0.5),
        art: Art::Disk,
        value: "50%".into(),
        name: Some("Disk".into()),
        hue: Hue::Sand,
    }]);
    let gauge = Kind::Words {
        name: Some("Disk".into()),
        text: "50%".into(),
    };
    assert_eq!(Gauges::describe(&gauges).parts, [Described::new(gauge)]);
}

#[test]
fn what_gives_buttons_or_a_picture_their_place_says_nothing() {
    holds::<Shelf>(&Shelf {
        buttons: Vec::new(),
        lit: false,
        reporter: Reporter::none(),
    });
    holds::<Picked>(&Picked {
        things: Vec::new(),
        buttons: Vec::new(),
        lit: false,
        reporter: Reporter::none(),
    });
    holds::<PagePicture>(&PagePicture(div().into_any_element()));
}

#[test]
fn grey_shapes_say_nothing() {
    adorns::<StandIn>(&StandIn(Stand::Holes(1)));
    adorns::<PageBones>(&PageBones);
}
