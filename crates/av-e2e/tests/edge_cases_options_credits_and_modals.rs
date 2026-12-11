//! Bug hunt: every dialog of the city view's options strip, opened and closed with clicks.
//! The main panel's "..." button shows the options strip: Exit to Region, Save City, Quit, Camera Mode, Photo Album, Graphic Options, Audio Options and Play Options. Each dialog runs its own modal loop inside the frame of the click, so the input for it is queued with the click (`Game::tap_then`).
//! Rounds, in Kensington (London), paused:
//! - Play Options: a toggle then Cancel; two toggles then Accept; Credits opened over it and closed, then Cancel.
//! - Graphic Options: a toggle then Cancel; two toggles then Accept.
//! - Audio Options: a toggle then Cancel; two toggles then Accept.
//! - Exit to Region: Cancel first, the city must still be open; then Quit: Cancel, the game must go on; last Exit to Region with "Save and Exit to Region".
//!   What must hold: each click opens exactly the expected modal windows (MSG_BEGIN_MODAL, as crates/av-test/tests/contract_options_dialogs.rs records them), each dialog is gone after its button (no modal window, no `mbDisplayed` flag, not on screen), Cancel and Accept of a twice toggled option leave the preferences byte as it was, Cancel of the exit and quit questions keeps the city and the clock, and Save and Exit reaches the region screen with the city still listed.

use std::cell::RefCell;
use std::rc::Rc;

use av_e2e::input::Script;
use av_e2e::{Game, e2e_test, original};
use framework::cast::*;

/// The main panel's "..." button that shows the options strip (UIR.TAB.views;
/// scenarios/golden/options_dialogs.lua OPTIONS_STRIP).
const OPTIONS_STRIP: &str = "0x8988bc94";
/// The strip's buttons (UI script 0x49889894 of SimCity_1.dat, children of 0xc98f49f1).
const STRIP_EXIT: &str = "0xc98f4f48";
const STRIP_QUIT: &str = "0x26c10a3e";
const STRIP_GRAPHIC: &str = "0x098f4f6c";
const STRIP_AUDIO: &str = "0xa98f4f88";
const STRIP_PLAY: &str = "0xca58ebb7";

/// Play Options' first preference button (`id::PREF_BUTTONS[0]`). Not the third one: that byte decides whether the terrain asks for the edge reconcile, which the harness's loads depend on.
const PLAY_TOGGLE: u32 = av_ui::game_preferences::id::PREF_BUTTONS[0].0;
/// The Graphic Options check button of the preferences window
/// (crates/av-ui/src/video_preferences.rs `id::F11`; UI script 0x8a7e052f).
const GRAPHIC_TOGGLE: u32 = 0x6a57_da54;
/// Audio Options' check button; it starts on when the audio preference is set. Accept and Cancel are the dialog's other two buttons.
const AUDIO_TOGGLE: u32 = 0x8a55_0c50;
const AUDIO_ACCEPT: u32 = 0xea55_09e4;
const AUDIO_CANCEL: u32 = 0xea55_09e3;
/// AudioPreferencesWinProc's dialog window (ShowDialog: CreateWindowFromScript of
/// {0, 0x96a006b0, 0xca53f06e} with ID 0xea53f5db; crates/av-audio/src/audio_preferences.rs).
const AUDIO_OPTIONS: u32 = 0xea53_f5db;
/// The window of both question dialogs, Exit to Region (script 0x6a553aa4) and Quit (script
/// 0x0a55161d), and their buttons (crates/avenue/src/app/core.rs QUIT_DIALOG_ID, QUIT_BUTTON_*).
const QUESTION: u32 = 0xaa92_1f4f;
const QUESTION_SAVE: u32 = 0x8a92_1f5b;
const QUESTION_CANCEL: u32 = 0x8a92_1f70;

const PLAY_OPTIONS: u32 = av_ui::game_preferences::GAME_WINDOW_INFO.2;
const GRAPHIC_OPTIONS: u32 = av_ui::video_preferences::VIDEO_WINDOW_INFO.2;
const CREDITS: u32 = av_ui::credits::CREDITS_WINDOW_INFO.2;

fn hx(id: u32) -> String {
    format!("0x{id:08x}")
}

/// Every `DoModalWin` seen: the window id of its MSG_BEGIN_MODAL on `MS()`.
#[derive(Default)]
struct ModalLog(RefCell<Vec<u32>>);

impl av_win::rz::MessageTarget for ModalLog {
    fn do_message(&self, msg: &mut av_win::Message) -> bool {
        if msg.msg_type == av_win::ids::MSG_BEGIN_MODAL {
            self.0.borrow_mut().push(msg.p1.trunc::<u32>());
        }
        true
    }
}

impl ModalLog {
    fn install() -> Result<Rc<ModalLog>, String> {
        let log = Rc::new(ModalLog::default());
        let target: Rc<dyn av_win::rz::MessageTarget> = log.clone();
        av_win::services::ms().ok_or("RZ::MS()")?.add_notification(&target, av_win::ids::MSG_BEGIN_MODAL);
        Ok(log)
    }

    fn len(&self) -> usize {
        self.0.borrow().len()
    }

    fn since(&self, n: usize) -> Vec<u32> {
        self.0.borrow()[n..].to_vec()
    }
}

/// Shows the options strip until `button` is on screen (the "..." button toggles the strip), with
/// the cursor moved off it afterwards, as the golden script does (the strip's tooltips follow it).
fn show_strip_button(g: &Game, button: &str) -> Result<(), String> {
    for _ in 0..2 {
        if g.visible(button) {
            return Ok(());
        }
        g.tap_path(OPTIONS_STRIP)?;
        g.hover(0, 0)?;
        g.frames(4);
    }
    g.ensure(g.visible(button), format!("the strip button {button} is not on screen after the options strip button"))
}

/// One round: the strip button `button` clicked with `script` queued for its dialogs; then the
/// modal windows it opened must be exactly `want`, none left open, none still on screen.
fn round(g: &Game, log: &ModalLog, label: &str, button: &str, script: &Script, want: &[u32]) -> Result<(), String> {
    show_strip_button(g, button)?;
    let n0 = log.len();
    g.tap_then(button, script)?;
    g.hover(1000, 20)?;
    g.frames(6);
    let seen = log.since(n0);
    g.note(format!("{label}: modal windows {:?}", seen.iter().map(|i| hx(*i)).collect::<Vec<_>>()));
    g.ensure(
        seen == want,
        format!(
            "{label}: the click opened the modal windows {:?}, expected {:?}",
            seen.iter().map(|i| hx(*i)).collect::<Vec<_>>(),
            want.iter().map(|i| hx(*i)).collect::<Vec<_>>()
        ),
    )?;
    if let Some(m) = g.modal() {
        return g.err(format!("{label}: modal window {} is still set after its buttons", hx(m)));
    }
    g.ensure(
        !av_ui::game_preferences::is_displayed() && !av_ui::video_preferences::is_displayed(),
        format!("{label}: an options dialog is still marked displayed (mbDisplayed)"),
    )?;
    for id in want {
        g.ensure(!g.visible(&hx(*id)), format!("{label}: dialog {} is still on screen", hx(*id)))?;
    }
    Ok(())
}

/// The preferences byte at `off` (spPreferences, what the options dialogs read and write).
fn pref(off: usize) -> Option<u8> {
    av_iface::prelude::ctx().try_preferences().map(|p| p.u8_at(off))
}

e2e_test!(
    /// Play, Graphic and Audio Options with Cancel and Accept, Credits over Play Options: each
    /// closes with its button, nothing stacks or stays, and a toggle cancelled or toggled back leaves
    /// the preference as it was.
    fn options_dialogs_and_credits_open_and_close(g) {
        let play = original!(
            "cSC4GamePreferencesWinProc::HandleControlMessage",
            "Cancel ends the dialog without writing the buttons; Accept writes them into spPreferences; Credits runs the credits dialog modally over it"
        );
        let video = original!(
            "cSC4VideoPreferencesWinProc::DoWinProcMessage",
            "Graphic Options' Cancel ends the dialog; Accept applies the buttons as they are"
        );
        let audio = original!(
            "cSC4AudioPreferencesWinProc::HandleControlMessage",
            "Audio Options' Cancel restores the copy InitDialog took; Accept saves the preferences"
        );
        let credits = original!(
            "cSC4CreditsWinProc::DoWinProcMessage",
            "the credits dialog's Close button (0xea59207d) ends its modal loop"
        );
        g.load_city_from_data("London", "City - Kensington.sc4", "Kensington")?;
        let log = ModalLog::install()?;
        let date0 = g.date()?;
        let tap = |id: u32| hx(id);
        let cancel = hx(av_ui::game_preferences::id::CANCEL);
        let accept = hx(av_ui::game_preferences::id::OK);
        let play_byte = av_ui::game_preferences::id::PREF_BUTTONS[0].1;

        // Play Options: toggle + Cancel, the preference unchanged.
        let p0 = pref(play_byte);
        let s = Script::new().wait(6).tap(&tap(PLAY_TOGGLE)).wait(4).tap(&cancel);
        round(g, &log, "play cancel", STRIP_PLAY, &s, &[PLAY_OPTIONS]).map_err(|e| format!("{play}: {e}"))?;
        g.ensure(pref(play_byte) == p0, format!("{play}: Cancel wrote the toggle: +{play_byte:#x} {p0:?} -> {:?}", pref(play_byte)))?;
        // Toggle twice + Accept: written, but as it was.
        let s = Script::new().wait(6).tap(&tap(PLAY_TOGGLE)).wait(4).tap(&tap(PLAY_TOGGLE)).wait(4).tap(&accept);
        round(g, &log, "play accept", STRIP_PLAY, &s, &[PLAY_OPTIONS]).map_err(|e| format!("{play}: {e}"))?;
        g.ensure(pref(play_byte) == p0, format!("{play}: Accept of a button toggled twice changed +{play_byte:#x}: {p0:?} -> {:?}", pref(play_byte)))?;
        // Credits over Play Options, its Close, then Play Options' Cancel.
        let s = Script::new()
            .wait(6)
            .tap(&hx(av_ui::game_preferences::id::CREDITS))
            .wait(12)
            .tap(&hx(av_ui::credits::ID_CLOSE_BUTTON))
            .wait(6)
            .tap(&cancel);
        round(g, &log, "credits", STRIP_PLAY, &s, &[PLAY_OPTIONS, CREDITS]).map_err(|e| format!("{credits}: {e}"))?;

        // Graphic Options: toggle + Cancel, then toggle twice + Accept.
        let s = Script::new().wait(6).tap(&tap(GRAPHIC_TOGGLE)).wait(4).tap(&cancel);
        round(g, &log, "graphic cancel", STRIP_GRAPHIC, &s, &[GRAPHIC_OPTIONS]).map_err(|e| format!("{video}: {e}"))?;
        let s = Script::new().wait(6).tap(&tap(GRAPHIC_TOGGLE)).wait(4).tap(&tap(GRAPHIC_TOGGLE)).wait(4).tap(&accept);
        round(g, &log, "graphic accept", STRIP_GRAPHIC, &s, &[GRAPHIC_OPTIONS]).map_err(|e| format!("{video}: {e}"))?;

        // Audio Options: toggle + Cancel, then toggle twice + Accept.
        let s = Script::new().wait(6).tap(&tap(AUDIO_TOGGLE)).wait(4).tap(&tap(AUDIO_CANCEL));
        round(g, &log, "audio cancel", STRIP_AUDIO, &s, &[AUDIO_OPTIONS]).map_err(|e| format!("{audio}: {e}"))?;
        let s = Script::new().wait(6).tap(&tap(AUDIO_TOGGLE)).wait(4).tap(&tap(AUDIO_TOGGLE)).wait(4).tap(&tap(AUDIO_ACCEPT));
        round(g, &log, "audio accept", STRIP_AUDIO, &s, &[AUDIO_OPTIONS]).map_err(|e| format!("{audio}: {e}"))?;

        // The city is the same and still paused; the clock did not move while the dialogs ran.
        g.ensure(g.in_city() && g.k.city_name().as_deref() == Some("Kensington"), "the options rounds left Kensington")?;
        g.ensure(g.date()? == date0, format!("the date moved during paused dialogs: {date0:?} -> {:?}", g.date()?))?;
        g.finish()?;
        g.check_state()
    }
);

e2e_test!(
    /// Exit to Region answered Cancel (still in the city), Quit answered Cancel (the game goes on),
    /// then Exit to Region answered "Save and Exit to Region": the region screen with the city.
    fn exit_and_quit_questions_cancel_then_save_and_exit(g) {
        let go = original!(
            "cSC4App::RequestGoToRegionView",
            "the exit question's Cancel returns false and keeps the city; Save and Exit saves, closes the city and makes the region screen"
        );
        let quit = original!(
            "cSC4App::RequestQuit",
            "the quit question's Cancel (0x8a921f70) is QuitAction::Cancel: nothing is saved or closed"
        );
        g.load_city_from_data("London", "City - Kensington.sc4", "Kensington")?;
        let log = ModalLog::install()?;
        let lots0 = g.city().lot_count()?;
        // Scripted modal dialogs show nothing and answer 0 while popups are off (the headless kernel's default), so they are switched on, as in a player's game.
        g.set_popups(true);

        let s = Script::new().wait(6).tap(&hx(QUESTION_CANCEL));
        round(g, &log, "exit cancel", STRIP_EXIT, &s, &[QUESTION]).map_err(|e| format!("{go}: {e}"))?;
        g.ensure(g.in_city() && !g.on_region_screen(), format!("{go}: Cancel left the city"))?;
        g.ensure(g.k.city_name().as_deref() == Some("Kensington"), format!("{go}: the city is {:?} after Cancel", g.k.city_name()))?;

        let s = Script::new().wait(6).tap(&hx(QUESTION_CANCEL));
        round(g, &log, "quit cancel", STRIP_QUIT, &s, &[QUESTION]).map_err(|e| format!("{quit}: {e}"))?;
        g.ensure(g.in_city(), format!("{quit}: Cancel left the city"))?;
        // The game goes on: a few days pass and the city is the same.
        g.set_popups(false);
        let d0 = g.date()?;
        g.run_days(3)?;
        let d1 = g.date()?;
        g.ensure(d1.day_number > d0.day_number, format!("{quit}: the clock did not move after the quit question: {d0:?} -> {d1:?}"))?;
        g.ensure(g.city().lot_count()? >= lots0 / 2, format!("{quit}: the city lost its lots after Cancel ({lots0} -> {})", g.city().lot_count()?))?;
        g.check_state()?;

        // Save and Exit: the city is saved and closed, the region screen comes back with it.
        g.pause();
        g.set_popups(true);
        let s = Script::new().wait(6).tap(&hx(QUESTION_SAVE)).wait(30).close_any_modal().wait(30).close_any_modal();
        show_strip_button(g, STRIP_EXIT)?;
        let n0 = log.len();
        g.tap_then(STRIP_EXIT, &s)?;
        let r = g.wait_until("the region screen after Save and Exit", 400, |g| g.on_region_screen() && !g.in_city());
        g.set_popups(false);
        r.map_err(|e| format!("{go}: {e}"))?;
        g.ensure(log.since(n0).first() == Some(&QUESTION), format!("{go}: the exit button opened {:?}, not the question {}", log.since(n0), hx(QUESTION)))?;
        g.frames(10);
        let tiles = g.region_tiles()?;
        g.ensure(
            tiles.iter().any(|t| t.established && t.name.as_deref() == Some("Kensington")),
            format!("{go}: the region shows no founded Kensington after Save and Exit; tiles {:?}", tiles.iter().map(|t| (t.rx, t.rz, t.established, t.name.clone())).collect::<Vec<_>>()),
        )?;

        // The saved city comes back by its tile.
        g.enter_city_by_click("Kensington")?;
        g.ensure(g.k.city_name().as_deref() == Some("Kensington"), format!("{go}: the city is {:?} after re-entering", g.k.city_name()))?;
        g.finish()?;
        g.check_invariants()
    }
);
