use super::*;

#[test]
fn a_sheet_and_its_cards_give_their_words() {
    let card = SheetCard {
        mark: None,
        title: "Keys".into(),
        content: Vec::new(),
        text: Some("They light up".into()),
    };
    assert_eq!(words::<SheetCard>(&card), "Keys: They light up");
    let sheet = Sheet {
        title: "All keys".into(),
        columns: Vec::new(),
    };
    assert_eq!(words::<Sheet>(&sheet), "All keys");
}
