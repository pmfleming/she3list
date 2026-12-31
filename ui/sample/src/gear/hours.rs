//! Hours, which the panel writes in its own way.

/// The own way of writing hours, see [`clock`].
pub(super) const CLOCK: u32 = 1;

/// Hours, counted on past midnight.
pub(super) fn clock(hours: i64) -> String {
    format!("{:02}:00", hours.rem_euclid(24))
}
