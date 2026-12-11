//! Which alert border the city view shows: the disaster border over the situation border over the pause border, and
//! the pause border coming and going with the pause.

use super::*;
use std::cell::Cell;

/// Every combination of the three states picks the border of the most urgent one; none of them empties the border.
/// Why: during a disaster the red border must show even while paused or while a situation runs, and a situation's
/// border hides the pause border, as the game's view does.
#[test]
fn a_disaster_wins_over_a_situation_which_wins_over_the_pause() {
    for disaster in [false, true] {
        for situation in [false, true] {
            for paused in [false, true] {
                let expected = if disaster {
                    Some(ALERT_BORDER_DISASTER)
                } else if situation {
                    Some(ALERT_BORDER_SITUATION)
                } else if paused {
                    Some(ALERT_BORDER_PAUSED)
                } else {
                    None
                };
                let border = View3DWin::alert_border_for(|| disaster, || situation, || paused);
                assert_eq!(border, expected, "disaster {disaster}, situation {situation}, paused {paused}");
            }
        }
    }
}

/// Pausing a quiet city shows the pause border, and resuming it empties the border again; a disaster that starts
/// while paused takes the border over, and the pause border comes back once it ends.
/// Why: each pause change and each alert asks the view to choose its border again from the current state.
#[test]
fn the_pause_border_follows_the_pause() {
    let border = |disaster: bool, paused: bool| View3DWin::alert_border_for(|| disaster, || false, || paused);
    let steps = [
        ("running", false, false, None),
        ("paused", false, true, Some(ALERT_BORDER_PAUSED)),
        ("a disaster while paused", true, true, Some(ALERT_BORDER_DISASTER)),
        ("the disaster ended", false, true, Some(ALERT_BORDER_PAUSED)),
        ("resumed", false, false, None),
    ];
    for (step, disaster, paused, expected) in steps {
        assert_eq!(border(disaster, paused), expected, "{step}");
    }
}

/// A later state is not asked for once an earlier one holds the border.
/// Why: the view reads the situation manager and the simulator only when no disaster (and no situation) wins.
#[test]
fn a_winning_state_stops_the_questions() {
    let asked = Cell::new(0);
    let ask = |answer: bool| {
        asked.set(asked.get() + 1);
        answer
    };
    assert_eq!(View3DWin::alert_border_for(|| ask(true), || ask(true), || ask(true)), Some(ALERT_BORDER_DISASTER));
    assert_eq!(asked.replace(0), 1);
    assert_eq!(View3DWin::alert_border_for(|| ask(false), || ask(true), || ask(true)), Some(ALERT_BORDER_SITUATION));
    assert_eq!(asked.replace(0), 2);
    assert_eq!(View3DWin::alert_border_for(|| ask(false), || ask(false), || ask(false)), None);
    assert_eq!(asked.get(), 3);
}
