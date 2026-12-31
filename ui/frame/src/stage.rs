//! One picture with several fields on it. When there is less room than it was drawn for
//! it gets smaller as a whole, so that everything on it stays in sight.

use gpui::{AnyElement, App, IntoElement as _, ParentElement as _, Styled as _, Window, div, px};
use kit::chart::Fitted;
use kit::seam::Reporter;
use kit::tokens::space;
use kit_core::core::ids::FieldId;

use crate::looks::Looks;
use crate::view::PanelView;

impl<P: Looks> PanelView<P> {
    /// See [`crate::looks::Block::Stage`].
    pub(crate) fn stage(
        &self,
        natural: (f32, f32),
        places: Vec<(FieldId, [f32; 4])>,
        reporter: &Reporter,
        cx: &App,
    ) -> AnyElement {
        let ground = self.panel.scene(&self.engine, reporter, cx);
        let fields: Vec<_> = (places.into_iter())
            .filter_map(|(id, place)| {
                let at = self.engine.view().field_place(id, false)?;
                let seen = self.engine.field_seen(at);
                seen.then(|| (place, self.field(at, reporter, cx)))
            })
            .collect();
        let draw = move |by: f32, _: &mut Window, _: &mut App| {
            let fields = fields.into_iter().map(|(place, field)| {
                let [x, y, wide, high] = place.map(|side| px(side * by));
                div().absolute().left(x).top(y).w(wide).h(high).child(field)
            });
            div()
                .relative()
                .size_full()
                .child(div().absolute().inset_0().child(ground))
                .children(fields)
                .into_any_element()
        };
        div()
            .flex_1()
            .min_h_0()
            .w_full()
            // As far from what is above and below as cards are.
            .pt(space::HAIR)
            .pb(space::GAP)
            .child(Fitted::new(natural, draw))
            .into_any_element()
    }
}
