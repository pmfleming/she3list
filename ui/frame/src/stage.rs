//! One picture with fields and buttons on it. When there is less room than it was drawn for
//! it gets smaller as a whole, so that everything on it stays in sight.

use gpui::{AnyElement, App, IntoElement as _, ParentElement as _, Styled as _, Window, div, px};
use kit::button::Place;
use kit::chart::Fitted;
use kit::seam::Reporter;
use kit::tokens::space;

use crate::looks::{Commands, Looks, StageLook};
use crate::view::PanelView;

impl<P: Looks> PanelView<P> {
    /// See [`crate::looks::Block::Stage`].
    pub(crate) fn stage(&self, stage: StageLook, reporter: &Reporter, cx: &App) -> AnyElement {
        let commands = Commands {
            data: &|id| self.button_of(id),
            lit: self.engine.keys_are_lit(),
            reporter,
        };
        let ground = self.panel.scene(&self.engine, &commands, cx);
        let fields: Vec<_> = (stage.fields.into_iter())
            .filter_map(|(id, place)| {
                let at = self.engine.view().field_place(id, false)?;
                let seen = self.engine.field_seen(at);
                seen.then(|| (place, self.field(at, reporter, cx)))
            })
            .collect();
        let buttons: Vec<_> = (stage.buttons.into_iter())
            .filter_map(|(id, place)| {
                let button = commands.button(id, Place::Seat)?;
                let middle = div().flex().items_start().justify_center().child(button);
                Some((place, middle.into_any_element()))
            })
            .collect();
        let draw = move |by: f32, _: &mut Window, _: &mut App| {
            let placed = fields.into_iter().chain(buttons).map(|(place, it)| {
                let [x, y, wide, high] = place.map(|side| px(side * by));
                div().absolute().left(x).top(y).w(wide).h(high).child(it)
            });
            div()
                .relative()
                .size_full()
                .child(div().absolute().inset_0().child(ground))
                .children(placed)
                .into_any_element()
        };
        div()
            .flex_1()
            .min_h_0()
            .w_full()
            // As far from what is above and below as cards are.
            .pt(space::HAIR)
            .pb(space::GAP)
            .child(Fitted::new(stage.size, draw))
            .into_any_element()
    }
}
