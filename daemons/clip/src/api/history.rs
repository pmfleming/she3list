//! One observation barrier for the pages of the history and for what is told about it.
//! Revisions of the history are compared for equality, never sorted as delivery counters.

#[derive(Default)]
pub(super) struct Clock {
    token: Option<u64>,
    revision: u64,
}
impl Clock {
    pub fn observe(&mut self, token: u64) -> u64 {
        if self.token != Some(token) {
            self.token = Some(token);
            self.revision += 1;
        }
        self.revision
    }
    pub fn invalidate(&mut self) {
        self.token = None;
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn tokens_are_not_counters_and_outages_require_a_new_observation() {
        let mut clock = Clock::default();
        assert_eq!(clock.observe(100), 1);
        assert_eq!(clock.observe(2), 2);
        assert_eq!(clock.observe(2), 2);
        clock.invalidate();
        assert_eq!(clock.observe(2), 3);
    }
}
