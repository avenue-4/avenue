//! Radio, MySim, settings, the game's own dialogs (`modal`) and `game.command` (save, load, quit, ...).
//!
//! - `radio` comes from the sound engine's radio: the station's call sign and the song it plays.
//! - `mysims` lists the Sims the MySim agent keeps in the city.
//! - `settings` are the game's own option bytes (the ones the classic options dialogs write), read twice a
//!   second; `settings.set` writes the same byte and announces the change as the classic dialogs do.
//! - `modal` is the question the game asks, over a city and over the region. While the HUD is up the game's
//!   questions (message boxes, the generic notification and confirmation dialogs, the city edge prompts, the
//!   advisors' pop-ups and the tutorial's exit question) are asked without windows ([`av_win::question`]): the HUD
//!   shows the question's own title, text, answers, check box and advisor, `modal.answer` answers with the code of
//!   the chosen button, `modal.check` sets the check box and Escape gives the question's escape answer
//!   ([`QuestionKeys`]). A modal window the game still makes itself (a dialog not asked as a question yet) is
//!   mirrored from its window tree instead, and its answers press its buttons.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use av_iface::msg::{self, MessageId};
use av_iface::prelude::ctx;
use av_iface::{AdviceInterface, MySimInterface};
use av_ui::advisor_popup::PARAM_ADVICE;
use av_win::WinRef;
use av_win::controls::btn::{self, WinBtnInterface};
use av_win::message::{Message, msg as win_msg, vk};
use av_win::question::{self, Question};
use av_win::win::WinMessageFilter;
use avenue_ui::state::{ModalState, MySimState, RadioState, SettingChoice, SettingState, Value};
use avenue_ui::{GameCommand, MySimAction, UiCall, UiStateSnapshot};
use framework::message2::{Message2, MessageRef, StandardMessage};

use crate::view3_d_win::View3DWin;

/// Frames between two looks at the slow state (settings, MySims).
const SLOW_FRAMES: u32 = 30;
/// Frames between two reads of the same open dialog (the game can change its texts while it is up).
const MODAL_FRAMES: u32 = 15;

// The commands the classic menu and keys send.
const CMD_SAVE_CITY: u32 = 1_788_042_806;
const CMD_SNAPSHOT: u32 = 1_788_042_827;

/// Where the audio volumes sit in the preferences block (the audio record starts at byte 4).
const PREF_EFFECTS_VOLUME: usize = 8;
const PREF_MUSIC_VOLUME: usize = 12;

/// Where a setting is stored.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Store {
    /// A flag byte of the preferences.
    Flag(usize),
    /// The music volume, a level 0..=1 over the game's music volume range.
    Music,
    /// The effects volume, a level 0..=1 over the game's sound volume range.
    Effects,
}

/// One option the HUD's options window shows.
struct Def {
    id: &'static str,
    tab: &'static str,
    label: &'static str,
    kind: &'static str,
    store: Store,
}

/// The options, on the game's own preference bytes. Region labels and grid are the region screen's;
/// the game page's four flags are those of the classic game options dialog.
const DEFS: [Def; 9] = [
    Def {
        id: "cityNames",
        tab: "display",
        label: "Show city names over the region",
        kind: "toggle",
        store: Store::Flag(0xf05),
    },
    Def {
        id: "regionGrid",
        tab: "display",
        label: "Show the grid over the region",
        kind: "toggle",
        store: Store::Flag(0xf04),
    },
    Def {
        id: "pauseInBackground",
        tab: "display",
        label: "Pause the city when the window is in the background",
        kind: "toggle",
        store: Store::Flag(0x4a4),
    },
    Def { id: "music", tab: "audio", label: "Music", kind: "level", store: Store::Music },
    Def { id: "effects", tab: "audio", label: "Effects", kind: "level", store: Store::Effects },
    Def {
        id: "edgeScroll",
        tab: "game",
        label: "Scroll when the mouse reaches the screen edge",
        kind: "toggle",
        store: Store::Flag(0xf09),
    },
    Def {
        id: "disasterJump",
        tab: "game",
        label: "Jump to a disaster when it starts",
        kind: "toggle",
        store: Store::Flag(0xf08),
    },
    Def {
        id: "popups",
        tab: "game",
        label: "Show advisor and tutorial pop-ups",
        kind: "toggle",
        store: Store::Flag(0xf0b),
    },
    Def { id: "titledTips", tab: "game", label: "Titled tooltips", kind: "toggle", store: Store::Flag(0xf0a) },
];

// ---- Pure conversions -----------------------------------------------------------------------------------------------

/// The radio station as the HUD shows it: the call sign in capitals.
fn station_label(call_sign: [u8; 4]) -> String {
    let text: String = call_sign.iter().take_while(|b| **b != 0).map(|b| char::from(*b)).collect();
    text.trim().to_uppercase()
}

/// The song as the HUD shows it: the file's name without folders and extension, underscores as spaces.
fn track_label(path: &str) -> String {
    let name = path.rsplit(['/', '\\']).next().unwrap_or(path);
    let stem = name.rsplit_once('.').map_or(name, |(stem, _)| stem);
    stem.replace('_', " ").trim().to_owned()
}

/// A level 0..=1 from a stored volume in the game's volume range; a zero volume is a level of zero.
fn level_of(volume: u32, min: u32, max: u32) -> f32 {
    if volume == 0 || max <= min {
        return 0.0;
    }
    let level = volume.saturating_sub(min) as f32 / (max - min) as f32;
    (level.clamp(0.0, 1.0) * 100.0).round() / 100.0
}

/// The classic volume slider's position (0..=1000) for a level.
fn slider_of(level: f64) -> u32 {
    (level.clamp(0.0, 1.0) * 1000.0).round() as u32
}

/// The MySim's line under the name: job, age and home, whichever the game knows.
fn sim_detail(job: &str, age: i32, home: &str) -> String {
    let who = match (job.trim(), age > 0) {
        ("", true) => format!("{age}"),
        ("", false) => String::new(),
        (job, true) => format!("{job}, {age}"),
        (job, false) => job.to_owned(),
    };
    match (who.is_empty(), home.trim()) {
        (_, "") => who,
        (true, home) => home.to_owned(),
        (false, home) => format!("{who} \u{b7} {home}"),
    }
}

/// A MySim's mood as 0..=1 from the advisor mood the game reports (0..=6).
fn sim_mood(game_mood: i32) -> f32 {
    game_mood.clamp(0, 6) as f32 / 6.0
}

/// What the HUD shows of a question: its title and text (an advisor's without the markup advice texts carry), the
/// advisor's face, the check box, and the answers. The game lays its answers out with the affirmative one first; the
/// HUD puts it last (the primary button), so the answers come in reverse. Also returns, for each HUD button, the
/// code its answer ends the question with.
fn question_state(q: &Question, checked: bool) -> (ModalState, Vec<u32>) {
    let tidy = |raw: &str| if q.advisor.is_some() { plain_text(raw) } else { raw.trim().to_owned() };
    let answers: Vec<_> = q.answers.iter().rev().collect();
    let state = ModalState {
        title: tidy(&q.title),
        text: tidy(&q.text),
        buttons: answers.iter().map(|a| a.label.trim().to_owned()).collect(),
        advisor_role: q.advisor.and_then(super::advisors::role_of).unwrap_or_default().to_owned(),
        check: q.check.as_ref().map(|c| c.label.trim().to_owned()).unwrap_or_default(),
        checked: q.check.is_some() && checked,
    };
    (state, answers.iter().map(|a| a.code).collect())
}

/// One thing of a classic dialog's window tree.
#[derive(Clone, Debug, PartialEq, Eq)]
struct DialogNode {
    kind: NodeKind,
    caption: String,
    x: i32,
    y: i32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum NodeKind {
    /// Static text, or a line of an HTML window's document.
    Text,
    /// A push button the player answers with.
    Button,
    /// A check box or radio button: shown as text, since the HUD answers with buttons only.
    Check,
}

/// Text without the markup tags the advice texts may carry, and with the whitespace tidied.
fn plain_text(raw: &str) -> String {
    let raw = raw.split('\0').next().unwrap_or("");
    let mut out = String::with_capacity(raw.len());
    let mut in_tag = false;
    for c in raw.chars() {
        match c {
            '<' => in_tag = true,
            '>' if in_tag => {
                in_tag = false;
                out.push(' ');
            }
            _ if !in_tag => out.push(c),
            _ => {}
        }
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// What the HUD shows of a dialog: the title (the window's own caption, or a short first line over more text),
/// the body the dialog stands for (an advice's message) and then its texts top to bottom, and the answers. The
/// classic dialogs put the affirmative answer left, the HUD puts it last (the primary button), so the buttons come
/// right to left. Also returns, for each HUD button, the index of the node it stands for.
fn dialog_state(title: &str, body: &str, nodes: &[DialogNode]) -> (ModalState, Vec<usize>) {
    let mut texts: Vec<&DialogNode> = nodes.iter().filter(|n| n.kind != NodeKind::Button).collect();
    texts.sort_by_key(|n| (n.y / 8, n.x));
    let mut lines: Vec<String> = texts.iter().map(|n| n.caption.trim().to_owned()).filter(|c| !c.is_empty()).collect();
    if !body.trim().is_empty() {
        lines.insert(0, body.trim().to_owned());
    }
    let mut title = title.trim().to_owned();
    let plain = texts.iter().filter(|n| n.kind == NodeKind::Text).count();
    if title.is_empty()
        && body.trim().is_empty()
        && plain > 1
        && texts[0].kind == NodeKind::Text
        && lines[0].chars().count() <= 60
    {
        title = lines.remove(0);
    }
    let mut buttons: Vec<usize> = (0..nodes.len()).filter(|i| nodes[*i].kind == NodeKind::Button).collect();
    buttons.sort_by_key(|i| (nodes[*i].y / 8, nodes[*i].x));
    buttons.reverse();
    let state = ModalState {
        title,
        text: lines.join("\n"),
        buttons: buttons.iter().map(|i| nodes[*i].caption.trim().to_owned()).collect(),
        ..ModalState::default()
    };
    (state, buttons)
}

// ---- State kept between frames ---------------------------------------------------------------------------------------

/// The question the HUD shows, and the code each of its buttons answers with.
struct ShownQuestion {
    serial: u64,
    codes: Vec<u32>,
}

/// The open dialog the HUD shows, and the classic buttons its answers press.
struct OpenModal {
    window: u64,
    state: ModalState,
    buttons: Vec<WinRef>,
    /// Frames since it was read.
    age: u32,
}

thread_local! {
    /// Frames since the HUD opened.
    static FRAME: Cell<u32> = const { Cell::new(0) };
    /// The settings read last.
    static SETTINGS: RefCell<Vec<SettingState>> = const { RefCell::new(Vec::new()) };
    /// The MySims read last, and the game's objects behind them.
    static SIMS: RefCell<(Vec<MySimState>, Vec<Rc<dyn MySimInterface>>)> = const { RefCell::new((Vec::new(), Vec::new())) };
    /// The city generation [`SIMS`] was read for.
    static SIMS_CITY: Cell<u64> = const { Cell::new(0) };
    /// The question shown.
    static QUESTION: RefCell<Option<ShownQuestion>> = const { RefCell::new(None) };
    /// The dialog being mirrored.
    static MODAL: RefCell<Option<OpenModal>> = const { RefCell::new(None) };
}

/// Fills this area's fields of the HUD's state. Runs every frame: keep it cheap.
pub(super) fn read(_view: &View3DWin, snap: &mut UiStateSnapshot) {
    let frame = FRAME.get();
    FRAME.set(frame.wrapping_add(1));
    read_radio(&mut snap.radio);
    if frame % SLOW_FRAMES == 0 {
        refresh_settings();
    }
    if sims_due(frame, crate::app::city_generation()) {
        refresh_sims();
    }
    snap.settings = SETTINGS.with_borrow(Clone::clone);
    snap.mysims = SIMS.with_borrow(|s| s.0.clone());
    snap.modal = modal();
    snap.city.save_disabled = crate::sl::sc4().and_then(|a| a.city_iface()).is_some_and(|c| c.is_save_disabled());
}

/// The options for a HUD over the region (which has no city to read the rest from): read when they were never read
/// and then every [`SLOW_FRAMES`] frames, as the city does.
pub(super) fn read_settings(snap: &mut UiStateSnapshot) {
    let frame = FRAME.get();
    FRAME.set(frame.wrapping_add(1));
    if frame % SLOW_FRAMES == 0 || SETTINGS.with_borrow(Vec::is_empty) {
        refresh_settings();
    }
    snap.settings = SETTINGS.with_borrow(Clone::clone);
}

/// The radio's station and song.
pub(super) fn read_radio(radio: &mut RadioState) {
    let Some(r) = crate::app::sound::engine().and_then(|e| e.radio.clone()) else { return };
    radio.playing = r.is_on() && r.is_playing();
    if let Some(sign) = r.get_current_station_call_sign() {
        radio.station = station_label(sign);
    }
    if radio.playing {
        let mut song = String::new();
        r.get_current_song(&mut song);
        radio.track = track_label(&song);
    }
}

/// Whether the MySims must be read: at once for another city (dropping the last one's), else every
/// [`SLOW_FRAMES`] frames.
fn sims_due(frame: u32, city: u64) -> bool {
    let other_city = SIMS_CITY.replace(city) != city;
    if other_city {
        SIMS.set((Vec::new(), Vec::new()));
    }
    other_city || frame % SLOW_FRAMES == 0
}

/// Reads the options from the preferences.
fn refresh_settings() {
    let Some(prefs) = ctx().try_preferences() else { return };
    let (min_sound, max_music, max_sound, _, min_music) = av_audio::audio_preferences::tuner_vars();
    let list = DEFS
        .iter()
        .map(|d| SettingState {
            id: d.id.to_owned(),
            tab: d.tab.to_owned(),
            label: d.label.to_owned(),
            kind: d.kind.to_owned(),
            value: match d.store {
                Store::Flag(off) => Value::Bool(prefs.u8_at(off) != 0),
                Store::Music => level(level_of(prefs.u32_at(PREF_MUSIC_VOLUME), min_music, max_music)),
                Store::Effects => level(level_of(prefs.u32_at(PREF_EFFECTS_VOLUME), min_sound, max_sound)),
            },
            choices: Vec::<SettingChoice>::new(),
        })
        .collect();
    SETTINGS.set(list);
}

fn level(v: f32) -> Value {
    Value::from(f64::from(v))
}

/// Reads the MySims of the city.
fn refresh_sims() {
    let mut sims: Vec<Rc<dyn MySimInterface>> = Vec::new();
    if let Some(agent) = ctx().try_city().and_then(|c| c.get_my_sim_agent_simulator()) {
        agent.get_active_my_sims(&mut sims);
    }
    let states = sims
        .iter()
        .filter_map(|sim| {
            let advisor = sim.as_advisor()?;
            let mood =
                av_advisors::advisor_ui_advisor_win_proc::AdvisorUIAdvisorWinProc::get_advisor_mood(Some(&advisor));
            Some(MySimState {
                id: sim.get_slot().to_string(),
                name: advisor.get_personal_name().as_str().to_owned(),
                detail: sim_detail(sim.get_job_title().as_str(), sim.get_age(), sim.get_home_name().as_str()),
                mood: sim_mood(mood),
                commute: String::new(),
            })
        })
        .collect();
    SIMS.set((states, sims));
}

/// The question the game asks for the HUD: the open question, else a modal window the game made itself.
pub(super) fn modal() -> Option<ModalState> {
    let Some(open) = question::open() else {
        QUESTION.set(None);
        return modal_window();
    };
    MODAL.set(None);
    let (state, codes) = question_state(&open.question, open.checked);
    QUESTION.set(Some(ShownQuestion { serial: open.serial, codes }));
    Some(state)
}

/// A modal window the game made itself (a dialog not asked as a question): read when it opens and every few frames
/// while it stays up.
fn modal_window() -> Option<ModalState> {
    let Some(win) = av_win::services::wm().and_then(|wm| wm.get_modal_win()) else {
        MODAL.set(None);
        return None;
    };
    let handle = win.win().handle();
    let fresh = MODAL.with_borrow_mut(|m| match m {
        Some(m) if m.window == handle => {
            m.age += 1;
            m.age < MODAL_FRAMES
        }
        _ => false,
    });
    if !fresh && win.is_visible() {
        let advice = dialog_advice(&win);
        let mut nodes = Vec::new();
        let mut windows = Vec::new();
        collect(&win, advice.is_none(), &mut nodes, &mut windows, 0);
        let (title, body) = match &advice {
            Some(a) => (plain_text(a.get_text_title().to_char()), plain_text(a.get_text_message().to_char())),
            None => (win.get_caption(), String::new()),
        };
        let (state, order) = dialog_state(&title, &body, &nodes);
        let buttons = order.iter().filter_map(|i| windows.get(*i).cloned()).collect();
        MODAL.set(Some(OpenModal { window: handle, state, buttons, age: 0 }));
    }
    MODAL.with_borrow(|m| m.as_ref().filter(|m| m.window == handle).map(|m| m.state.clone()))
}

/// The advice an advisor's popup shows: the popup keeps it on its dialog window. None for any other dialog.
fn dialog_advice(win: &WinRef) -> Option<Rc<dyn AdviceInterface>> {
    win.get_param(PARAM_ADVICE)?.borrow().get_val_unknown::<dyn AdviceInterface>()
}

/// Walks a dialog's visible windows, keeping what the HUD shows: texts, check boxes and push buttons. An HTML
/// window's caption is only its class's name: its document's lines are its text, when `html_text` asks for them
/// (an advisor's popup gives its text from the advice instead).
fn collect(win: &WinRef, html_text: bool, nodes: &mut Vec<DialogNode>, windows: &mut Vec<WinRef>, depth: u32) {
    if depth > 12 || nodes.len() > 64 {
        return;
    }
    for child in win.win().children().iter() {
        if !child.is_visible() {
            continue;
        }
        if let Some(html) = av_win::html::as_html(&**child) {
            if html_text {
                let (mut x, mut y) = (0, 0);
                child.window_to_screen_coordinates(&mut x, &mut y);
                for caption in super::extras::document_lines(html) {
                    nodes.push(DialogNode { kind: NodeKind::Text, caption, x, y });
                    windows.push(child.clone());
                }
            }
            continue;
        }
        let caption = child.get_caption();
        let kind = match btn::as_btn(&**child) {
            Some(b) if b.get_style() == btn::style::RADIO_CHECK => Some(NodeKind::Check),
            Some(_) if child.is_enabled() => Some(NodeKind::Button),
            Some(_) => None,
            None => Some(NodeKind::Text),
        };
        if let Some(kind) = kind.filter(|_| !caption.trim().is_empty()) {
            let (mut x, mut y) = (0, 0);
            child.window_to_screen_coordinates(&mut x, &mut y);
            nodes.push(DialogNode { kind, caption, x, y });
            windows.push(child.clone());
        }
        collect(child, html_text, nodes, windows, depth + 1);
    }
}

// ---- Calls -----------------------------------------------------------------------------------------------------------

/// Runs this area's calls in the game; false when the call is not one of them.
pub(super) fn run(view: &View3DWin, call: &UiCall) -> bool {
    match call {
        UiCall::GameCommand(command) => game_command(view, *command),
        UiCall::SettingsSet { id, value } => settings_set(id, value),
        UiCall::MySimAct { action, id } => mysim_act(*action, id),
        _ => false,
    }
}

/// Whether the HUD that is up shows a theme built into the game; false when that cannot be told.
fn open_theme_is_builtin() -> bool {
    super::HUD.with(|h| h.try_borrow().is_ok_and(|h| h.as_ref().is_some_and(|hud| hud.is_builtin_theme)))
}

/// The save choice a leave-city command carries. None: the game must ask with its own dialog, because
/// a theme loaded from a folder is untrusted markup and may not answer for the player.
fn save_choice(command: GameCommand, builtin_theme: bool) -> Option<bool> {
    let save = !matches!(command, GameCommand::ExitRegionWithoutSaving | GameCommand::QuitWithoutSaving);
    builtin_theme.then_some(save)
}

/// Leaves the city for the region or the desktop. The built-in theme has already asked the one
/// question, so its answer is carried out directly.
fn leave_city(command: GameCommand, builtin_theme: bool) {
    let quit = matches!(command, GameCommand::Quit | GameCommand::QuitWithoutSaving);
    match (save_choice(command, builtin_theme), crate::sl::sc4()) {
        (Some(save), Some(app)) if quit => {
            app.quit_with_choice(save);
        }
        (Some(save), Some(app)) => {
            app.go_to_region_view_with_choice(save);
        }
        _ if quit => {
            ctx().sc4().request_quit(true, false);
        }
        _ => {
            ctx().sc4().request_go_to_region_view(true);
        }
    }
}

fn game_command(view: &View3DWin, command: GameCommand) -> bool {
    let execute = |id: u32| {
        ctx().command_server().execute_command_id(id);
    };
    match command {
        GameCommand::Save => execute(CMD_SAVE_CITY),
        GameCommand::Snapshot => execute(CMD_SNAPSHOT),
        GameCommand::ExitRegion
        | GameCommand::ExitRegionWithoutSaving
        | GameCommand::Quit
        | GameCommand::QuitWithoutSaving => leave_city(command, open_theme_is_builtin()),
        GameCommand::RadioToggle => {
            if let Some(r) = crate::app::sound::engine().and_then(|e| e.radio.clone()) {
                r.turn_on(!r.is_on());
            }
        }
        GameCommand::RadioNext => {
            if let Some(r) = crate::app::sound::engine().and_then(|e| e.radio.clone()) {
                r.play_next_song(true);
            }
        }
        GameCommand::DayNight => {
            // The next of the game's three day-night modes (the classic Day, Night and Cycle buttons), as its menu sets it.
            let Some(clock) = ctx().try_clock_24_hour() else { return true };
            let buttons = crate::view3_d_win::DAY_NIGHT_BUTTONS;
            let now = clock.get_visual_time_mode().0;
            let next = buttons.iter().position(|(_, mode)| *mode == now).map_or(0, |at| (at + 1) % buttons.len());
            view.do_day_night_menu(buttons[next].0);
        }
        // The game has no undo and no message log window; the log is a panel of the HUD's own theme (its state is
        // the theme's), so there is nothing for the game to run.
        GameCommand::Undo | GameCommand::MessageLog => return false,
    }
    true
}

/// Writes an option the way the classic dialogs do: into the preferences, then the change is announced.
pub(super) fn settings_set(id: &str, value: &Value) -> bool {
    if id == super::layout::SETTING_ID {
        return super::layout::set(value);
    }
    if id == super::layout::FPS_SETTING_ID {
        return super::layout::set_fps(value);
    }
    if id == super::compat::SETTING_ID {
        return super::compat::set(value);
    }
    let Some(def) = DEFS.iter().find(|d| d.id == id) else { return false };
    let Some(prefs) = ctx().try_preferences() else { return true };
    match def.store {
        Store::Flag(off) => {
            let Some(on) = value.as_bool().or_else(|| value.as_f64().map(|v| v != 0.0)) else { return true };
            prefs.set_u8(off, u8::from(on));
        }
        Store::Music | Store::Effects => {
            let Some(level) = value.as_f64() else { return true };
            let music = def.store == Store::Music;
            let (min_sound, _, _, _, min_music) = av_audio::audio_preferences::tuner_vars();
            let volume = av_audio::audio_preferences::AudioPreferencesWinProc::get_volume_from_slider_value(
                slider_of(level),
                u32::from(music),
            );
            let min = if music { min_music } else { min_sound };
            let at = if music { PREF_MUSIC_VOLUME } else { PREF_EFFECTS_VOLUME };
            prefs.set_u32(at, if volume > min { volume } else { 0 });
            apply_audio();
        }
    }
    let message = StandardMessage::new();
    message.set_type(<msg::PreferencesChanged as MessageId>::ID);
    let message: MessageRef = message;
    if let Some(ms2) = ctx().try_ms2() {
        ms2.message_post(&message, false);
    }
    ctx().sc4().save_preferences();
    refresh_settings();
    true
}

/// Has the sound system take the audio preferences as they stand now.
fn apply_audio() {
    if crate::app::sound::engine().is_none() {
        return;
    }
    let proc = av_audio::audio_preferences::AudioPreferencesWinProc::new();
    *proc.audio_prefs.borrow_mut() = Some(av_audio::audio_preferences::audio_prefs());
    proc.update_sound_sys();
}

/// Answers the question with the HUD's answer `index`, or presses the classic button behind it (over a city or the
/// region).
pub(super) fn modal_answer(index: usize) -> bool {
    let asked = QUESTION.with_borrow(|q| q.as_ref().map(|q| (q.serial, q.codes.get(index).copied())));
    if let Some((serial, code)) = asked {
        if !code.is_some_and(|code| question::answer(serial, code)) {
            crate::log_line!("avenue: html ui: modal.answer({index}): the question has no such answer");
        }
        return true;
    }
    let button = MODAL.with_borrow(|m| m.as_ref().and_then(|m| m.buttons.get(index).cloned()));
    match button.as_deref().and_then(|b| btn::as_btn(b)) {
        Some(b) => {
            b.button_activated();
        }
        None => crate::log_line!("avenue: html ui: modal.answer({index}): no such button in the open dialog"),
    }
    true
}

/// Checks or clears the check box of the question shown.
pub(super) fn modal_check(on: bool) -> bool {
    if let Some(serial) = QUESTION.with_borrow(|q| q.as_ref().map(|q| q.serial)) {
        question::set_checked(serial, on);
    }
    true
}

/// Escape on a question the game asks: the question ends with its escape answer, as Escape closes the dialog it
/// stands for. Registered with the window manager's key filters for as long as the questions are hosted, so it
/// works whether or not the HUD is up; any other key, or Escape without a question, goes on.
pub(super) struct QuestionKeys;

impl WinMessageFilter for QuestionKeys {
    fn do_message(&self, _window: Option<&WinRef>, m: &mut Message) -> bool {
        if m.msg_type != win_msg::KEY_FILTER_PRE || m.p2 != u64::from(win_msg::KEY_DOWN) {
            return false;
        }
        let key = m.envelope().map(|k| k.borrow().p1);
        if key != Some(u64::from(vk::ESCAPE)) {
            return false;
        }
        question::open().is_some_and(|open| question::escape(open.serial))
    }
}

/// What the MySim list's buttons do with a Sim.
fn mysim_act(action: MySimAction, id: &str) -> bool {
    // The Sims listed may still be those of a city since closed.
    if SIMS_CITY.get() != crate::app::city_generation() {
        return true;
    }
    let sim = SIMS.with_borrow(|s| s.1.iter().find(|sim| sim.get_slot().to_string() == id).cloned());
    let Some(sim) = sim else { return true };
    match action {
        MySimAction::Follow => {
            sim.find();
            sim.show_location();
        }
        MySimAction::Evict => {
            sim.delete_from_game();
            refresh_sims();
        }
        // Moving a Sim in goes through the game's own MySim picker, which has no call to make here.
        MySimAction::MoveIn => return false,
    }
    true
}

#[cfg(test)]
mod tests {
    /// The built-in theme's answer is carried out as given; any other theme gets the game's own question.
    #[test]
    fn only_the_builtin_theme_answers_the_save_question() {
        use avenue_ui::GameCommand::{ExitRegion, ExitRegionWithoutSaving, Quit, QuitWithoutSaving};
        for (command, save) in
            [(ExitRegion, true), (ExitRegionWithoutSaving, false), (Quit, true), (QuitWithoutSaving, false)]
        {
            assert_eq!(super::save_choice(command, true), Some(save), "{command:?}");
            assert_eq!(super::save_choice(command, false), None, "{command:?}");
        }
    }

    use super::*;

    fn node(kind: NodeKind, caption: &str, x: i32, y: i32) -> DialogNode {
        DialogNode { kind, caption: caption.to_owned(), x, y }
    }

    /// The radio names its stations by a four-letter call sign; the HUD shows it in capitals, and a song by its
    /// file name.
    #[test]
    fn radio_labels() {
        assert_eq!(station_label(*b"kmay"), "KMAY");
        assert_eq!(station_label([b'k', b'r', 0, 0]), "KR");
        assert_eq!(track_label("Radio/kmay/Late_Shift.wav"), "Late Shift");
        assert_eq!(track_label("C:\\Music\\Song.ogg"), "Song");
        assert_eq!(track_label(""), "");
    }

    /// The volume sliders store a volume between the game's minimum and maximum, and zero when off; the HUD
    /// shows a level 0..=1.
    #[test]
    fn volume_levels() {
        assert_eq!(level_of(0, 100, 1000), 0.0);
        assert_eq!(level_of(1000, 100, 1000), 1.0);
        assert_eq!(level_of(550, 100, 1000), 0.5);
        assert_eq!(level_of(5000, 100, 1000), 1.0);
        assert_eq!(level_of(10, 5, 5), 0.0);
        assert_eq!((slider_of(0.0), slider_of(0.5), slider_of(1.4), slider_of(-1.0)), (0, 500, 1000, 0));
    }

    /// A MySim's line shows what the game knows: job, age and home.
    #[test]
    fn sim_lines() {
        assert_eq!(sim_detail("Teacher", 34, "Maple Heights"), "Teacher, 34 \u{b7} Maple Heights");
        assert_eq!(sim_detail("", 34, ""), "34");
        assert_eq!(sim_detail("", 0, "Elm Ridge"), "Elm Ridge");
        assert_eq!(sim_detail("Cook", 0, ""), "Cook");
        assert_eq!((sim_mood(-3), sim_mood(3), sim_mood(9)), (0.0, 0.5, 1.0));
    }

    /// The reconcile-edges dialog: a message, a check box and two buttons, affirmative on the left. The HUD shows
    /// the message and the check box's text, and the buttons right to left so that the affirmative one is last.
    #[test]
    fn a_dialog_becomes_the_huds_modal() {
        let nodes = [
            node(NodeKind::Button, "Reconcile Now", 140, 207),
            node(NodeKind::Button, "Cancel", 330, 207),
            node(NodeKind::Check, "Don't prompt me again.", 165, 154),
            node(NodeKind::Text, "The edges of your city are at different altitudes.", 152, 90),
        ];
        let (state, order) = dialog_state("", "", &nodes);
        assert_eq!(state.title, "");
        assert_eq!(state.text, "The edges of your city are at different altitudes.\nDon't prompt me again.");
        assert_eq!(state.buttons, ["Cancel", "Reconcile Now"]);
        assert_eq!(order, [1, 0], "the HUD's first button is the classic dialog's second");
    }

    /// A dialog with its own caption uses it as the title; without one, a short first line over more text is it.
    #[test]
    fn dialog_titles() {
        let nodes = [node(NodeKind::Text, "Body", 0, 40), node(NodeKind::Button, "OK", 0, 90)];
        assert_eq!(dialog_state("Warning", "", &nodes).0.title, "Warning");
        let tutorial = [
            node(NodeKind::Text, "So You Want a Big, Rich City", 10, 5),
            node(NodeKind::Text, "This tutorial assumes that you know how.", 10, 40),
            node(NodeKind::Button, "Continue", 10, 200),
            node(NodeKind::Button, "Exit Tutorial", 250, 200),
        ];
        let (state, order) = dialog_state("", "", &tutorial);
        assert_eq!(state.title, "So You Want a Big, Rich City");
        assert_eq!(state.text, "This tutorial assumes that you know how.");
        assert_eq!(state.buttons, ["Exit Tutorial", "Continue"]);
        assert_eq!(order, [3, 2]);
    }

    /// An advisor's popup writes its advice into an HTML window. The HUD shows the advice's own title and message,
    /// without the markup the advice texts may carry, over the popup's buttons.
    #[test]
    fn an_advisors_popup_shows_its_advice() {
        assert_eq!(plain_text("Fire <b>Hazard</b>\0junk"), "Fire Hazard");
        assert_eq!(plain_text("Mayor,<br>build a\n  fire station."), "Mayor, build a fire station.");
        let nodes = [node(NodeKind::Button, "Go to", 20, 300), node(NodeKind::Button, "Close", 200, 300)];
        let (state, order) = dialog_state("Fire Hazard", "Mayor, build a fire station.", &nodes);
        assert_eq!(state.title, "Fire Hazard");
        assert_eq!(state.text, "Mayor, build a fire station.");
        assert_eq!(state.buttons, ["Close", "Go to"]);
        assert_eq!(order, [1, 0]);
    }

    /// An HTML window's caption is only its class's name ("HTML Window") and is never shown: an advisor's popup
    /// leaves the window out (its text comes from the advice), any other dialog shows the document's lines.
    #[test]
    fn an_html_window_shows_its_document_not_its_caption() {
        let add = |parent: &WinRef, child: WinRef| {
            assert!(parent.child_add(&child));
            child.set_flag(av_win::flags::VISIBLE | av_win::flags::ENABLED, true);
            child
        };
        let (wm, _gs) = av_win::testing::setup(800, 600);
        let dialog = add(&wm.get_main_window().unwrap(), av_win::controls::r#gen::WinGen::new());
        let html = av_win::html::WinHTML::new();
        let page = add(&dialog, html.clone());
        page.set_area(0, 0, 300, 200);
        let ok = add(&dialog, btn::WinBtn::new());
        ok.set_caption("OK");
        ok.set_area(0, 250, 80, 280);
        assert_eq!(page.get_caption(), "HTML Window");
        let page_html = b"<html><body><p>Fire Hazard</p><p>Build a fire station.</p></body></html>";
        assert!(html.set_document(page_html, ""), "SetDocument");
        let read = |html_text| {
            let (mut nodes, mut windows) = (Vec::new(), Vec::new());
            collect(&dialog, html_text, &mut nodes, &mut windows, 0);
            assert_eq!(nodes.len(), windows.len(), "one window per node");
            let state = dialog_state("", "", &nodes).0;
            (state.title, state.text, state.buttons)
        };
        assert_eq!(read(false), (String::new(), String::new(), vec!["OK".to_owned()]));
        assert_eq!(read(true), ("Fire Hazard".to_owned(), "Build a fire station.".to_owned(), vec!["OK".to_owned()]));
    }

    /// A question shows its own title and text, its check box and its answers with the affirmative one last (the
    /// primary button); each HUD button answers with the code of the dialog button it stands for. An advisor's
    /// question shows the advisor's face and its texts without the markup the advice texts carry.
    #[test]
    fn a_question_becomes_the_huds_modal() {
        use av_win::controls::msg_box::{button, style};
        let mut q = Question::message_box("Save the city first?", " City ", style::YES_NO_CANCEL).unwrap();
        q.check = Some(question::Check { id: 7, label: " Don't ask again ".into(), checked: false });
        let (state, codes) = question_state(&q, true);
        assert_eq!((state.title.as_str(), state.text.as_str()), ("City", "Save the city first?"));
        assert_eq!(state.buttons, ["Cancel", "No", "Yes"]);
        assert_eq!(codes, [button::CANCEL, button::NO, button::YES]);
        assert_eq!((state.check.as_str(), state.checked, state.advisor_role.as_str()), ("Don't ask again", true, ""));
        let safety = super::super::advisors::advisor_id("safety").unwrap();
        let advice = Question {
            title: "Fire <b>Hazard</b>".into(),
            text: "Mayor,<br>build a\n  fire station.".into(),
            answers: vec![question::Answer { label: "Close".into(), code: 1 }],
            escape: Some(1),
            advisor: Some(safety),
            ..Question::default()
        };
        let (state, codes) = question_state(&advice, true);
        assert_eq!((state.title.as_str(), state.text.as_str()), ("Fire Hazard", "Mayor, build a fire station."));
        assert_eq!((state.advisor_role.as_str(), state.check.as_str(), state.checked), ("safety", "", false));
        assert_eq!((state.buttons, codes), (vec!["Close".to_owned()], vec![1]));
    }

    /// While the game waits for an answer the HUD shows the open question; its answer, its check box and Escape end
    /// the question as the dialog's buttons, check box and Escape would. Other keys go on to the game.
    #[test]
    fn the_huds_answers_and_escape_end_the_question() {
        use av_win::controls::msg_box::{button, style};
        use av_win::platform::{CanvasEvent, WinEventQueue};
        let (wm, _gs) = av_win::testing::setup(800, 600);
        let (canvas, _sender) = WinEventQueue::new();
        wm.set_canvas(Some(canvas.clone()));
        let shown = Rc::new(RefCell::new(Vec::new()));
        let answer = Rc::new(Cell::new(true));
        {
            let (shown, answer) = (shown.clone(), answer.clone());
            av_win::testing::framework_with_idle(&wm, &canvas, move || {
                let Some(state) = modal() else { return };
                shown.borrow_mut().push(state.buttons.join("|"));
                if answer.get() {
                    assert!(modal_check(true));
                    assert!(modal_answer(1));
                }
            });
        }
        question::set_hosted(true);
        let mut q = Question::message_box("Save the city first?", "City", style::YES_NO_CANCEL).unwrap();
        q.check = Some(question::Check { id: 7, label: "Don't ask again".into(), checked: false });
        let reply = wm.ask(q.clone());
        assert_eq!((reply.code, reply.checked), (button::NO, true));
        answer.set(false);
        wm.register_key_filter(Rc::new(QuestionKeys));
        canvas.push(CanvasEvent::Key { kind: win_msg::KEY_DOWN, key: 65, key_flags: 0, repeat: 0 });
        canvas.push(CanvasEvent::Key { kind: win_msg::KEY_DOWN, key: vk::ESCAPE, key_flags: 0, repeat: 0 });
        let reply = wm.ask(q);
        question::set_hosted(false);
        assert_eq!((reply.code, reply.checked), (button::CANCEL, false));
        assert_eq!(shown.borrow().first().map(String::as_str), Some("Cancel|No|Yes"));
        assert_eq!(modal(), None, "no question is left open");
    }

    /// Every option has its own id, on a tab the options window has, and a kind its setting line draws.
    #[test]
    fn the_option_list_is_well_formed() {
        for (i, d) in DEFS.iter().enumerate() {
            assert!(["display", "audio", "game"].contains(&d.tab), "{}", d.id);
            assert!(["toggle", "level"].contains(&d.kind), "{}", d.id);
            assert_eq!(d.kind == "level", !matches!(d.store, Store::Flag(_)), "{}", d.id);
            assert!(DEFS.iter().skip(i + 1).all(|o| o.id != d.id), "{} twice", d.id);
        }
    }
}

#[cfg(test)]
mod city_cache_tests {
    use super::*;

    #[test]
    fn another_city_reads_the_sims_at_once() {
        assert!(sims_due(1, 7));
        assert!(!sims_due(2, 7));
        assert!(sims_due(3, 8));
        assert!(sims_due(SLOW_FRAMES, 8));
    }
}
