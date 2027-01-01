use super::*;

/// The picture has the charge, and each field on it its own value, once.
#[gpui::test]
fn a_battery_and_what_is_set_on_it_are_told_apart(cx: &mut TestAppContext) {
    let low = |asleep| {
        let place = |top: f32| Area {
            left: 10.,
            top,
            right: 30.,
            bottom: top + 20.,
        };
        GripsData {
            id: 7,
            name: "Low level".into(),
            value: "20%".into(),
            asleep,
            editing: true,
            seat: place(0.),
            places: vec![place(100.), place(200.)],
        }
    };
    let said = Grips::describe(&low(None));
    assert_eq!(said.states, [State::Editing]);
    assert_eq!(said.reports, Reports::Press(Part::Field(7, Spot::Whole)));
    let tracks: Vec<_> = said.parts.iter().map(|it| it.reports).collect();
    assert_eq!(tracks, [Reports::Places(7)]);
    let told = told(cx, move |reporter, _| {
        let vessel = VesselData {
            name: "Charge".into(),
            value: "64%".into(),
            charge: 64,
            ..VesselData::default()
        };
        let asleep = Some(because!("Nobody knows it").into());
        vec![
            Vessel::new(vessel).into_any_element(),
            Grips::new(low(asleep), reporter).into_any_element(),
        ]
    });
    assert_eq!(
        told,
        [
            "Image label=Charge value=64%",
            "Slider label=Low level value=20% description=Nobody knows it",
        ]
    );
}
