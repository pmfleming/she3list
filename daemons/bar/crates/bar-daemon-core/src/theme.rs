//! Material role generation belongs to the daemon, not the shell.
use bar_api::status::theme::{Colour, ThemeRequest, ThemeRoles};
use material_colors::{
    color::Argb,
    dynamic_color::{DynamicScheme, Variant},
    palette::TonalPalette,
};

fn colour(
    Argb {
        red, green, blue, ..
    }: Argb,
) -> Colour {
    Colour { red, green, blue }
}

pub(crate) fn resolve(ThemeRequest { seed, dark }: ThemeRequest) -> ThemeRoles {
    let Colour { red, green, blue } = seed;
    let seed = Argb::new(u8::MAX, red, green, blue);
    let scheme = DynamicScheme::by_variant(seed, &Variant::TonalSpot, dark, Some(0.0));
    // MCU JS 0.4.0's pinned 2021 spec uses tone 30 (not this port's older
    // tone 10) for light container text. Keep the established role contract.
    let container_text = |palette: &TonalPalette| colour(palette.tone(if dark { 90 } else { 30 }));
    let success = TonalPalette::from_hue_and_chroma(145.0, 36.0);
    let warning = TonalPalette::from_hue_and_chroma(85.0, 36.0);
    let of_state = |palette: &TonalPalette| colour(palette.tone(if dark { 80 } else { 40 }));
    let on_state = |palette: &TonalPalette| colour(palette.tone(if dark { 20 } else { 100 }));
    ThemeRoles {
        primary: colour(scheme.primary()),
        on_primary: colour(scheme.on_primary()),
        primary_container: colour(scheme.primary_container()),
        on_primary_container: container_text(&scheme.primary_palette),
        secondary: colour(scheme.secondary()),
        on_secondary: colour(scheme.on_secondary()),
        secondary_container: colour(scheme.secondary_container()),
        on_secondary_container: container_text(&scheme.secondary_palette),
        tertiary: colour(scheme.tertiary()),
        on_tertiary: colour(scheme.on_tertiary()),
        tertiary_container: colour(scheme.tertiary_container()),
        on_tertiary_container: container_text(&scheme.tertiary_palette),
        surface: colour(scheme.surface()),
        surface_container_lowest: colour(scheme.surface_container_lowest()),
        surface_container_low: colour(scheme.surface_container_low()),
        surface_container: colour(scheme.surface_container()),
        surface_container_high: colour(scheme.surface_container_high()),
        surface_container_highest: colour(scheme.surface_container_highest()),
        on_surface: colour(scheme.on_surface()),
        on_surface_variant: colour(scheme.on_surface_variant()),
        outline: colour(scheme.outline()),
        outline_variant: colour(scheme.outline_variant()),
        error: colour(scheme.error()),
        on_error: colour(scheme.on_error()),
        error_container: colour(scheme.error_container()),
        on_error_container: container_text(&scheme.error_palette),
        success: of_state(&success),
        on_success: on_state(&success),
        warning: of_state(&warning),
        on_warning: on_state(&warning),
    }
}

#[cfg(test)]
#[expect(
    clippy::disallowed_methods,
    reason = "the library that the colours come from wrote its roles down as JSON"
)]
mod tests {
    use super::*;
    use serde::Deserialize;
    use std::collections::BTreeMap;

    /// As the roles were written down from the library that they come from.
    #[derive(Deserialize)]
    struct Fixture {
        seed: String,
        dark: bool,
        roles: BTreeMap<String, String>,
    }

    fn read(colour: &str) -> Colour {
        Colour::new(u32::from_str_radix(&colour[1..], 16).unwrap())
    }

    /// `onPrimary` is `on_primary` here.
    fn name(role: &str) -> String {
        let letters = role.chars().flat_map(|letter| {
            let before = letter.is_uppercase().then_some('_');
            before.into_iter().chain(letter.to_lowercase())
        });
        letters.collect()
    }

    #[test]
    fn preserves_javascript_2021_roles() {
        let fixtures = include_str!("../../../test_support/theme-2021.json");
        let fixtures: Vec<Fixture> = serde_json::from_str(fixtures).unwrap();
        for Fixture { seed, dark, roles } in fixtures {
            let request = ThemeRequest {
                seed: read(&seed),
                dark,
            };
            let roles = roles
                .iter()
                .map(|(role, colour)| (name(role), read(colour)));
            let roles: BTreeMap<_, _> = roles.collect();
            assert_eq!(
                serde_json::to_value(resolve(request)).unwrap(),
                serde_json::to_value(roles).unwrap(),
                "{seed} dark={dark}"
            );
        }
    }

    #[test]
    fn the_colours_before_a_theme_was_set_are_those_of_a_seed() {
        let request = ThemeRequest {
            seed: Colour::new(0x6750a4),
            dark: false,
        };
        assert_eq!(ThemeRoles::default(), resolve(request));
    }
}
