//! Probe: methods on &mut self, returned &mut, &mut inside a match
pub enum Mode { Browse(usize), Edit(usize, u32) }
pub struct Panel { pub mode: Mode, pub rows: Vec<u32>, pub focus: usize }
impl Panel {
    pub fn focus_next(&mut self) { if self.focus + 1 < self.rows.len() { self.focus += 1; } else { self.focus = 0; } }
    pub fn type_digit(&mut self, d: u32) { if let Mode::Edit(_, draft) = &mut self.mode { if *draft < 1000 && d < 10 { *draft = *draft * 10 + d; } } }
    pub fn focused(&mut self) -> Option<&mut u32> { if self.focus < self.rows.len() { Some(&mut self.rows[self.focus]) } else { None } }
    pub fn enter(&mut self) { match self.mode { Mode::Browse(r) => self.mode = Mode::Edit(r, 0), Mode::Edit(r, _) => self.mode = Mode::Browse(r) } }
}
