use super::*;

#[test]
fn what_is_scrolled_speaks_for_itself() {
    holds::<ScrollArea>(&ScrollArea::new("area", &ScrollHandle::new(), div()));
}
