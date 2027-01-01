use super::*;

#[gpui::test]
fn a_chart_says_what_it_shows(cx: &mut TestAppContext) {
    let told = told(cx, |reporter, _| {
        let chart = ChartData {
            id: 1,
            name: "Warmth".into(),
            value: "12 to 19 degrees".into(),
            points: Vec::new(),
            across: (0., 1.),
            up: None,
            least: 0.,
            guides: Vec::new(),
            below: Vec::new(),
            colours: Vec::new(),
            filled: false,
            told: Vec::new(),
            marker: None,
        };
        let chart = Chart::new(chart, reporter);
        vec![div().h(px(80.)).child(chart).into_any_element()]
    });
    assert_eq!(told, ["Image label=Warmth value=12 to 19 degrees"]);
}

#[test]
fn a_drawing_says_nothing_and_what_is_fitted_speaks_for_itself() {
    adorns::<Drawing>(&Drawing::new(Vec::new()));
    holds::<Fitted>(&Fitted::new((10., 10.), |_, _, _| div().into_any_element()));
}
