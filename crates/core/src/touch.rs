//! Turns the panel's touch reports into mouse actions.
//!
//! One finger clicks and drags. Press and hold or a two-finger tap right-clicks, and a two-finger
//! drag scrolls.

use std::time::{Duration, Instant};

/// The touchscreen's coordinate range.
pub const SIZE: (u16, u16) = (1024, 600);

const REPORT_LEN: usize = 44;
const CONTACTS: usize = 5;
const DOUBLE_TAP_TIME: Duration = Duration::from_millis(450);
const DOUBLE_TAP_DISTANCE: u16 = 30;
const HOLD_TIME: Duration = Duration::from_millis(600);
const TWO_FINGER_TAP_TIME: Duration = Duration::from_millis(500);
/// How far a finger can move before it counts as a drag. 12 pixels is about 1.8 mm.
const SLOP: u16 = 12;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Contact {
    pub id: u8,
    pub x: u16,
    pub y: u16,
}

/// Returns the fingers on the glass, or `None` if this is not a touch report.
pub fn parse(report: &[u8]) -> Option<Vec<Contact>> {
    if report.len() < REPORT_LEN || report[0] != 1 {
        return None;
    }
    let contacts = report[1..].as_chunks::<8>().0.iter().take(CONTACTS);
    Some(
        contacts
            .filter(|c| c[0] & 1 != 0)
            .map(|c| Contact { id: c[1], x: u16::from_le_bytes([c[2], c[3]]), y: u16::from_le_bytes([c[4], c[5]]) })
            .collect(),
    )
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    /// `clicks` is 1 for a tap, 2 for a double tap, and so on.
    Down {
        x: u16,
        y: u16,
        clicks: i64,
    },
    Drag {
        x: u16,
        y: u16,
        clicks: i64,
    },
    Up {
        x: u16,
        y: u16,
        clicks: i64,
    },
    RightClick {
        x: u16,
        y: u16,
    },
    /// The pointer should be at `x`, `y`. `dx` and `dy` are how far the fingers moved.
    Scroll {
        x: u16,
        y: u16,
        dx: i32,
        dy: i32,
    },
}

#[derive(Default)]
enum Phase {
    #[default]
    Idle,
    /// One finger is down, and the gesture could still become any of them.
    Undecided {
        first: Contact,
        since: Instant,
    },
    Dragging {
        finger: Contact,
    },
    TwoFingers {
        start: Pair,
        last: Pair,
        since: Instant,
        scrolling: bool,
    },
    /// The gesture is over. Ignore everything until all fingers lift.
    Done,
}

#[derive(Clone, Copy)]
struct Pair {
    ids: (u8, u8),
    /// Both fingers' coordinates added together. Half of this is the midpoint.
    sum: (i32, i32),
}

impl Pair {
    fn new(a: Contact, b: Contact) -> Self {
        Self { ids: (a.id, b.id), sum: (i32::from(a.x) + i32::from(b.x), i32::from(a.y) + i32::from(b.y)) }
    }

    fn middle(self) -> (u16, u16) {
        ((self.sum.0 / 2) as u16, (self.sum.1 / 2) as u16)
    }

    fn moved_from(self, other: Self) -> bool {
        let limit = 2 * u32::from(SLOP);
        self.sum.0.abs_diff(other.sum.0) > limit || self.sum.1.abs_diff(other.sum.1) > limit
    }
}

#[derive(Default)]
pub struct Gestures {
    phase: Phase,
    last_tap: Option<(Instant, Contact)>,
    clicks: i64,
}

fn near(a: Contact, b: Contact, distance: u16) -> bool {
    a.x.abs_diff(b.x) <= distance && a.y.abs_diff(b.y) <= distance
}

impl Gestures {
    /// Handles a touch report.
    pub fn update(&mut self, contacts: &[Contact], now: Instant) -> Vec<Action> {
        let find = |id: u8| contacts.iter().copied().find(|c| c.id == id);
        match self.phase {
            Phase::Idle => {
                match *contacts {
                    [] => {}
                    [first] => self.phase = Phase::Undecided { first, since: now },
                    [a, b, ..] => self.phase = two_fingers(a, b, now),
                }
                vec![]
            }
            Phase::Undecided { first, since } => {
                let Some(finger) = find(first.id) else {
                    self.phase = if contacts.is_empty() { Phase::Idle } else { Phase::Done };
                    let clicks = self.count_click(first, since);
                    let Contact { x, y, .. } = first;
                    return vec![Action::Down { x, y, clicks }, Action::Up { x, y, clicks }];
                };
                if let Some(&other) = contacts.iter().find(|c| c.id != first.id) {
                    self.phase = two_fingers(finger, other, since);
                    return vec![];
                }
                if near(finger, first, SLOP) {
                    return self.tick(now);
                }
                self.phase = Phase::Dragging { finger };
                let clicks = self.count_click(first, since);
                vec![Action::Down { x: first.x, y: first.y, clicks }, Action::Drag { x: finger.x, y: finger.y, clicks }]
            }
            Phase::Dragging { finger: old } => match find(old.id) {
                None => {
                    let up = self.release();
                    self.phase = if contacts.is_empty() { Phase::Idle } else { Phase::Done };
                    up
                }
                Some(finger) if finger == old => vec![],
                Some(finger) => {
                    self.phase = Phase::Dragging { finger };
                    vec![Action::Drag { x: finger.x, y: finger.y, clicks: self.clicks }]
                }
            },
            Phase::TwoFingers { start, last, since, scrolling } => {
                let (Some(a), Some(b)) = (find(start.ids.0), find(start.ids.1)) else {
                    self.phase = if contacts.is_empty() { Phase::Idle } else { Phase::Done };
                    let (x, y) = start.middle();
                    let tapped = !scrolling && now.duration_since(since) < TWO_FINGER_TAP_TIME;
                    return if tapped { vec![Action::RightClick { x, y }] } else { vec![] };
                };
                let new = Pair::new(a, b);
                if !scrolling && !new.moved_from(start) {
                    return vec![];
                }
                let (dx, dy) = ((new.sum.0 - last.sum.0) / 2, (new.sum.1 - last.sum.1) / 2);
                // Carry any leftover half pixel into the next report.
                let last = Pair { sum: (last.sum.0 + 2 * dx, last.sum.1 + 2 * dy), ..new };
                self.phase = Phase::TwoFingers { start, last, since, scrolling: true };
                let (x, y) = start.middle();
                if (dx, dy) == (0, 0) { vec![] } else { vec![Action::Scroll { x, y, dx, dy }] }
            }
            Phase::Done => {
                if contacts.is_empty() {
                    self.phase = Phase::Idle;
                }
                vec![]
            }
        }
    }

    /// Returns when to call `tick` if no report arrives first.
    pub fn deadline(&self) -> Option<Instant> {
        match self.phase {
            Phase::Undecided { since, .. } => Some(since + HOLD_TIME),
            _ => None,
        }
    }

    /// Turns a finger that has been held still for long enough into a right-click.
    pub fn tick(&mut self, now: Instant) -> Vec<Action> {
        match self.phase {
            Phase::Undecided { first, since } if now >= since + HOLD_TIME => {
                self.phase = Phase::Done;
                vec![Action::RightClick { x: first.x, y: first.y }]
            }
            _ => vec![],
        }
    }

    /// Ends the gesture, for example because the panel was unplugged.
    pub fn release(&mut self) -> Vec<Action> {
        match std::mem::take(&mut self.phase) {
            Phase::Dragging { finger } => vec![Action::Up { x: finger.x, y: finger.y, clicks: self.clicks }],
            _ => vec![],
        }
    }

    fn count_click(&mut self, at: Contact, down: Instant) -> i64 {
        let repeat = self
            .last_tap
            .is_some_and(|(last, c)| down.duration_since(last) < DOUBLE_TAP_TIME && near(c, at, DOUBLE_TAP_DISTANCE));
        self.clicks = if repeat { self.clicks + 1 } else { 1 };
        self.last_tap = Some((down, at));
        self.clicks
    }
}

fn two_fingers(a: Contact, b: Contact, since: Instant) -> Phase {
    let pair = Pair::new(a, b);
    Phase::TwoFingers { start: pair, last: pair, since, scrolling: false }
}

#[cfg(test)]
mod tests {
    use super::*;
    use Action::*;

    fn at(id: u8, x: u16, y: u16) -> Contact {
        Contact { id, x, y }
    }

    /// Plays `(milliseconds, contacts)` steps and collects every action.
    fn play(steps: &[(u64, &[Contact])]) -> Vec<Action> {
        let (mut g, t) = (Gestures::default(), Instant::now());
        steps.iter().flat_map(|(ms, c)| g.update(c, t + Duration::from_millis(*ms))).collect()
    }

    #[test]
    fn parses_only_touching_contacts() {
        let mut r = [0; REPORT_LEN];
        r[0] = 1;
        r[1..7].copy_from_slice(&[1, 4, 0xFF, 0x03, 0x57, 0x02]);
        r[9..15].copy_from_slice(&[0, 5, 1, 0, 1, 0]);
        assert_eq!(parse(&r), Some(vec![at(4, 1023, 599)]));
        assert_eq!(parse(&r[..43]), None);
        r[0] = 2;
        assert_eq!(parse(&r), None);
    }

    #[test]
    fn tap_clicks_where_the_finger_landed() {
        let got = play(&[(0, &[at(1, 10, 10)]), (50, &[at(1, 14, 11)]), (90, &[])]);
        assert_eq!(got, [Down { x: 10, y: 10, clicks: 1 }, Up { x: 10, y: 10, clicks: 1 }]);
    }

    #[test]
    fn double_taps_count_only_when_close_and_quick() {
        let taps = [(10, 0), (15, 200), (200, 400), (200, 2000)];
        let (mut g, t) = (Gestures::default(), Instant::now());
        let clicks = taps.map(|(x, ms)| {
            g.update(&[at(1, x, 10)], t + Duration::from_millis(ms));
            match g.update(&[], t + Duration::from_millis(ms + 50))[..] {
                [Down { clicks, .. }, Up { .. }] => clicks,
                ref other => panic!("{other:?}"),
            }
        });
        assert_eq!(clicks, [1, 2, 1, 1]);
    }

    #[test]
    fn drag_starts_where_the_finger_landed_and_ignores_a_late_second_finger() {
        let got = play(&[
            (0, &[at(1, 100, 100)]),
            (30, &[at(1, 130, 100)]),
            (60, &[at(2, 500, 500), at(1, 140, 100)]),
            (90, &[at(2, 500, 500)]),
            (2000, &[at(2, 600, 500)]),
            (2100, &[]),
        ]);
        let clicks = 1;
        assert_eq!(
            got,
            [
                Down { x: 100, y: 100, clicks },
                Drag { x: 130, y: 100, clicks },
                Drag { x: 140, y: 100, clicks },
                Up { x: 140, y: 100, clicks },
            ]
        );
    }

    #[test]
    fn hold_right_clicks_once_without_a_left_click() {
        let (mut g, t) = (Gestures::default(), Instant::now());
        g.update(&[at(1, 50, 60)], t);
        assert_eq!(g.deadline(), Some(t + HOLD_TIME));
        assert_eq!(g.tick(t + HOLD_TIME / 2), []);
        assert_eq!(g.tick(t + HOLD_TIME), [RightClick { x: 50, y: 60 }]);
        assert_eq!(g.deadline(), None);
        assert_eq!(g.update(&[at(1, 300, 60)], t + HOLD_TIME * 2), []);
        assert_eq!(g.update(&[], t + HOLD_TIME * 3), []);
    }

    #[test]
    fn two_finger_tap_right_clicks_between_the_fingers() {
        let (a, b) = (at(1, 100, 100), at(2, 200, 120));
        assert_eq!(play(&[(0, &[a]), (30, &[a, b]), (120, &[b]), (140, &[])]), [RightClick { x: 150, y: 110 }]);
        assert_eq!(play(&[(0, &[a, b]), (900, &[])]), []);
    }

    #[test]
    fn two_finger_drag_scrolls_and_loses_no_movement() {
        let mut steps = vec![(0, vec![at(1, 100, 100), at(2, 200, 100)])];
        for i in 1..=51u16 {
            steps.push((u64::from(i) * 10, vec![at(1, 100, 100 + i), at(2, 200, 100)]));
        }
        steps.push((600, vec![]));
        let (mut g, t) = (Gestures::default(), Instant::now());
        let mut total = 0;
        for (ms, contacts) in &steps {
            for action in g.update(contacts, t + Duration::from_millis(*ms)) {
                let Scroll { x: 150, y: 100, dx: 0, dy } = action else { panic!("{action:?}") };
                total += dy;
            }
        }
        assert_eq!(total, 25);
    }

    #[test]
    fn release_lifts_a_drag_once() {
        let (mut g, now) = (Gestures::default(), Instant::now());
        g.update(&[at(1, 10, 10)], now);
        g.update(&[at(1, 90, 10)], now);
        assert_eq!(g.release(), [Up { x: 90, y: 10, clicks: 1 }]);
        assert_eq!(g.release(), []);
    }
}
