//! Probe: enums with data, structs, nested match, matches!
pub enum Mode { Browse { row: usize }, Edit { row: usize, draft: u32 }, Confirm(u32), Closed }
pub enum Key { Up, Down, Enter, Escape, Digit(u8) }
pub struct Panel { pub mode: Mode, pub rows: usize, pub dirty: bool }
pub fn step(p: Panel, key: Key) -> Panel {
    let Panel { mode, rows, dirty } = p;
    match (mode, key) {
        (Mode::Browse { row }, Key::Down) if row + 1 < rows => Panel { mode: Mode::Browse { row: row + 1 }, rows, dirty },
        (Mode::Browse { row }, Key::Enter) => Panel { mode: Mode::Edit { row, draft: 0 }, rows, dirty },
        (Mode::Edit { row, draft }, Key::Digit(d)) if draft < 1000 => Panel { mode: Mode::Edit { row, draft: draft * 10 + d as u32 }, rows, dirty: true },
        (Mode::Edit { draft, .. }, Key::Enter) => Panel { mode: Mode::Confirm(draft), rows, dirty },
        (_, Key::Escape) => Panel { mode: Mode::Closed, rows, dirty: false },
        (mode, _) => Panel { mode, rows, dirty },
    }
}
pub fn is_editing(p: &Panel) -> bool { matches!(p.mode, Mode::Edit { .. }) }
