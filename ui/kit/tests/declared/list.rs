use super::*;

#[test]
fn a_list_counts_its_rows_and_not_its_headings() {
    let plain = |id| Item::Row(RowData::new(id, Art::Disk, Hue::Sand, "Example disk"));
    let items = vec![Item::Heading("Near by".into(), None), plain(1), plain(2)];
    let list = List::new(items, &ScrollHandle::new(), &Reporter::none());
    assert_eq!(List::describe(&list).kind, Kind::List { count: 2 });
    let heading = Heading {
        name: "Near by".into(),
        count: None,
        busy: true,
    };
    assert_eq!(Heading::describe(&heading).states, [State::Busy]);
}
