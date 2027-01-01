use super::*;

/// What the key does, the button says that it stands on.
#[test]
fn small_marks_are_only_to_be_seen() {
    adorns::<Chip>(&Chip::new("D", gpui::rgba(0)));
    adorns::<Badge>(&Badge("2".into()));
}
