use super::*;

#[test]
fn a_tip_gives_its_words() {
    let tip = Tip {
        text: "Drop it".into(),
        key: None,
    };
    assert_eq!(words::<Tip>(&tip), "Drop it");
}
