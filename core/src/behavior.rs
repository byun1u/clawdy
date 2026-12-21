//! What the pet should be doing (docs/PROTOCOL.md §5.1, §5.3). Pure logic, no OS calls: each
//! app feeds a `World` snapshot (the time in it) every tick and gets back the base state plus a
//! reminder to play.

use crate::sessions::Wait;

const MIN: u64 = 60_000;
/// Reminder times for "waiting" (minutes after the newest reply).
const WAIT_REMINDERS: [u64; 4] = [5, 10, 20, 35];
/// "Needs permission" also reminds immediately.
const ATTN_REMINDERS: [u64; 5] = [0, 5, 10, 20, 35];
const LADDER_IDLE_MS: u64 = 35 * MIN;
const LADDER_SLEEP_MS: u64 = 50 * MIN;
const WALK_FROM_MS: u64 = 5 * MIN;
const IDLE_TO_SLEEP_MS: u64 = 10 * MIN;
pub const AWAY_MS: u64 = 5 * MIN;
const RETURN_IDLE_MS: u64 = 15 * MIN;
pub const SNOOZE_MS: u64 = 15 * MIN;
pub const BUBBLE_MS: u64 = 8_000;

#[derive(Clone, Copy, Debug, Default)]
pub struct World {
    pub now: u64,
    pub claude_running: bool,
    pub working: usize,
    pub compacting: bool,
    pub wait: Option<Wait>,
    /// Last "activity": a hook event or Claude being started.
    pub last_activity: u64,
    /// Time since the last keyboard/mouse input.
    pub user_idle_ms: u64,
    /// Reminders are skipped until then (the user opened the list).
    pub snooze_until: u64,
    /// The pet is not seen now: a full-screen app covers the bar it lives on (PROTOCOL §5.3).
    /// A reminder that is due waits for the pet to be seen again.
    pub unseen: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    /// Standing still, blinking.
    Stand,
    /// Walking left and right.
    Walk,
    /// Guarding the laptop (needs permission).
    Guard,
    Idle,
    Sleep,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Base {
    Sleep,
    Idle,
    Working { sessions: usize },
    Compacting,
    Waiting(Phase),
    Attention(Phase),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reminder {
    /// Waiting: wave + "Waiting for you".
    Wave,
    /// Needs permission: the slap scene + "Needs your approval".
    Scene,
    /// Needs permission while another session works: bubble only.
    BubbleOnly,
    /// The user came back: wave + "Waiting for you 25 min · 2 chats".
    Return { oldest: u64, count: usize },
}

/// State kept between ticks.
#[derive(Debug, Default)]
pub struct Brain {
    ladder_since: Option<u64>,
    /// Which ladder the count below belongs to (needs permission or waiting).
    ladder_attention: bool,
    fired: usize,
    away: bool,
    return_until: Option<u64>,
}

fn due(elapsed: u64, attention: bool) -> usize {
    let times: &[u64] = if attention {
        &ATTN_REMINDERS
    } else {
        &WAIT_REMINDERS
    };
    times.iter().filter(|&&m| m * MIN <= elapsed).count()
}

impl Brain {
    /// The screen is locked (PROTOCOL §5.3): a lock is an absence, however short. The first
    /// `decide` after the unlock sees the user back: with something waiting, the return
    /// greeting. The apps call it while the screen is locked (`decide` does not run then).
    pub fn locked(&mut self) {
        self.away = true;
    }

    fn track(&mut self, newest: u64, attention: bool, elapsed: u64) {
        if self.ladder_since.is_some_and(|since| newest < since) {
            // The newest wait is gone (answered, interrupted, its session ended) and an older
            // one is the newest now: the ladder goes on from that one's time. Its steps already
            // past are not played again, or a reminder would come right after the user's Esc.
            self.ladder_since = Some(newest);
            self.ladder_attention = attention;
            self.fired = due(elapsed, attention);
        } else if self.ladder_since != Some(newest) {
            // A new reply restarts the ladder.
            self.ladder_since = Some(newest);
            self.ladder_attention = attention;
            self.fired = 0;
            self.return_until = None;
        } else if attention != self.ladder_attention {
            // The same wait moved to the other ladder (e.g. approved, now just waiting): count
            // that ladder's steps already passed as done instead of skipping or repeating them.
            self.ladder_attention = attention;
            self.fired = due(elapsed, attention);
        }
    }

    pub fn decide(&mut self, w: &World) -> (Base, Option<Reminder>) {
        let away_now = w.user_idle_ms >= AWAY_MS;
        // a return while the pet is not seen is greeted when it is seen
        let came_back = self.away && !away_now && !w.unseen;
        if !(self.away && w.unseen) {
            self.away = away_now;
        }
        let snoozed = w.now < w.snooze_until;
        if w.wait.is_none() {
            // nobody waits: the next wait starts a ladder of its own, whatever its time
            self.ladder_since = None;
        }

        if w.working > 0 {
            let mut remind = None;
            if let Some(wait) = w.wait {
                let elapsed = w.now.saturating_sub(wait.newest);
                self.track(wait.newest, wait.attention, elapsed);
                let d = due(elapsed, wait.attention);
                // not seen: the step is not counted, so it is still due when the pet is seen
                if d > self.fired && !w.unseen {
                    self.fired = d;
                    if wait.attention && !snoozed && !away_now {
                        remind = Some(Reminder::BubbleOnly);
                    }
                }
            }
            let base = if w.compacting {
                Base::Compacting
            } else {
                Base::Working {
                    sessions: w.working,
                }
            };
            return (base, remind);
        }

        if let Some(wait) = w.wait {
            let elapsed = w.now.saturating_sub(wait.newest);
            self.track(wait.newest, wait.attention, elapsed);
            let mut remind = None;
            if came_back {
                remind = Some(Reminder::Return {
                    oldest: wait.oldest,
                    count: wait.count,
                });
                self.return_until = Some(w.now + RETURN_IDLE_MS);
                self.fired = due(elapsed, wait.attention);
            }
            let d = due(elapsed, wait.attention);
            if d > self.fired && !w.unseen {
                self.fired = d;
                if remind.is_none() && !away_now && !snoozed && self.return_until.is_none() {
                    remind = Some(if wait.attention {
                        Reminder::Scene
                    } else {
                        Reminder::Wave
                    });
                }
            }
            let phase = if let Some(until) = self.return_until {
                if w.now < until {
                    Phase::Idle
                } else {
                    Phase::Sleep
                }
            } else if elapsed >= LADDER_SLEEP_MS {
                Phase::Sleep
            } else if elapsed >= LADDER_IDLE_MS {
                Phase::Idle
            } else if wait.attention {
                Phase::Guard
            } else if elapsed >= WALK_FROM_MS && !away_now {
                Phase::Walk
            } else {
                Phase::Stand
            };
            let base = if wait.attention {
                Base::Attention(phase)
            } else {
                Base::Waiting(phase)
            };
            return (base, remind);
        }

        self.fired = 0;
        self.return_until = None;
        let base = if !w.claude_running || w.now.saturating_sub(w.last_activity) >= IDLE_TO_SLEEP_MS
        {
            Base::Sleep
        } else {
            Base::Idle
        };
        (base, None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wait(newest: u64, attention: bool) -> Option<Wait> {
        Some(Wait {
            newest,
            oldest: newest,
            attention,
            count: 1,
        })
    }

    fn world(now: u64, w: Option<Wait>) -> World {
        World {
            now,
            claude_running: true,
            wait: w,
            last_activity: now,
            ..World::default()
        }
    }

    /// Runs the brain minute by minute; returns (minute, reminder) pairs and the base per minute.
    fn run(attention: bool, minutes: u64) -> (Vec<(u64, Reminder)>, Vec<Base>) {
        let mut b = Brain::default();
        let mut rem = vec![];
        let mut bases = vec![];
        for m in 0..=minutes {
            let (base, r) = b.decide(&world(m * MIN, wait(0, attention)));
            if let Some(r) = r {
                rem.push((m, r));
            }
            bases.push(base);
        }
        (rem, bases)
    }

    #[test]
    fn waiting_ladder() {
        let (rem, bases) = run(false, 60);
        let mins: Vec<u64> = rem.iter().map(|(m, _)| *m).collect();
        assert_eq!(mins, vec![5, 10, 20, 35]);
        assert!(rem.iter().all(|(_, r)| *r == Reminder::Wave));
        assert_eq!(bases[0], Base::Waiting(Phase::Stand));
        assert_eq!(bases[6], Base::Waiting(Phase::Walk));
        assert_eq!(bases[36], Base::Waiting(Phase::Idle));
        assert_eq!(bases[50], Base::Waiting(Phase::Sleep));
    }

    #[test]
    fn an_older_wait_left_alone_does_not_replay_its_reminders() {
        let mut b = Brain::default();
        let mut at = vec![];
        for m in 0..=21 {
            // one session waits from minute 0; another from minute 11 until its turn is
            // interrupted at minute 13
            let newest = if (11..13).contains(&m) { 11 } else { 0 };
            if b.decide(&world(m * MIN, wait(newest * MIN, false)))
                .1
                .is_some()
            {
                at.push(m);
            }
        }
        // 5 and 10 for the first one; none at 13, when it is the only one left; then its 20
        assert_eq!(at, vec![5, 10, 20]);
    }

    #[test]
    fn a_wait_after_a_time_with_none_has_a_ladder_of_its_own() {
        let mut b = Brain::default();
        // a session waits from minute 10 and is answered at 12
        assert_eq!(b.decide(&world(11 * MIN, wait(10 * MIN, false))).1, None);
        assert_eq!(b.decide(&world(12 * MIN, None)).1, None);
        // a wait that began before that one (a chat's notification read late, a clock set
        // back) is not "the older one left": its reminder plays
        assert_eq!(
            b.decide(&world(13 * MIN, wait(7 * MIN, false))).1,
            Some(Reminder::Wave)
        );
    }

    /// Runs minute by minute with the pet not seen in `unseen` (minutes, inclusive).
    fn run_unseen(
        attention: bool,
        minutes: u64,
        unseen: std::ops::RangeInclusive<u64>,
    ) -> Vec<u64> {
        let mut b = Brain::default();
        let mut at = vec![];
        for m in 0..=minutes {
            let w = World {
                unseen: unseen.contains(&m),
                ..world(m * MIN, wait(0, attention))
            };
            if b.decide(&w).1.is_some() {
                at.push(m);
            }
        }
        at
    }

    #[test]
    fn a_reminder_due_while_the_pet_is_not_seen_waits() {
        // covered from minute 4 to 7: the 5 min reminder plays at 8, the rest on time
        assert_eq!(run_unseen(false, 40, 4..=7), vec![8, 10, 20, 35]);
        // covered over three steps (a film): one reminder when it is seen again, not three
        assert_eq!(run_unseen(false, 40, 3..=24), vec![25, 35]);
        // covered past the end of the ladder: still one reminder, however late
        assert_eq!(run_unseen(false, 120, 1..=99), vec![100]);
        // needs permission reminds at once: also that one waits
        assert_eq!(run_unseen(true, 12, 0..=2), vec![3, 5, 10]);
        // never covered: the ladder as it is
        assert_eq!(run_unseen(false, 40, 100..=100), vec![5, 10, 20, 35]);
    }

    #[test]
    fn the_base_state_follows_the_sessions_while_not_seen() {
        let mut b = Brain::default();
        let unseen = |now, w| World {
            unseen: true,
            ..world(now, w)
        };
        assert_eq!(
            b.decide(&unseen(0, wait(0, false))).0,
            Base::Waiting(Phase::Stand)
        );
        assert_eq!(
            b.decide(&unseen(6 * MIN, wait(0, false))).0,
            Base::Waiting(Phase::Walk)
        );
        assert_eq!(
            b.decide(&unseen(36 * MIN, wait(0, false))).0,
            Base::Waiting(Phase::Idle)
        );
        let working = World {
            working: 2,
            ..unseen(37 * MIN, None)
        };
        assert_eq!(b.decide(&working).0, Base::Working { sessions: 2 });
    }

    #[test]
    fn a_return_while_not_seen_is_greeted_when_seen() {
        let mut b = Brain::default();
        let w = |m: u64, idle: u64, unseen: bool| World {
            user_idle_ms: idle,
            unseen,
            ..world(m * MIN, wait(0, false))
        };
        assert_eq!(b.decide(&w(1, 0, false)).1, None);
        // away from minute 2, back at minute 12 while a full-screen app is in front
        assert_eq!(b.decide(&w(8, 6 * MIN, false)).1, None);
        assert_eq!(b.decide(&w(12, 0, true)).1, None);
        assert_eq!(b.decide(&w(13, 0, true)).1, None);
        // the app is left: greeted now, once
        assert!(matches!(
            b.decide(&w(14, 0, false)).1,
            Some(Reminder::Return { .. })
        ));
        assert_eq!(b.decide(&w(15, 0, false)).1, None);
    }

    #[test]
    fn a_bubble_only_reminder_waits_too() {
        let mut b = Brain::default();
        let w = |m: u64, unseen: bool| World {
            working: 1,
            unseen,
            ..world(m * MIN, wait(0, true))
        };
        assert_eq!(b.decide(&w(0, true)).1, None);
        assert_eq!(b.decide(&w(1, true)).1, None);
        assert_eq!(b.decide(&w(2, false)).1, Some(Reminder::BubbleOnly));
        assert_eq!(b.decide(&w(3, false)).1, None);
    }

    #[test]
    fn attention_ladder_starts_at_once_and_guards() {
        let (rem, bases) = run(true, 60);
        let mins: Vec<u64> = rem.iter().map(|(m, _)| *m).collect();
        assert_eq!(mins, vec![0, 5, 10, 20, 35]);
        assert!(rem.iter().all(|(_, r)| *r == Reminder::Scene));
        assert_eq!(bases[7], Base::Attention(Phase::Guard));
        assert_eq!(bases[51], Base::Attention(Phase::Sleep));
    }

    #[test]
    fn a_new_reply_restarts_the_ladder() {
        let mut b = Brain::default();
        for m in 0..=12 {
            b.decide(&world(m * MIN, wait(0, false)));
        }
        let (_, r) = b.decide(&world(13 * MIN, wait(13 * MIN, false)));
        assert_eq!(r, None);
        let (base, r) = b.decide(&world(18 * MIN, wait(13 * MIN, false)));
        assert_eq!(
            (base, r),
            (Base::Waiting(Phase::Walk), Some(Reminder::Wave))
        );
    }

    #[test]
    fn snooze_skips_reminders_without_replaying_them() {
        let mut b = Brain::default();
        let mut w = world(0, wait(0, false));
        w.snooze_until = 12 * MIN;
        let mut got = vec![];
        for m in 0..=21 {
            w.now = m * MIN;
            if let (_, Some(r)) = b.decide(&w) {
                got.push((m, r));
            }
        }
        assert_eq!(got, vec![(20, Reminder::Wave)]);
    }

    #[test]
    fn away_and_back() {
        let mut b = Brain::default();
        let mut w = world(0, wait(0, false));
        w.user_idle_ms = AWAY_MS; // away from the start
        for m in 0..=30 {
            w.now = m * MIN;
            let (base, r) = b.decide(&w);
            assert_eq!(r, None, "no reminders while away");
            if m >= 5 {
                assert_eq!(base, Base::Waiting(Phase::Stand), "no walking while away");
            }
        }
        w.now = 31 * MIN;
        w.user_idle_ms = 0;
        let (base, r) = b.decide(&w);
        assert_eq!(
            r,
            Some(Reminder::Return {
                oldest: 0,
                count: 1
            })
        );
        assert_eq!(base, Base::Waiting(Phase::Idle));
        w.now = 31 * MIN + RETURN_IDLE_MS;
        assert_eq!(b.decide(&w).0, Base::Waiting(Phase::Sleep));
    }

    #[test]
    fn idle_falls_asleep_and_stays_asleep_until_activity() {
        let mut b = Brain::default();
        let mut w = World {
            now: 0,
            claude_running: true,
            last_activity: 0,
            ..World::default()
        };
        assert_eq!(b.decide(&w).0, Base::Idle);
        w.now = IDLE_TO_SLEEP_MS;
        assert_eq!(b.decide(&w).0, Base::Sleep);
        w.user_idle_ms = AWAY_MS; // away and back: still asleep
        b.decide(&w);
        w.user_idle_ms = 0;
        assert_eq!(b.decide(&w).0, Base::Sleep);
        w.last_activity = w.now; // something started
        assert_eq!(b.decide(&w).0, Base::Idle);
        w.claude_running = false;
        assert_eq!(b.decide(&w).0, Base::Sleep);
    }

    #[test]
    fn working_wins_and_shows_the_permission_bubble_only() {
        let mut b = Brain::default();
        let mut w = world(0, wait(0, true));
        w.working = 3;
        assert_eq!(
            b.decide(&w),
            (Base::Working { sessions: 3 }, Some(Reminder::BubbleOnly))
        );
        w.compacting = true;
        assert_eq!(b.decide(&w).0, Base::Compacting);
    }

    #[test]
    fn from_needs_permission_to_waiting_the_waiting_ladder_goes_on_in_step() {
        let mut b = Brain::default();
        let mut w = world(0, wait(0, true));
        let mut reminded = vec![];
        for m in 0..=12 {
            w.now = m * MIN;
            if m == 6 {
                w.wait = wait(0, false); // approved; now it just waits (same start time)
            }
            if b.decide(&w).1.is_some() {
                reminded.push(m);
            }
        }
        // needs permission at 0 and 5, then the waiting ladder's 10-minute step (not 20)
        assert_eq!(reminded, vec![0, 5, 10]);
    }

    #[test]
    fn a_lock_is_an_absence() {
        // a chat has waited 3 min, the user locks the screen for a moment and unlocks it
        let mut b = Brain::default();
        assert_eq!(b.decide(&world(3 * MIN, wait(0, false))).1, None);
        b.locked();
        let (base, r) = b.decide(&world(3 * MIN + 20_000, wait(0, false)));
        assert_eq!(
            r,
            Some(Reminder::Return {
                oldest: 0,
                count: 1
            })
        );
        assert_eq!(base, Base::Waiting(Phase::Idle));
        // greeted once
        assert_eq!(b.decide(&world(3 * MIN + 21_000, wait(0, false))).1, None);

        // nothing waits: nothing at the unlock, and no greeting later for that lock
        let mut b = Brain::default();
        b.locked();
        assert_eq!(b.decide(&world(MIN, None)), (Base::Idle, None));
        assert_eq!(b.decide(&world(2 * MIN, wait(2 * MIN, false))).1, None);

        // unlocked under a full-screen app: greeted when the pet is seen
        let mut b = Brain::default();
        b.locked();
        let covered = World {
            unseen: true,
            ..world(MIN, wait(0, false))
        };
        assert_eq!(b.decide(&covered).1, None);
        assert!(matches!(
            b.decide(&world(MIN + 5_000, wait(0, false))).1,
            Some(Reminder::Return { .. })
        ));
    }
}
