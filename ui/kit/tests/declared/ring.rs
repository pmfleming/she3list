use super::*;

#[test]
fn a_ring_is_only_to_be_seen() {
    adorns::<Ring>(&Ring::new(None, px(20.), px(2.), gpui::rgba(0)));
}
