use super::*;

fn lane(id: Id, asleep: Option<Reason>, shown: Shown) -> LaneData {
    LaneData {
        id,
        name: format!("Idle {id}").into(),
        value: "30 min, 2 h".into(),
        asleep,
        sign: Sign::Cell,
        shown,
    }
}

fn handles() -> Handles {
    let handle = |at, name: &'static str| Handle {
        at,
        name: name.into(),
        invalid: false,
        editing: false,
    };
    Handles {
        ruler: Ruler {
            stops: &[(0, 0.), (60, 50.)],
            last: (600, 90.),
        },
        parts: [Hue::Sage, Hue::Lilac, Hue::Teal].map(|hue| (Sign::Clock, hue.rgba())),
        first: handle(30, "30 min"),
        second: Some(handle(120, "2 h")),
        aside: None,
    }
}

/// Also when it is the same as another line, and only its edge is drawn.
#[gpui::test]
fn a_line_with_two_handles_is_one_value(cx: &mut TestAppContext) {
    let same = || Some(because!("Same as on battery").into());
    let said = Lane::describe(&lane(1, same(), Shown::Empty(Sign::Linked)));
    assert_eq!(said.asleep, same());
    assert_eq!(said.reports, Reports::Press(Part::Field(1, Spot::Whole)));
    let tracks: Vec<_> = said.parts.iter().map(|it| it.reports).collect();
    assert_eq!(tracks, [Reports::Picture(1)]);
    assert_eq!(said.states, []);
    let mut edited = handles();
    edited.first.editing = true;
    let edited = lane(1, None, Shown::Handles(Box::new(edited)));
    assert_eq!(Lane::describe(&edited).states, [State::Editing]);
    let told = told(cx, move |reporter, _| {
        let all = [
            lane(1, None, Shown::Handles(Box::new(handles()))),
            lane(2, same(), Shown::Empty(Sign::Linked)),
        ];
        let all = all.map(|it| Lane::new(it, reporter).into_any_element());
        all.into()
    });
    assert_eq!(
        told,
        [
            "Slider label=Idle 1 value=30 min, 2 h",
            "Slider label=Idle 2 value=30 min, 2 h description=Same as on battery",
        ]
    );
}
