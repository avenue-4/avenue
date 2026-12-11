use super::*;

/// A dialog that answers `button` and records what it was asked.
fn dialog(button: u32, asked: &RefCell<Vec<(u32, u32)>>) -> impl FnMut(u32, u32) -> u32 + '_ {
    move |i, id| {
        asked.borrow_mut().push((i, id));
        button
    }
}

/// `RequestQuit` without a city, or with a savable one, shows no dialog unless `ask` is set (from the region: save; else quit). With `ask`, the dialog decides.
#[test]
fn request_quit_action_savable() {
    for city in [None, Some(false)] {
        let asked = RefCell::new(Vec::new());
        assert_eq!(request_quit_action(city, false, true, &mut dialog(0, &asked)), QuitAction::SaveThenQuit);
        assert_eq!(request_quit_action(city, false, false, &mut dialog(0, &asked)), QuitAction::Quit);
        assert!(asked.borrow().is_empty());
        assert_eq!(
            request_quit_action(city, true, false, &mut dialog((-1970135205i32).cast_unsigned(), &asked)),
            QuitAction::SaveThenQuit
        );
        assert_eq!(
            request_quit_action(city, true, true, &mut dialog((-1970135195i32).cast_unsigned(), &asked)),
            QuitAction::Quit
        );
        assert_eq!(request_quit_action(city, true, false, &mut dialog(0, &asked)), QuitAction::Cancel);
        assert_eq!(request_quit_action(city, true, false, &mut dialog(QUIT_BUTTON_CANCEL, &asked)), QuitAction::Cancel);
        assert_eq!(*asked.borrow(), vec![(173348381, (-1433264305i32).cast_unsigned()); 4]);
    }
}

/// A city whose save is disabled: no dialog without `ask`; with it, only -363341223 on the
/// dialog (1250538482, 714534177) quits (and never saves).
#[test]
fn request_quit_action_save_disabled() {
    let asked = RefCell::new(Vec::new());
    assert_eq!(request_quit_action(Some(true), false, true, &mut dialog(0, &asked)), QuitAction::Quit);
    assert!(asked.borrow().is_empty());
    assert_eq!(
        request_quit_action(Some(true), true, true, &mut dialog((-363341223i32).cast_unsigned(), &asked)),
        QuitAction::Quit
    );
    assert_eq!(request_quit_action(Some(true), true, false, &mut dialog(QUIT_BUTTON_SAVE, &asked)), QuitAction::Cancel);
    assert_eq!(*asked.borrow(), vec![(1250538482, 714534177); 2]);
}

/// `RequestQuitFromRegion`: only the cancel button refuses. The pause is entered before the dialog and ended after the dialog-showing flag is cleared. A request made from inside the dialog is refused without showing a dialog or pausing.
#[test]
fn quit_from_region_guard_and_buttons() {
    assert!(quit_from_region_confirmed(|| (), || 0));
    assert!(quit_from_region_confirmed(|| (), || QUIT_BUTTON_SAVE));
    assert!(!quit_from_region_confirmed(|| (), || (-1970135184i32).cast_unsigned()));

    struct Pause<'a>(&'a RefCell<Vec<&'static str>>);
    impl Drop for Pause<'_> {
        fn drop(&mut self) {
            let showing = MAC_QUIT_DIALOG_IS_SHOWING.with(Cell::get);
            self.0.borrow_mut().push(if showing { "unpause showing" } else { "unpause" });
        }
    }
    let log = RefCell::new(Vec::new());
    let ok = quit_from_region_confirmed(
        || {
            log.borrow_mut().push("pause");
            Pause(&log)
        },
        || {
            log.borrow_mut().push("dialog");
            let inner = quit_from_region_confirmed(
                || {
                    log.borrow_mut().push("inner pause");
                },
                || {
                    log.borrow_mut().push("inner dialog");
                    0
                },
            );
            assert!(!inner);
            QUIT_BUTTON_QUIT
        },
    );
    assert!(ok);
    assert_eq!(*log.borrow(), ["pause", "dialog", "unpause"]);
    assert!(!MAC_QUIT_DIALOG_IS_SHOWING.with(Cell::get));
}

#[test]
fn quit_dialog_literals() {
    assert_eq!(QUIT_DIALOG, 173348381);
    assert_eq!(QUIT_FROM_REGION_DIALOG, 1247091532);
    assert_eq!(QUIT_DIALOG_ID, (-1433264305i32).cast_unsigned());
    assert_eq!(QUIT_SAVE_DISABLED_DIALOG, (1250538482, 714534177));
    assert_eq!(QUIT_SAVE_DISABLED_YES, (-363341223i32).cast_unsigned());
}
