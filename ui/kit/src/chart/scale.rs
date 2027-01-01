//! From values to pixels and back.
//!
//! No component: it holds values as places.

/// A measure: two values, and the pixels they lie on. The first pixel may be the
/// larger one, as on a measure that goes up.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Scale {
    values: (f64, f64),
    pixels: (f32, f32),
}

impl Scale {
    /// `values.0` lies on `pixels.0` and `values.1` on `pixels.1`. Two equal values are
    /// taken for one that is 1 long.
    pub fn new(values: (f64, f64), pixels: (f32, f32)) -> Self {
        let (from, to) = values;
        let to = if to == from { from + 1. } else { to };
        Self {
            values: (from, to),
            pixels,
        }
    }

    /// Where a value lies. Also outside the two ends.
    pub fn at(&self, value: f64) -> f32 {
        let (from, to) = self.values;
        let (start, end) = self.pixels;
        let share = (value - from) / (to - from);
        (f64::from(start) + share * f64::from(end - start)) as f32
    }

    /// The value that lies there.
    pub fn value(&self, pixel: f32) -> f64 {
        let (from, to) = self.values;
        let (start, end) = self.pixels;
        if end == start {
            return from;
        }
        let share = f64::from(pixel - start) / f64::from(end - start);
        from + share * (to - from)
    }

    /// How many pixels one unit takes. Below 0 where the pixels go the other way.
    pub fn step(&self) -> f32 {
        self.at(self.values.0 + 1.) - self.at(self.values.0)
    }
}

/// The lowest and the highest of some values.
pub fn extent(values: impl IntoIterator<Item = f64>) -> Option<(f64, f64)> {
    let mut extent: Option<(f64, f64)> = None;
    for value in values.into_iter().filter(|value| value.is_finite()) {
        let (low, high) = extent.unwrap_or((value, value));
        extent = Some((low.min(value), high.max(value)));
    }
    extent
}

/// The same measure, but at least `least` long, so that a small change does not look
/// like a large one. It grows on both sides alike.
pub fn at_least((low, high): (f64, f64), least: f64) -> (f64, f64) {
    let more = (least - (high - low)).max(0.) / 2.;
    (low - more, high + more)
}

/// A round step, 1, 2 or 5 times a power of ten, that divides the measure into no more
/// than `most` pieces.
pub fn round_step((low, high): (f64, f64), most: usize) -> f64 {
    let span = high - low;
    if span <= 0. || !span.is_finite() || most == 0 {
        return 1.;
    }
    let raw = span / most as f64;
    let ten = 10f64.powf(raw.log10().floor());
    let steps = [1., 2., 5., 10.].map(|by| by * ten);
    // A hair of room, for a third of 3 is not quite 1.
    (steps.into_iter())
        .find(|step| *step >= raw * (1. - 1e-9))
        .unwrap_or(10. * ten)
}

/// The multiples of `step`, counted from `zero`, that lie on the measure.
pub fn ticks((low, high): (f64, f64), step: f64, zero: f64) -> Vec<f64> {
    /// Nobody can read more.
    const MOST: usize = 500;
    if step <= 0. || !step.is_finite() {
        return Vec::new();
    }
    let first = ((low - zero) / step - 1e-9).ceil();
    (0..MOST)
        .map(|n| zero + (first + n as f64) * step)
        .take_while(|tick| *tick <= high + step * 1e-9)
        .collect()
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    proptest! {
        /// `chart.scale.back`
        #[test]
        fn a_place_leads_back_to_its_value(
            from in -1e7..1e7f64, span in 1e-2..1e6f64, start in -500.0..500f32,
            length in 10.0..2000f32, up in any::<bool>(), share in -0.2..1.2f64,
        ) {
            let pixels = if up { (start + length, start) } else { (start, start + length) };
            let scale = Scale::new((from, from + span), pixels);
            let value = from + share * span;
            let back = scale.value(scale.at(value));
            // A thousandth of a pixel.
            let pixel = span / f64::from(length);
            prop_assert!((back - value).abs() <= pixel * 1e-2 + 1e-9, "{value} came back as {back}");
            let (a, b) = (scale.at(from), scale.at(from + span));
            prop_assert!((a - pixels.0).abs() < 1e-2 && (b - pixels.1).abs() < 1e-2);
        }

        #[test]
        fn the_step_is_round_and_just_large_enough(
            low in -1e4..1e4f64, span in 1e-3..1e5f64, most in 1..12usize,
        ) {
            let step = round_step((low, low + span), most);
            prop_assert!(span / step <= most as f64 * (1. + 1e-6));
            let digit = step / 10f64.powf(step.log10().floor());
            let round = [1., 2., 5., 10.].iter().any(|it| (digit - it).abs() < 1e-6);
            prop_assert!(round, "{step}");
            // The next smaller one is too small.
            prop_assert!(span / (step / 2.5) > most as f64 * (1. - 1e-6));
        }

        #[test]
        fn every_tick_is_on_the_measure(
            low in -1e4..1e4f64, span in 1e-2..1e3f64, zero in -50.0..50f64,
        ) {
            let step = round_step((low, low + span), 8);
            let ticks = ticks((low, low + span), step, zero);
            let near = step * 1e-6;
            prop_assert!(ticks.iter().all(|it| *it >= low - near && *it <= low + span + near));
            prop_assert!(ticks.windows(2).all(|it| (it[1] - it[0] - step).abs() < near));
            // None is left out at either end.
            if let (Some(first), Some(last)) = (ticks.first(), ticks.last()) {
                prop_assert!(first - step < low + near && last + step > low + span - near);
            } else {
                prop_assert!(span < step * (1. + 1e-6));
            }
        }
    }

    #[test]
    fn a_flat_measure_is_widened() {
        assert_eq!(at_least((5., 5.), 10.), (0., 10.));
        assert_eq!(at_least((0., 20.), 10.), (0., 20.));
        assert_eq!(extent([3., f64::NAN, -1.]), Some((-1., 3.)));
        assert_eq!(extent([]), None);
    }
}
