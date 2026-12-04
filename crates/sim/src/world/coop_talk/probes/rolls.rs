//! Rolls for replies (`script::dialogue::rolls`), on the proving ground with
//! the host and a guest driving the companion in the host's conversation,
//! the second companion's guest out of range, and the host with "Roll for
//! replies" and "Show chosen replies" on. They cover:
//! - a reply locked in, waiting for the other player, the player's marker
//!   kept on it;
//! - every player locking in the same reply, taken with no roll;
//! - different replies rolled for, each roll from 1 to the die's size, the
//!   rounds after the first only for those tied, the highest roll's reply
//!   taken once the rolls' time is over;
//! - the rolls kept through a save;
//! - a skip taking the winner's reply at once;
//! - the lock-in time running out with one reply locked in, which is taken;
//! - a player who does not mind, the other's reply taken at once; every
//!   player not minding, nothing taken until one of them picks;
//! - a story reply taken by the host as before, with no lock-in;
//! - a player alone, and a host who turned the option off, taking a reply
//!   at once.

use super::*;
use crate::script::dialogue::{Rolls, SKIP_AFTER_MS};

impl Run {
    /// The host and the guest pick "Goodbye." in one step, which ends the
    /// conversation with no roll, then every conversation left ends.
    fn both_goodbye(&mut self) {
        self.answers(&[(0, Pick::Reply(GOODBYE)), (1, Pick::Reply(GOODBYE))]);
        self.idle(steps(rules::dialogue::coop::SHOWN_REPLY_MOST_MS) + 1);
        self.goodbye();
    }

    /// The rolls conversation `id` shows, if it shows them.
    fn rolls_of(&self, id: u32) -> Option<Rolls> {
        self.conversation(id).and_then(|c| c.rolls)
    }

    /// The replies of conversation `id` that ran (`Line::Picked`), as
    /// `ReplyList` indices.
    fn ran(&self, id: u32) -> Vec<u32> {
        (self.world.script_report().talk.iter())
            .filter_map(|line| match line {
                Line::Picked { id: of, reply, .. } if *of == id => Some(*reply),
                _ => None,
            })
            .collect()
    }

    /// How many times conversation `id` rolled (`Line::Rolled`).
    fn rolled(&self, id: u32) -> usize {
        let talk = &self.world.script_report().talk;
        (talk.iter())
            .filter(|line| matches!(line, Line::Rolled { id: of, .. } if *of == id))
            .count()
    }
}

/// Whether `rolls` keep the rules: every roll from 1 to the die's size; each
/// round after the first holds exactly the seats that tied for the highest
/// roll in the round before; the last round has one highest roll, or every
/// seat tied in it locked in the same reply; and the reply taken is the
/// highest roll's.
fn rolls_keep_the_rules(rolls: &Rolls) -> bool {
    let die = u16::try_from(rules::dialogue::coop::ROLL_DIE).unwrap_or(u16::MAX);
    let in_range = (rolls.rounds.iter().flatten()).all(|roll| (1..=die).contains(&roll.roll));
    let highest = |round: &Vec<crate::script::dialogue::Roll>| {
        let best = round.iter().map(|roll| roll.roll).max().unwrap_or(0);
        (round.iter())
            .filter(|roll| roll.roll == best)
            .map(|roll| (roll.seat, roll.nth))
            .collect::<Vec<_>>()
    };
    let rerolled = (rolls.rounds.windows(2)).all(|pair| {
        let tied = highest(&pair[0]);
        let next: Vec<(u8, u8)> = pair[1].iter().map(|roll| (roll.seat, roll.nth)).collect();
        tied.len() > 1 && tied == next
    });
    let last = rolls.rounds.last().map(highest).unwrap_or(Vec::new());
    let settled = last.len() == 1 || last.iter().all(|(_, nth)| *nth == last[0].1);
    let won = last.first().is_some_and(|(_, nth)| *nth == rolls.nth);
    !rolls.rounds.is_empty() && in_range && rerolled && settled && won
}

/// The rolls' cases (see the module's docs), on a run of their own.
pub(super) fn rolls() -> Result<Vec<Case>, String> {
    let mut run = Run::on_ground(SEATS, Some(Seat(1)), |_| {})?;
    run.follow(&[(BUDDY2, Some(Seat(2)))], Some(Seat(0)))?;
    run.silent.clear();
    run.share(true);
    run.world.set_roll_replies(true);
    run.step(&[]);
    let host = run.body(0)?;
    let lock_in = steps(rules::dialogue::coop::LOCK_IN_MS);
    let shown = steps(rules::dialogue::coop::ROLLS_SHOWN_MS);
    let after_shown = steps(rules::dialogue::coop::SHOWN_REPLY_MOST_MS) + 2;

    // The host locks in "Again."; the guest has not answered.
    let waits = run.host_talks(FAR)?;
    run.answers(&[(0, Pick::Reply(AGAIN))]);
    let held = run.conversation(waits.id);
    let held_ran = run.ran(waits.id).len();
    // The host points elsewhere: its marker stays on its lock-in.
    run.answers_now(&[(0, Pick::Point(GOODBYE))]);
    let kept_mark = run.conversation(waits.id).map(|c| c.marks);
    run.both_goodbye();

    // Both pick "Goodbye." in one step: taken with no roll.
    let same = run.host_talks(FAR)?.id;
    run.answers(&[(0, Pick::Reply(GOODBYE)), (1, Pick::Reply(GOODBYE))]);
    let same_chosen = run.chosen(same);
    let same_rolled = run.rolled(same);
    run.idle(after_shown);
    run.goodbye();

    // Different replies: a roll, shown, then the winner's reply.
    let differ = run.host_talks(FAR)?;
    run.answers(&[(0, Pick::Reply(AGAIN)), (1, Pick::Reply(GOODBYE))]);
    // The replies offered, as `ReplyList` indices: none as it began.
    let offered = run
        .conversation(differ.id)
        .map(|c| c.replies)
        .unwrap_or(Vec::new());
    let rolled = run.rolls_of(differ.id);
    let rolled_ran = run.ran(differ.id).len();
    // Saved mid-roll, the rolls come back as they were.
    let reloaded = run.reloaded()?;
    let kept = reloaded
        .conversation(differ.id)
        .and_then(|c| c.rolls)
        .is_some_and(|after| Some(&after) == rolled.as_ref());
    run.idle(shown + after_shown);
    let differ_ran = run.ran(differ.id);
    let won = rolled
        .as_ref()
        .and_then(|rolls| offered.get(usize::from(rolls.nth)).copied());
    run.both_goodbye();

    // A skip during the rolls takes the winner's reply at once.
    let skipped = run.host_talks(FAR)?.id;
    run.answers(&[(0, Pick::Reply(AGAIN)), (1, Pick::Reply(GOODBYE))]);
    let skip_rolls = run.rolls_of(skipped).is_some();
    run.idle(steps(SKIP_AFTER_MS));
    run.answers_now(&[(1, Pick::Skip)]);
    let after_skip = (
        run.rolls_of(skipped).is_none(),
        run.chosen(skipped).is_some(),
    );
    run.idle(after_shown);
    run.both_goodbye();

    // The lock-in time runs out with only the host locked in.
    let timed = run.host_talks(FAR)?;
    run.answers(&[(0, Pick::Reply(AGAIN))]);
    run.idle(lock_in + after_shown);
    let timed_ran = run.ran(timed.id);
    run.both_goodbye();

    // The host does not mind; the guest's reply is taken with no roll and
    // no wait.
    let passing = run.host_talks(FAR)?.id;
    run.replies_up();
    run.answers_now(&[(0, Pick::Pass)]);
    let passed = run.conversation(passing).map(|c| c.passed);
    run.answers(&[(1, Pick::Reply(GOODBYE))]);
    let pass_taken = (run.rolled(passing), run.chosen(passing).map(|c| c.nth));
    run.idle(after_shown);
    run.both_goodbye();

    // Both pass: nothing is taken. The host changes its mind and picks.
    let nobody = run.host_talks(FAR)?.id;
    run.replies_up();
    run.answers_now(&[(0, Pick::Pass), (1, Pick::Pass)]);
    run.idle(lock_in + 1);
    let waited = run
        .conversation(nobody)
        .map(|c| (c.passed.len(), c.chosen.is_none(), c.rolls.is_none()));
    run.answers_now(&[(0, Pick::Reply(GOODBYE))]);
    let mind_changed = run.chosen(nobody).map(|c| c.nth);
    run.idle(after_shown);
    run.both_goodbye();

    // A story reply the host takes as before: shown at once, none locked.
    let story = run.host_talks(FAR)?.id;
    run.answers(&[(0, Pick::Reply(JOIN))]);
    let story_now = run
        .conversation(story)
        .map(|c| (c.chosen.is_some(), c.locks.is_empty()));
    run.idle(after_shown);
    run.both_goodbye();

    // The guest alone in its own conversation takes its reply at once.
    run.put(host, HOST_ASIDE);
    run.click(1, TALK_FROM, 0.0)?;
    let alone = run
        .talk()
        .map(|c| c.id)
        .ok_or("the guest's use began nothing")?;
    run.answers(&[(1, Pick::Reply(AGAIN))]);
    let alone_ran = (
        run.conversation(alone).is_none_or(|c| c.locks.is_empty()),
        run.ran(alone).len(),
    );
    run.goodbye();

    // The host turns rolls off: the first answer takes the reply.
    run.world.set_roll_replies(false);
    let off = run.host_talks(FAR)?.id;
    run.answers(&[(0, Pick::Reply(AGAIN)), (1, Pick::Reply(GOODBYE))]);
    let off_chosen = run.chosen(off);
    run.idle(after_shown);
    run.goodbye();

    let again = offered.get(usize::from(AGAIN)).copied();
    Ok(vec![
        (
            "rolls_lock_in_waits",
            check(
                held.as_ref().is_some_and(|c| {
                    c.locks == BTreeMap::from([(0, AGAIN)])
                        && c.rolls.is_none()
                        && c.chosen.is_none()
                }) && held_ran == 0
                    && kept_mark
                        .as_ref()
                        .is_some_and(|marks| marks.get(&0) == Some(&AGAIN)),
                format!(
                    "{held:?}, replies run {held_ran}; after the host points elsewhere, marks {kept_mark:?}"
                ),
            ),
        ),
        (
            "rolls_same_reply_no_roll",
            check(
                same_rolled == 0 && same_chosen.is_some_and(|chosen| chosen.nth == GOODBYE),
                format!("rolled {same_rolled} times, chosen {same_chosen:?}"),
            ),
        ),
        (
            "rolls_highest_takes_its_reply",
            check(
                rolled.as_ref().is_some_and(rolls_keep_the_rules)
                    && rolled
                        .as_ref()
                        .is_some_and(|rolls| rolls.rounds[0].len() == 2)
                    && rolled_ran == 0
                    && won.is_some()
                    && differ_ran.first().copied() == won,
                format!(
                    "{rolled:?}, replies run while shown {rolled_ran}; then {differ_ran:?}, won {won:?}"
                ),
            ),
        ),
        (
            "rolls_kept_through_a_save",
            check(kept, format!("{rolled:?}")),
        ),
        (
            "rolls_skip_takes_winner",
            check(
                skip_rolls && after_skip == (true, true),
                format!(
                    "rolls shown {skip_rolls}; after the skip (rolls gone, reply shown) {after_skip:?}"
                ),
            ),
        ),
        (
            "rolls_lock_in_time_runs_out",
            check(
                again.is_some() && timed_ran.first().copied() == again,
                format!("replies run {timed_ran:?}, \"Again.\" is {again:?}"),
            ),
        ),
        (
            "rolls_pass_lets_others_choose",
            check(
                passed.as_ref().is_some_and(|seats| seats.contains(&0))
                    && pass_taken == (0, Some(GOODBYE)),
                format!("passed {passed:?}; then (rolls, reply shown) {pass_taken:?}"),
            ),
        ),
        (
            "rolls_all_pass_waits_for_a_pick",
            check(
                waited == Some((2, true, true)) && mind_changed == Some(GOODBYE),
                format!(
                    "after the lock-in time (passed, none shown, no rolls) {waited:?}; the host's pick then {mind_changed:?}"
                ),
            ),
        ),
        (
            "rolls_story_reply_as_before",
            check(
                story_now == Some((true, true)),
                format!("shown, nothing locked {story_now:?}"),
            ),
        ),
        (
            "rolls_alone_at_once",
            check(
                alone_ran == (true, 1),
                format!("nothing locked, replies run {alone_ran:?}"),
            ),
        ),
        (
            "rolls_off_first_answer",
            check(
                off_chosen
                    .is_some_and(|chosen| chosen.nth == AGAIN && chosen.by == ObjectId(host.0)),
                format!("{off_chosen:?}"),
            ),
        ),
    ])
}
