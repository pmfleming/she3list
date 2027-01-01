use std::collections::{HashMap, HashSet};

use proptest::prelude::*;

use super::*;

/// As lines of JSON use it.
type Machine = super::Machine;

fn up(machine: &mut Machine, now: u64) {
    assert!(machine.connects(now));
    machine.connected(now, &mut Vec::new());
}

fn limits() -> Limits {
    Limits {
        in_flight: 2,
        waiting: 4,
        waiting_bytes: 100,
        ..Limits::default()
    }
}

#[test]
fn pauses_grow_to_a_limit_and_start_anew_after_a_steady_connection() {
    let mut machine = Machine::new(Limits::default());
    let mut now = 0;
    let mut pauses = Vec::new();
    for _ in 0..10 {
        // It takes the connection and ends it at once.
        up(&mut machine, now);
        machine.lost(now, Why::Closed, &mut Vec::new());
        let next = machine.next_wake().unwrap();
        assert!(!machine.connects(next - 1));
        pauses.push(next - now);
        now = next;
    }
    assert_eq!(
        pauses,
        [100, 200, 400, 800, 1600, 3200, 6400, 10_000, 10_000, 10_000]
    );
    up(&mut machine, now);
    now += Limits::default().steady;
    machine.lost(now, Why::Closed, &mut Vec::new());
    assert_eq!(machine.next_wake(), Some(now + 100));
}

#[test]
fn hurrying_helps_and_cannot_spin() {
    let mut machine = Machine::new(Limits::default());
    let mut attempts = 0;
    for now in 0..10_000 {
        machine.hurry(now);
        if machine.connects(now) {
            attempts += 1;
            machine.lost(now, Why::NotRunning, &mut Vec::new());
        }
    }
    assert!((38..=42).contains(&attempts), "{attempts} in ten seconds");
}

#[test]
fn a_failed_attempt_is_told_once() {
    let mut machine = Machine::new(Limits::default());
    let mut words = Vec::new();
    for _ in 0..5 {
        let now = machine.next_wake().unwrap();
        assert!(machine.connects(now));
        machine.lost(now, Why::NotRunning, &mut words);
    }
    assert_eq!(words, [Word::Presence(Presence::Away(Why::NotRunning))]);
}

#[test]
fn requests_wait_for_the_first_attempt_only() {
    let mut machine = Machine::new(limits());
    assert_eq!(machine.call(CallId(1), 1, 1_000), Ok(()));
    assert!(machine.connects(0));
    assert_eq!(machine.call(CallId(2), 1, 1_000), Ok(()));
    let mut words = Vec::new();
    machine.lost(0, Why::NotRunning, &mut words);
    let away = NotSent::Away(Why::NotRunning);
    assert_eq!(
        words,
        [
            Word::NotSent(CallId(1), away.clone()),
            Word::NotSent(CallId(2), away.clone()),
            Word::Presence(Presence::Away(Why::NotRunning)),
        ]
    );
    assert_eq!(machine.call(CallId(3), 1, 1_000), Err(away));
}

#[test]
fn what_is_out_and_what_waits_has_limits() {
    let mut machine = Machine::new(limits());
    up(&mut machine, 0);
    for id in 0..4 {
        machine.call(CallId(id), 10, 1_000).unwrap();
    }
    assert_eq!(machine.call(CallId(9), 10, 1_000), Err(NotSent::Busy));
    assert_eq!(machine.next_request(0), Some(Request::Call(CallId(0))));
    assert_eq!(machine.next_request(0), Some(Request::Call(CallId(1))));
    assert_eq!(machine.next_request(0), None);
    // The daemon still works on it, so its place stays taken.
    machine.let_go(CallId(0));
    assert_eq!(machine.next_request(0), None);
    assert!(!machine.answered(CallId(0)), "nobody waits");
    assert_eq!(machine.next_request(0), Some(Request::Call(CallId(2))));
    // By their size: one waits with 10 bytes.
    assert_eq!(machine.call(CallId(5), 91, 1_000), Err(NotSent::Busy));
    assert_eq!(machine.call(CallId(6), 90, 1_000), Ok(()));
}

#[test]
fn a_deadline_tells_whether_it_was_sent() {
    let mut machine = Machine::new(Limits {
        in_flight: 1,
        ..limits()
    });
    up(&mut machine, 0);
    machine.call(CallId(1), 1, 50).unwrap();
    machine.call(CallId(2), 1, 60).unwrap();
    machine.next_request(0).unwrap();
    assert_eq!(machine.next_wake(), Some(50));
    let mut words = Vec::new();
    machine.tick(49, &mut words);
    assert_eq!(words, []);
    machine.tick(60, &mut words);
    assert_eq!(
        words,
        [
            Word::Unknown(CallId(1), Unknown::TimedOut),
            Word::NotSent(CallId(2), NotSent::TimedOut),
        ]
    );
    assert!(!machine.answered(CallId(1)), "too late");
}

#[test]
fn a_subscription_nobody_wants_any_more_is_cancelled() {
    let mut machine = Machine::new(limits());
    up(&mut machine, 0);
    let streams = || vec!["s".to_owned()];
    machine.subscribe(SubId(1), streams());
    machine.subscribe(SubId(2), streams());
    machine.subscribe(SubId(3), streams());
    machine.unsubscribe(SubId(3));
    let Some(Request::Subscribe(first, _)) = machine.next_request(0) else {
        panic!();
    };
    let Some(Request::Subscribe(second, _)) = machine.next_request(0) else {
        panic!();
    };
    assert_eq!(machine.next_request(0), None, "the third was never sent");
    // One before the daemon answers, one after.
    machine.unsubscribe(SubId(1));
    assert_eq!(machine.accepted(first, "a".into()), None);
    assert_eq!(machine.accepted(second, "b".into()), Some(SubId(2)));
    assert_eq!(machine.event(Some("a"), "s"), []);
    assert_eq!(machine.event(Some("b"), "s"), [SubId(2)]);
    assert_eq!(machine.event(None, "s"), [SubId(2)]);
    assert_eq!(machine.event(None, "t"), []);
    machine.unsubscribe(SubId(2));
    let mut names = Vec::new();
    while let Some(Request::Cancel(id, name)) = machine.next_request(0) {
        assert_eq!(machine.refused(0, id), None);
        names.push(name);
    }
    assert_eq!(names, ["b", "a"]);
}

#[test]
fn another_build_is_tried_again_only_when_it_is_another_daemon() {
    let mut machine = Machine::new(Limits::default());
    let why = Why::Mismatch(shelllist_daemon_core::socket::Mismatch::OtherBuild);
    for now in [0, 5_000] {
        assert!(machine.connects(now));
        machine.lost(now, why.clone(), &mut Vec::new());
        assert_eq!(machine.next_wake(), None);
        assert!(!machine.connects(now + 1_000_000) && !machine.connects(u64::MAX));
        let away = NotSent::Away(why.clone());
        assert_eq!(machine.call(CallId(1), 1, u64::MAX), Err(away));
        machine.hurry(now);
        assert_eq!(machine.next_wake(), None, "asking does not change it");
        machine.another(5_000);
    }
    assert_eq!(
        machine.next_wake(),
        Some(5_000 + HASTE),
        "and it cannot spin"
    );
}

#[test]
fn a_refused_subscription_is_asked_for_ever_more_rarely() {
    let mut machine = Machine::new(Limits::default());
    up(&mut machine, 0);
    machine.subscribe(SubId(1), vec!["s".into()]);
    let mut now = 0;
    let mut pauses = Vec::new();
    for _ in 0..8 {
        let Some(Request::Subscribe(id, _)) = machine.next_request(now) else {
            panic!();
        };
        assert_eq!(machine.refused(now, id), Some(SubId(1)));
        assert_eq!(machine.next_request(now), None);
        let next = machine.next_wake().unwrap();
        pauses.push((next - now) / 1_000);
        now = next;
        machine.tick(now, &mut Vec::new());
    }
    assert_eq!(pauses, [1, 2, 4, 8, 16, 32, 60, 60]);
}

#[test]
fn a_daemon_that_never_answers_a_subscription_is_given_up() {
    let mut machine = Machine::new(Limits::default());
    up(&mut machine, 0);
    machine.subscribe(SubId(1), vec!["s".into()]);
    machine.next_request(5).unwrap();
    let end = 5 + Limits::default().patience;
    assert_eq!(machine.next_wake(), Some(end));
    assert!(!machine.gives_up(end - 1));
    assert!(machine.gives_up(end));
}

#[test]
fn another_version_is_waited_out_without_a_timer() {
    let mut machine = Machine::new(limits());
    up(&mut machine, 0);
    machine.subscribe(SubId(1), vec!["s".into()]);
    machine.call(CallId(1), 1, 100).unwrap();
    while machine.next_request(0).is_some() {}
    let why = Why::OtherApi {
        protocol: "x".into(),
        version: 9,
    };
    let mut words = Vec::new();
    machine.foreign(1, why.clone(), &mut words);
    assert_eq!(
        words,
        [
            Word::Unknown(CallId(1), Unknown::Lost(why.clone())),
            Word::Presence(Presence::Away(why.clone())),
        ]
    );
    assert_eq!(machine.next_wake(), None);
    assert_eq!(machine.next_request(1), None);
    assert_eq!(
        machine.call(CallId(2), 1, 100),
        Err(NotSent::Away(why.clone()))
    );
    machine.lost(50_000, Why::Closed, &mut words);
    assert_eq!(machine.next_wake(), Some(50_100));
}

/// One step of the random play. Numbers choose among what is there.
#[derive(Debug, Clone)]
enum Step {
    Call {
        bytes: usize,
        patience: u64,
    },
    LetGo(usize),
    Subscribe,
    Unsubscribe(usize),
    Hurry,
    Write,
    /// The daemon answers something it has, in any order.
    Answer(usize),
    /// It answers what it does not have: from an old connection, or invented.
    Nonsense(u64),
    Accept(usize),
    Refuse(usize),
    /// Of one that was accepted, or was asked for and not yet accepted.
    Cut(usize, bool),
    Hold(usize, bool),
    ReadOn(usize),
    End(usize, bool),
    Finish(usize, bool),
    Fail,
    Foreign,
    Pass(u64),
}

fn step() -> impl Strategy<Value = Step> {
    prop_oneof![
        6 => (0_usize..60, 0_u64..5_000).prop_map(|(bytes, patience)| Step::Call { bytes, patience }),
        2 => any::<usize>().prop_map(Step::LetGo),
        2 => Just(Step::Subscribe),
        1 => any::<usize>().prop_map(Step::Unsubscribe),
        1 => Just(Step::Hurry),
        8 => Just(Step::Write),
        6 => any::<usize>().prop_map(Step::Answer),
        1 => (0_u64..60).prop_map(Step::Nonsense),
        3 => any::<usize>().prop_map(Step::Accept),
        1 => any::<usize>().prop_map(Step::Refuse),
        1 => any::<(usize, bool)>().prop_map(|(which, early)| Step::Cut(which, early)),
        2 => any::<(usize, bool)>().prop_map(|(which, early)| Step::Hold(which, early)),
        2 => any::<usize>().prop_map(Step::ReadOn),
        1 => any::<(usize, bool)>().prop_map(|(which, early)| Step::End(which, early)),
        1 => any::<(usize, bool)>().prop_map(|(which, early)| Step::Finish(which, early)),
        1 => Just(Step::Fail),
        1 => Just(Step::Foreign),
        6 => (0_u64..3_000).prop_map(Step::Pass),
    ]
}

/// The machine with everybody around it: callers, the daemon and the driver.
struct Play {
    machine: Machine,
    now: u64,
    last: u64,
    /// Who waits, until when, and whether it was written.
    open: HashMap<CallId, (u64, bool)>,
    subs: HashMap<SubId, Option<String>>,
    /// What the daemon of this connection has.
    has: Vec<CallId>,
    asked: Vec<ControlId>,
    /// For those of them that ask for a subscription, whose it is.
    whose: HashMap<ControlId, SubId>,
    /// The names of the subscriptions that it has.
    names: HashSet<String>,
    held: Vec<SubId>,
    connected: bool,
}

impl Play {
    fn new() -> Self {
        Self {
            machine: Machine::new(limits()),
            now: 0,
            last: 0,
            open: HashMap::new(),
            subs: HashMap::new(),
            has: Vec::new(),
            asked: Vec::new(),
            whose: HashMap::new(),
            names: HashSet::new(),
            held: Vec::new(),
            connected: false,
        }
    }

    fn id(&mut self) -> u64 {
        self.last += 1;
        self.last
    }

    /// Everybody who is told must still be waiting, and is told the truth.
    fn hear(&mut self, words: Vec<Word>) {
        for word in words {
            match word {
                Word::NotSent(id, why) => {
                    let (deadline, sent) = self.open.remove(&id).expect("told twice");
                    assert!(!sent, "{id:?} was sent");
                    assert!(why != NotSent::TimedOut || deadline <= self.now);
                }
                Word::Unknown(id, why) => {
                    let (deadline, sent) = self.open.remove(&id).expect("told twice");
                    assert!(sent, "{id:?} was not sent");
                    assert!(why != Unknown::TimedOut || deadline <= self.now);
                }
                Word::Presence(presence) => assert_eq!(&presence, self.machine.presence()),
            }
        }
    }

    fn gone(&mut self) {
        self.connected = false;
        self.has.clear();
        self.asked.clear();
        self.whose.clear();
        self.names.clear();
        self.held.clear();
        self.subs.values_mut().for_each(|it| *it = None);
    }

    fn lose(&mut self) {
        let mut words = Vec::new();
        self.machine.lost(self.now, Why::Closed, &mut words);
        self.hear(words);
        self.gone();
        assert!(self.open.is_empty(), "somebody waits for a lost connection");
        let next = self.machine.next_wake().unwrap();
        assert!(next > self.now, "no pause");
        assert!(next <= self.now + Limits::default().longest_pause);
    }

    fn write(&mut self) -> bool {
        let Some(request) = self.machine.next_request(self.now) else {
            return false;
        };
        assert!(self.connected);
        match request {
            Request::Call(id) => {
                let (_, sent) = self.open.get_mut(&id).expect("nobody waits for it");
                assert!(!std::mem::replace(sent, true), "sent twice");
                self.has.push(id);
                assert!(self.has.len() <= limits().in_flight);
            }
            Request::Subscribe(id, wanted) => {
                let sub = SubId(wanted[1].parse().unwrap());
                assert!(!self.held.contains(&sub), "its reader has not read on");
                self.whose.insert(id, sub);
                self.ask(id);
            }
            Request::Cancel(id, name) => {
                assert!(self.names.remove(&name), "cancelled twice, or never there");
                self.ask(id);
            }
        }
        true
    }

    fn ask(&mut self, id: ControlId) {
        assert!(!self.asked.contains(&id));
        self.asked.push(id);
        assert!(self.asked.len() <= CONTROLS);
    }

    /// One of the subscriptions that the daemon knows: with its control if it is early, and
    /// without if it was accepted, and its name. Afterwards it has none.
    fn known(&mut self, which: usize, early: bool) -> Option<(SubId, Option<ControlId>, String)> {
        if early {
            let whose = |id: &ControlId| self.whose.contains_key(id);
            let asked: Vec<_> = self.asked.iter().copied().filter(whose).collect();
            let id = *asked.get(which.checked_rem(asked.len())?)?;
            self.asked.retain(|it| *it != id);
            return Some((self.whose[&id], Some(id), format!("name-{}", id.0)));
        }
        let mut on: Vec<_> = (self.subs.iter())
            .filter_map(|(id, name)| Some((*id, name.clone()?)))
            .collect();
        on.sort();
        let (id, name) = on.get(which.checked_rem(on.len())?)?.clone();
        self.subs.insert(id, None);
        Some((id, None, name))
    }

    /// What the driver does by itself, up to `end`.
    fn pass(&mut self, end: u64) {
        let mut turns = 0;
        loop {
            let mut words = Vec::new();
            self.machine.tick(self.now, &mut words);
            self.hear(words);
            if self.machine.gives_up(self.now) {
                self.lose();
            }
            if self.machine.connects(self.now) {
                let mut words = Vec::new();
                self.machine.connected(self.now, &mut words);
                self.hear(words);
                self.connected = true;
            }
            // Written at once when nothing keeps it, so what is left is in the future.
            while self.write() {}
            let next = self.machine.next_wake();
            assert!(next.is_none_or(|it| it > self.now), "it spins");
            match next {
                Some(next) if next <= end => self.now = next,
                _ => break,
            }
            turns += 1;
            assert!(turns < 10_000, "it spins");
        }
        self.now = end;
    }

    fn play(&mut self, step: Step) {
        match step {
            Step::Call { bytes, patience } => {
                let id = CallId(self.id());
                let deadline = self.now + patience;
                if self.machine.call(id, bytes, deadline).is_ok() {
                    self.open.insert(id, (deadline, false));
                }
            }
            Step::LetGo(which) => {
                let mut ids: Vec<_> = self.open.keys().copied().collect();
                ids.sort();
                if !ids.is_empty() {
                    let id = ids[which % ids.len()];
                    self.open.remove(&id);
                    self.machine.let_go(id);
                }
            }
            Step::Subscribe => {
                let id = SubId(self.id());
                self.subs.insert(id, None);
                self.machine
                    .subscribe(id, vec!["s".into(), id.0.to_string()]);
            }
            Step::Unsubscribe(which) => {
                let mut ids: Vec<_> = self.subs.keys().copied().collect();
                ids.sort();
                if !ids.is_empty() {
                    let id = ids[which % ids.len()];
                    let name = self.subs.remove(&id).unwrap();
                    self.machine.unsubscribe(id);
                    self.held.retain(|it| *it != id);
                    assert_eq!(self.machine.event(name.as_deref().or(Some("?")), "s"), []);
                }
            }
            Step::Hurry => self.machine.hurry(self.now),
            Step::Write => {
                self.write();
            }
            Step::Answer(which) if !self.has.is_empty() => {
                let id = self.has.remove(which % self.has.len());
                assert_eq!(self.machine.answered(id), self.open.remove(&id).is_some());
            }
            Step::Nonsense(id) => {
                if !self.has.contains(&CallId(id)) {
                    assert!(!self.machine.answered(CallId(id)));
                }
            }
            Step::Accept(which) if !self.asked.is_empty() => {
                let id = self.asked.remove(which % self.asked.len());
                let name = format!("name-{}", id.0);
                // Without this it answers a cancellation, and the name means nothing.
                if self.whose.contains_key(&id) {
                    self.names.insert(name.clone());
                } else {
                    assert_eq!(self.machine.refused(self.now, id), None);
                    return;
                }
                if let Some(sub) = self.machine.accepted(id, name.clone()) {
                    assert_eq!(self.machine.event(Some(&name), "s"), [sub]);
                    let before = self.subs.insert(sub, Some(name));
                    assert_eq!(before, Some(None), "it had one already");
                }
            }
            Step::Refuse(which) if !self.asked.is_empty() => {
                let id = self.asked.remove(which % self.asked.len());
                self.machine.refused(self.now, id);
            }
            Step::Cut(which, early) => {
                if let Some((sub, control, name)) = self.known(which, early) {
                    self.names.insert(name.clone());
                    self.machine.cut(self.now, sub, control, name);
                }
            }
            Step::Hold(which, early) => {
                if let Some((sub, control, name)) = self.known(which, early) {
                    self.names.insert(name.clone());
                    self.machine.hold(sub, control, name);
                    if self.subs.contains_key(&sub) {
                        self.held.push(sub);
                    }
                }
            }
            Step::ReadOn(which) if !self.held.is_empty() => {
                let sub = self.held.remove(which % self.held.len());
                assert!(self.machine.read_on(sub));
                assert!(!self.machine.read_on(sub));
            }
            Step::End(which, early) => {
                if let Some((sub, control, name)) = self.known(which, early) {
                    self.names.remove(&name);
                    self.machine.ended(self.now, sub, control);
                }
            }
            Step::Finish(which, early) => {
                if let Some((sub, control, name)) = self.known(which, early) {
                    self.names.remove(&name);
                    self.machine.finished(sub, control);
                    self.subs.remove(&sub);
                }
            }
            Step::Fail if self.connected => self.lose(),
            Step::Foreign if self.connected => {
                let why = Why::OtherApi {
                    protocol: "x".into(),
                    version: 9,
                };
                let mut words = Vec::new();
                self.machine.foreign(self.now, why, &mut words);
                self.hear(words);
                self.gone();
                self.connected = true;
                assert!(self.open.is_empty());
            }
            Step::Pass(time) => self.pass(self.now + time),
            _ => {}
        }
        assert!(self.machine.waiting.len() <= limits().waiting);
        let waiting = self.machine.waiting.iter();
        let bytes: usize = waiting.map(|id| self.machine.calls[id].bytes).sum();
        assert_eq!(self.machine.waiting_bytes, bytes);
        assert_eq!(self.machine.calls.len(), self.open.len());
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(2_000))]

    /// Whatever the order of answers, events, losses and cancellations.
    #[test]
    fn nobody_waits_for_ever_and_nobody_gets_what_is_not_theirs(
        steps in prop::collection::vec(step(), 0..150),
    ) {
        let mut play = Play::new();
        for step in steps {
            play.play(step);
        }
        // The daemon says nothing more. Every deadline was under five seconds.
        play.pass(play.now + 5_000);
        prop_assert!(play.open.is_empty(), "somebody waits for ever: {:?}", play.open);

        // A good daemon comes. Every subscription that is left gets a name.
        if play.connected {
            play.lose();
        }
        play.pass(play.now + Limits::default().longest_pause);
        while !play.asked.is_empty() {
            play.play(Step::Accept(0));
            play.pass(play.now);
        }
        prop_assert!(play.subs.values().all(Option::is_some));
        // And it has no other that nobody wants.
        let wanted: HashSet<_> = play.subs.values().flatten().cloned().collect();
        prop_assert_eq!(play.names, wanted);
    }
}
