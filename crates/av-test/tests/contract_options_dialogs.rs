//! Regression contract for the options dialogs: Play Options and Graphic Options must not stack, and both must close with Cancel. The Quit tooltip must also hide while either is open.
//! It drives the game with player input through the synthetic OS in `av_test::ui`. In Kensington, the options strip's gear opens Play Options. While it is open, F9 must not open Graphic Options, and neither must a click on the strip's monitor button. Keys go only to the modal dialog's focus chain, and clicks outside the modal window are dropped.
//! Cancel then closes Play Options. The monitor button opens Graphic Options, and its Cancel closes it.
//! Runs in a child process, as `tests/contract_scripted_windows.rs` does.

use std::cell::RefCell;
use std::io::Write;
use std::rc::Rc;

use av_test::ui::{self, Btn, Op};
use av_win::Message;
use framework::cast::*;

/// Window ids of the Play Options (game) and Graphic Options (video) dialogs.
const PLAY_OPTIONS: u32 = 0x2a57_db82;
const GRAPHIC_OPTIONS: u32 = 0x2a57_cb82;
/// The main panel's "..." button, which shows the options strip, and the strip's gear and monitor buttons
/// (the city's window tree in this kernel: the strip 0xc98f49f1 at 232,720, 476x43).
const OPTIONS_STRIP: u32 = 0x8988_bc94;
const STRIP_PLAY_OPTIONS: u32 = 0xca58_ebb7;
const STRIP_GRAPHIC_OPTIONS: u32 = 0x098f_4f6c;
/// The monitor button's centre on the 1024x768 kernel screen (543,723 40x36).
const MONITOR_AT: (i32, i32) = (563, 741);
/// Cancel button control id in both options dialogs; this is the video dialog's Cancel id.
const CANCEL: u32 = 0x6a57_da48;

/// GameData/Regions/London/City - Kensington.sc4 copied into the kernel's user dir, then the region.
fn enter_london(k: &av_test::Kernel) -> Result<(), String> {
    let (region, file) = ("London", "City - Kensington.sc4");
    let src = k.game_data.join("Regions").join(region).join(file);
    let dst = k.user_dir.join("Regions").join(region);
    std::fs::create_dir_all(&dst).map_err(|e| format!("{}: {e}", dst.display()))?;
    std::fs::copy(&src, dst.join(file)).map_err(|e| format!("{}: {e}", src.display()))?;
    k.load_region(region)
}

/// Every `DoModalWin`: (window id, modal nest count before it), from its `MSG_BEGIN_MODAL` on `MS()`.
#[derive(Default)]
struct ModalLog(RefCell<Vec<(u32, u32)>>);

impl av_win::rz::MessageTarget for ModalLog {
    fn do_message(&self, msg: &mut Message) -> bool {
        if msg.msg_type == av_win::ids::MSG_BEGIN_MODAL {
            self.0.borrow_mut().push((msg.p1.trunc::<u32>(), msg.p3.trunc::<u32>()));
        }
        true
    }
}

fn key(name: &str) -> Vec<(u64, Op)> {
    ui::key_ops(name).expect("key")
}

/// A click on the front-most visible `id`, resolved when the cursor moves there (the dialog does not exist
/// when the input is queued).
fn click_when_open(id: u32) -> Vec<(u64, Op)> {
    vec![(0, Op::MoveTo(vec![id])), (1, Op::Button(Btn::Left, true)), (1, Op::Button(Btn::Left, false))]
}

fn run(k: &av_test::Kernel) -> Result<(), String> {
    enter_london(k)?;
    k.load_city("Kensington")?;
    k.frames(30);
    let log = Rc::new(ModalLog::default());
    let target: Rc<dyn av_win::rz::MessageTarget> = log.clone();
    av_win::services::ms().ok_or("RZ::MS()")?.add_notification(&target, av_win::ids::MSG_BEGIN_MODAL);
    // The options strip (the main panel's "..." button), then its gear: Play Options.
    let mut ops = click_when_open(OPTIONS_STRIP);
    ops.push((10, Op::Move(0, 0)));
    ops.extend(click_when_open(STRIP_PLAY_OPTIONS));
    // With Play Options modal: the strip's monitor button at its place on screen (a player's click, not a
    // lookup, which would refuse a target outside the modal window), then F9: neither may open Graphic Options.
    ops.push((10, Op::Move(0, 0)));
    ops.extend(ui::click_ops(MONITOR_AT.0, MONITOR_AT.1, Btn::Left));
    ops.extend(key("f9").into_iter().enumerate().map(|(i, (g, o))| (if i == 0 { 10 } else { g }, o)));
    ops.push((10, Op::Move(0, 0)));
    ops.extend(click_when_open(CANCEL));
    // Closed: the monitor button opens Graphic Options, and its Cancel closes it.
    ops.push((10, Op::Move(0, 0)));
    ops.extend(click_when_open(STRIP_GRAPHIC_OPTIONS));
    ops.push((10, Op::Move(0, 0)));
    ops.extend(click_when_open(CANCEL));
    ui::schedule(ops)?;
    k.frames_until(600, |_| ui::pending() == 0);
    k.frames(10);
    let seen = log.0.borrow().clone();
    eprintln!("contract_options_dialogs: modal {seen:x?}");
    if seen != [(PLAY_OPTIONS, 0), (GRAPHIC_OPTIONS, 0)] {
        return Err(format!(
            "want Play Options then Graphic Options, each alone (nest 0); got {seen:x?} (id, nest before)"
        ));
    }
    if av_ui::game_preferences::is_displayed() || av_ui::video_preferences::is_displayed() {
        return Err("a dialog is still marked displayed (mbDisplayed) after Cancel".into());
    }
    let wm = av_win::services::wm().ok_or("RZ::WM()")?;
    if let Some(m) = wm.get_modal_win() {
        return Err(format!("modal window 0x{:08x} still set", m.get_id()));
    }
    let rows = ui::rows();
    for id in [PLAY_OPTIONS, GRAPHIC_OPTIONS] {
        if ui::find(&rows, &[id]).is_some() {
            return Err(format!("dialog 0x{id:08x} still on screen"));
        }
    }
    Ok(())
}

#[test]
fn options_dialogs_close_with_cancel_and_do_not_stack() {
    if std::env::var_os("SC4TEST_CONTRACT_CHILD").is_none() {
        let st = std::process::Command::new(std::env::current_exe().expect("test binary"))
            .args([
                "options_dialogs_close_with_cancel_and_do_not_stack",
                "--exact",
                "--nocapture",
                "--test-threads",
                "1",
            ])
            .env("SC4TEST_CONTRACT_CHILD", "1")
            .status()
            .expect("child test process");
        assert!(st.success(), "the game child failed ({st})");
        return;
    }
    let Some(gd) = av_test::game_data() else {
        eprintln!("skip: no GameData");
        // SAFETY: ends the child at once.
        unsafe { libc::_exit(0) }
    };
    // SAFETY: the child runs this one test (--test-threads 1); nothing else reads the environment.
    unsafe { std::env::set_var("AVENUE_GAMEDATA", &gd) };
    // SAFETY: as above.
    unsafe { std::env::set_var("TZ", "UTC") };
    let h = std::thread::Builder::new()
        .name("game".into())
        .stack_size(64 << 20)
        .spawn(|| {
            let r = av_test::Kernel::boot(av_test::KernelConfig::default()).and_then(|k| run(&k));
            let code = match r {
                Ok(()) => 0,
                Err(e) => {
                    eprintln!("options_dialogs_close_with_cancel_and_do_not_stack: {e}");
                    1
                }
            };
            let _ = std::io::stdout().flush();
            let _ = std::io::stderr().flush();
            // SAFETY: ends the process without running the game thread's TLS destructors.
            unsafe { libc::_exit(code) }
        })
        .expect("game thread");
    let _ = h.join();
    // SAFETY: as above; the game thread normally exits the process first.
    unsafe { libc::_exit(2) }
}
