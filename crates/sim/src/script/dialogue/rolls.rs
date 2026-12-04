//! Rolls for replies in co-op: players lock in the replies they want, then
//! roll for them, and the highest roll's reply is taken.
//!
//! The rules (`data/rules/dialogue.toml`, `[coop]`):
//! - Rolls apply when the host left "Roll for replies" on, more than one
//!   player is in the conversation, and the reply does not advance the
//!   story. A story reply is taken as before (`Step::choose`).
//! - A player who answers a reply locks it in. A player who does not mind
//!   which reply is taken passes: they count as answered and do not roll.
//!   The lock-in time starts as the replies appear.
//! - Once every player in the conversation has locked in or passed, or the
//!   lock-in time is over, the players who locked in roll. If no one has
//!   locked in by then, or every player passed, the first player to lock
//!   in takes their reply.
//! - If every player locked in the same reply, it is taken with no roll.
//!   If players tie for the highest roll, they roll again, until one
//!   player is highest or every tied player locked in the same reply.
//! - The rolls stay on screen, then the winning reply is taken as if its
//!   player had taken it, shown first where chosen replies are shown.
//!
//! The rolls draw from the scripts' random stream, the authority's: only
//! the host rolls, and every player sees its rolls in the snapshot.

use super::*;

impl Step<'_> {
    /// The seats in the conversation at `at`, with their bodies: every seat
    /// with a body in a party conversation, else the seats whose bodies
    /// stand in it (its listener and those joined).
    pub(super) fn players_in(&self, at: usize) -> Vec<(u8, ObjectId)> {
        let c = &self.state.talk.conversations[at];
        (self.view.seats.iter())
            .filter(|(_, body)| *body != ObjectId::INVALID)
            .filter(|(_, body)| c.party || c.listener == *body || c.joined.contains(body))
            .copied()
            .collect()
    }

    /// Whether a reply that does not advance the story is locked in for a
    /// roll in the conversation at `at`, instead of being taken at once:
    /// the host left rolls on, the players play together, and more than
    /// one is in it.
    pub(super) fn rolls_apply(&self, at: usize) -> bool {
        !self.state.talk.no_rolls && self.view.together() && self.players_in(at).len() > 1
    }

    /// Seat `seat` locks in reply `nth` of the conversation at `at`. Its
    /// marker moves to it, so every player sees it. A seat that has locked
    /// in already keeps its first reply. A seat that passed locks in all the
    /// same.
    pub(super) fn lock_in(&mut self, at: usize, seat: u8, nth: u8) {
        let c = &mut self.state.talk.conversations[at];
        let Some(&reply) = c.replies.get(usize::from(nth)) else {
            return;
        };
        if c.rolls.is_some() || c.locks.contains_key(&seat) {
            return;
        }
        // A seat that passed may still pick: it changed its mind, or every
        // player passed and someone has to choose.
        c.passed.remove(&seat);
        c.locks.insert(seat, nth);
        c.marks.insert(seat, nth);
        let line = Line::Locked {
            ms: self.view.now_ms,
            id: c.id,
            dialog: c.dialog.clone(),
            seat,
            reply,
        };
        self.line(line);
    }

    /// Seat `seat` does not mind which reply of the conversation at `at` is
    /// taken: it counts as answered and does not roll. Its marker goes. A
    /// seat that locked in a reply keeps it instead. Refused where no roll
    /// is made for these replies (`lock_until_ms` 0).
    pub(super) fn pass(&mut self, at: usize, seat: u8) {
        let c = &mut self.state.talk.conversations[at];
        let open = c.offers() && c.chosen.is_none() && c.rolls.is_none();
        if !open || c.lock_until_ms == 0 || c.locks.contains_key(&seat) || !c.passed.insert(seat) {
            return;
        }
        c.marks.remove(&seat);
        let line = Line::Passed {
            ms: self.view.now_ms,
            id: c.id,
            seat,
        };
        self.line(line);
    }

    /// The step's answers are in: each conversation whose players have all
    /// locked in or passed, or whose lock-in time is over with at least one
    /// reply locked in, rolls (`roll`). One where every player passed waits
    /// for a reply to be locked in.
    pub(super) fn settle_locks(&mut self) {
        let now = self.view.now_ms;
        let ready: Vec<u32> = (0..self.state.talk.conversations.len())
            .filter(|&at| {
                let c = &self.state.talk.conversations[at];
                let open = c.offers() && c.chosen.is_none() && c.rolls.is_none();
                if !open || c.locks.is_empty() {
                    return false;
                }
                let over = c.lock_until_ms != 0 && now >= c.lock_until_ms;
                let answered = |seat: &u8| c.locks.contains_key(seat) || c.passed.contains(seat);
                over || (self.players_in(at).iter()).all(|(seat, _)| answered(seat))
            })
            .map(|at| self.state.talk.conversations[at].id)
            .collect();
        for id in ready {
            self.roll(id);
        }
    }

    /// Conversation `id` rolls for the replies locked in. One reply locked
    /// in by everyone is taken at once. Otherwise each seat that locked in
    /// rolls, the tied highest again, and the rolls are shown
    /// (`Conversation::rolls`) until their time is over (`run_rolls`).
    fn roll(&mut self, id: u32) {
        let Some(at) = self.state.talk.index(id) else {
            return;
        };
        let coop = &self.book.dialogue.coop;
        let (die, shown_ms) = (coop.roll_die, coop.rolls_shown_ms);
        let now = self.view.now_ms;
        let c = &mut self.state.talk.conversations[at];
        let locks: Vec<(u8, u8)> = c.locks.iter().map(|(seat, nth)| (*seat, *nth)).collect();
        c.clear_locks();
        let Some(&(first, nth)) = locks.first() else {
            return;
        };
        // A copy of the view's reference: the closure borrows it, not the
        // whole step, whose dice are drawn below.
        let view = self.view;
        let body_of = |seat: u8| {
            (view.seats.iter())
                .find(|(of, _)| *of == seat)
                .map_or(ObjectId::INVALID, |(_, body)| *body)
        };
        if locks.iter().all(|(_, other)| *other == nth) {
            self.take_rolled(id, nth, body_of(first));
            return;
        }
        let mut rounds: Vec<Vec<Roll>> = Vec::new();
        let mut rolling = locks;
        loop {
            let round: Vec<Roll> = (rolling.iter())
                .map(|&(seat, nth)| Roll {
                    seat,
                    nth,
                    // From 1 to the die's size; a die past `u16` is out of
                    // the rulebook's range.
                    roll: u16::try_from(self.rng.below(die) + 1).unwrap_or(u16::MAX),
                })
                .collect();
            let best = round.iter().map(|roll| roll.roll).max().unwrap_or(0);
            rolling = (round.iter())
                .filter(|roll| roll.roll == best)
                .map(|roll| (roll.seat, roll.nth))
                .collect();
            rounds.push(round);
            let one_reply = rolling.iter().all(|(_, other)| *other == rolling[0].1);
            if rolling.len() == 1 || one_reply {
                break;
            }
        }
        let (winner, nth) = rolling[0];
        let c = &mut self.state.talk.conversations[at];
        c.marks.clear();
        let reply = c.replies[usize::from(nth)];
        let line = Line::Rolled {
            ms: now,
            id,
            dialog: c.dialog.clone(),
            rounds: rounds.clone(),
            reply,
        };
        c.rolls = Some(Rolls {
            rounds,
            nth,
            by: body_of(winner),
            from_ms: now,
            until_ms: now + shown_ms,
        });
        self.line(line);
    }

    /// The rolls conversation `id` shows (`Conversation::rolls`) are over:
    /// their time ran out, a player skipped them, or the conversation is
    /// cut short. The winning reply is taken.
    pub(super) fn run_rolls(&mut self, id: u32) {
        let Some(at) = self.state.talk.index(id) else {
            return;
        };
        if let Some(rolls) = self.state.talk.conversations[at].rolls.take() {
            self.take_rolled(id, rolls.nth, rolls.by);
        }
    }

    /// Reply `nth` of conversation `id` is taken for the body `by`, the
    /// player who won it, as that player's own answer would take it.
    fn take_rolled(&mut self, id: u32, nth: u8, by: ObjectId) {
        if let Some(at) = self.state.talk.index(id) {
            self.state.talk.conversations[at].asker = by;
        }
        self.choose(id, usize::from(nth), by);
    }
}
