//! Covers the writes that `HandleEnterState(16)` makes into the player-drive state, and the watercraft construction step.
use super::*;
use crate::automata::{AutomataStateBumped, AutomataStatePlayerDrive};

fn enter(f44: Option<f32>) -> PlayerDriveEnter {
    PlayerDriveEnter {
        state_40_bits: 0,
        group_drive_speed: f44,
        command7_repeat_limit: 15,
        command7_repeat_count: 0,
        command7_repeat_delay: 2000.0,
        param_530_bits: 0x4120_0000,
    }
}

#[test]
fn player_drive_enter_with_group_speed() {
    let pd = Rc::new(RefCell::new(AutomataStatePlayerDrive::default()));
    {
        let mut p = pd.borrow_mut();
        p.value_40 = 3.0;
        p.value_44 = 9.0;
        p.cmds.repeat_limit[7] = -1;
        p.cmds.repeat_count[7] = 4;
        p.cmds.repeat_delay[7] = 1.0;
        p.cmds.repeat_limit[6] = 77;
    }
    let s: Rc<RefCell<tAutomataState>> = pd.clone();
    apply_player_drive_enter(&s, &enter(Some(2.5)));
    let p = pd.borrow();
    assert_eq!(p.value_40.to_bits(), 0);
    assert_eq!(p.value_44, 2.5);
    assert_eq!(p.angle_260.to_bits(), 0x4120_0000);
    assert_eq!(p.cmds.repeat_limit[7], 15);
    assert_eq!(p.cmds.repeat_count[7], 0);
    assert_eq!(p.cmds.repeat_delay[7].to_bits(), 0x44fa_0000);
    // only command 7 is touched
    assert_eq!(p.cmds.repeat_limit[6], 77);
}

#[test]
fn player_drive_enter_without_group_keeps_f44() {
    let pd = Rc::new(RefCell::new(AutomataStatePlayerDrive::default()));
    pd.borrow_mut().value_44 = 9.0;
    let s: Rc<RefCell<tAutomataState>> = pd.clone();
    apply_player_drive_enter(&s, &enter(None));
    let p = pd.borrow();
    assert_eq!(p.value_44, 9.0);
    assert_eq!(p.cmds.repeat_limit[7], 15);
}

#[test]
#[should_panic(expected = "tAutomataStatePlayerDrive")]
fn player_drive_enter_other_state_panics() {
    let s: Rc<RefCell<tAutomataState>> = Rc::new(RefCell::new(AutomataStateBumped::default()));
    apply_player_drive_enter(&s, &enter(Some(1.0)));
}

#[test]
fn new_watercraft_is_the_com_leaf() {
    let a = new_watercraft();
    assert!(framework::object::RoleLookup::role::<dyn WatercraftClass>(&a).is_some());
}
