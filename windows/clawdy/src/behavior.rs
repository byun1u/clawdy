//! What the pet should be doing (docs/PROTOCOL.md §5.1, §5.3). Pure logic, no Win32: the app
//! feeds a `World` snapshot every tick and gets back the base state plus a reminder to play.

use crate::sessions::Wait;

const MIN: u64 = 60_000;
/// Reminder times for "waiting" (minutes after the newest reply).
const WAIT_REMINDERS: [u64; 4] = [5, 10, 20, 35];
/// "Needs permission" also reminds immediately.
const ATTN_REMINDERS: [u64; 5] = [0, 5, 10, 20, 35];
pub const LADDER_IDLE_MS: u64 = 35 * MIN;
pub const LADDER_SLEEP_MS: u64 = 50 * MIN;
pub const WALK_FROM_MS: u64 = 5 * MIN;
pub const IDLE_TO_SLEEP_MS: u64 = 10 * MIN;
pub const AWAY_MS: u64 = 5 * MIN;
pub const RETURN_IDLE_MS: u64 = 15 * MIN;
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
    fn track(&mut self, newest: u64, attention: bool, elapsed: u64) {
        if self.ladder_since != Some(newest) {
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
        let came_back = self.away && !away_now;
        self.away = away_now;
        let snoozed = w.now < w.snooze_until;

        if w.working > 0 {
            let mut remind = None;
            if let Some(wait) = w.wait {
                let elapsed = w.now.saturating_sub(wait.newest);
                self.track(wait.newest, wait.attention, elapsed);
                let d = due(elapsed, wait.attention);
                if d > self.fired {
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
            if d > self.fired {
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
}
