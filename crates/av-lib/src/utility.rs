//! Services are passed in through [`UtilityServices`] rather than looked up from global framework state, because av_lib cannot reach the framework globals, the window manager or av_win (Cargo.toml only lists av_iface, framework and persist). Each function receives the services it needs.
//! The narrow traits here expose only the slots this file calls. Those with a trait in av_iface get a general implementation.
//! The window-based functions (game delay window, grid popup string list menu, popup string list menu) use av_win directly via `av_win::services::wm()`. `sc4_get_resource_as_gz_file` provides the resource-to-file lookup.

use av_iface::msg::{self, MessageId};
use av_iface::prelude::ctx;
use std::ffi::c_void;
use std::rc::Rc;

use framework::EngineString;
use framework::Object;
use framework::cast::*;
use framework::message2::{Message2, MessageRef, MessageServer2Interface, StandardMessage};
// Only the tests (`use super::*`) name the record trait.
#[cfg(test)]
use av_iface::PersistDBRecord;
use av_iface::{
    AnimationTickManagerInterface, ApplicationInterface, CityInterface, PersistDBSerialRecord, PersistResourceKey,
    SimulatorInterface, WinInterface,
};

// ---------------------------------------------------------------------------------------------
// Services (what the original looks up in the framework and in the globals)
// ---------------------------------------------------------------------------------------------

/// WinMgrInterface, only the slots used here (crates/av-win/src/mgr.rs).
pub trait WinMgrUtil {
    /// Flushes the input message queue (`flush_input_message_queue`).
    fn flush_input_message_queue(&self);
    /// Reports whether this is modal (`is_modal`).
    fn is_modal(&self) -> bool;
}

/// Graphics system interface, with calls to pause and unpause drawing.
pub trait GraphicSystemPause {
    /// Pauses drawing (`pause_draw`).
    fn pause_draw(&self);
    /// Unpauses drawing (`unpause_draw`).
    fn unpause_draw(&self);
}

/// Pauses or resumes the animation system, depending on the bool argument
/// (`pause_animation_system`).
pub trait AnimationTickPause {
    fn pause_animation_system(&self, pause: bool);
}
impl<T: AnimationTickManagerInterface + ?Sized> AnimationTickPause for T {
    fn pause_animation_system(&self, pause: bool) {
        AnimationTickManagerInterface::pause_animation_system(self, pause);
    }
}

/// Hidden pause and hidden resume of the simulator (`hidden_pause`, `hidden_resume`).
pub trait SimulatorPause {
    fn hidden_pause(&self);
    fn hidden_resume(&self);
}
impl<T: SimulatorInterface + ?Sized> SimulatorPause for T {
    fn hidden_pause(&self) {
        SimulatorInterface::hidden_pause(self);
    }
    fn hidden_resume(&self) {
        SimulatorInterface::hidden_resume(self);
    }
}

/// ApplicationInterface (`SL::spSC4` and the service SID 102 / iid 0x26CE01C0: the same object).
pub trait AppUtil {
    /// Gets whether popup dialogs are enabled (`get_popup_dialogs_enabled`).
    fn get_popup_dialogs_enabled(&self) -> bool;
    /// Walks from the app to the city, then to its 24-hour clock, and calls hidden pause on it with
    /// the flag (`hidden_pause_clock`), stopping at the first null (the last block of
    /// `GamePause`).
    fn hidden_pause_clock(&self, pause: bool);
}
impl<T: ApplicationInterface + ?Sized> AppUtil for T {
    fn get_popup_dialogs_enabled(&self) -> bool {
        ApplicationInterface::get_popup_dialogs_enabled(self)
    }
    fn hidden_pause_clock(&self, pause: bool) {
        if let Some(city) = self.get_city()
            && let Some(clock) = city.get24_hour_clock()
        {
            clock.hidden_pause(pause);
        }
    }
}

/// Gets the UI lock count of the city (`ui_get_lock_count`).
pub trait CityLock {
    fn ui_get_lock_count(&self) -> i32;
}
impl<T: CityInterface + ?Sized> CityLock for T {
    fn ui_get_lock_count(&self) -> i32 {
        CityInterface::ui_get_lock_count(self)
    }
}

/// UIScriptService (iid 0xFA3562FA, SID 0x5A356E15).
pub trait UIScriptService {
    /// Creates a window from a script resource key, with a parent and id
    /// (`create_window_from_script`).
    fn create_window_from_script(
        &self,
        key: &PersistResourceKey,
        parent: Option<&Rc<dyn WinInterface>>,
        id: u32,
    ) -> Option<Rc<dyn WinInterface>>;
    /// Creates a window from a script resource key, with a parent, id, an interface id and an
    /// output pointer (`create_window_from_script_iid`).
    fn create_window_from_script_iid(
        &self,
        key: &PersistResourceKey,
        parent: Option<&Rc<dyn WinInterface>>,
        id: u32,
        riid: u32,
        ppv: *mut *mut c_void,
    ) -> bool;
    /// The dialog the script lays out for its window `id`, described without creating any window (what a question
    /// a front end hosts is made of). `None` when the script or the window is missing, or the service cannot
    /// describe scripts.
    fn describe_window_from_script(&self, key: &PersistResourceKey, id: u32) -> Option<av_win::question::Layout> {
        let _ = (key, id);
        None
    }
}
/// ID of the UI script system service, looked up as the pair `0x5a356e15` / `0xfa3562fa`. It creates windows from script resources.
pub const SID_UI_SCRIPT_SERVICE: u32 = 0x5a35_6e15;
/// UIScriptService's IID.
pub const IID_IGZ_UI_SCRIPT_SERVICE: u32 = 0xfa35_62fa;
framework::interface_id!(dyn UIScriptService = IID_IGZ_UI_SCRIPT_SERVICE);

/// The language utility's money-string formatter (`make_money_string`), taking a 64-bit value, an
/// output string, and an optional symbol string.
/// It is the language manager's utility at index 0.
pub trait LanguageUtilityMoney {
    fn make_money_string(&self, value: i64, out: &mut EngineString, symbol: Option<&EngineString>) -> bool;
}

/// What this module looks up in the framework and globals. `None` stands for a null pointer.
#[derive(Default, Clone, Copy)]
pub struct UtilityServices<'a> {
    /// `GetKeyState` do `MacWin32`: bit 15 = apertado.
    pub get_key_state: Option<&'a dyn Fn(i32) -> i16>,
    /// `WM()` / WinMgrInterface service (iid 0x5A4, SID 0xA4175A5E).
    pub wm: Option<&'a dyn WinMgrUtil>,
    /// `SL::spCity`.
    pub city: Option<&'a dyn CityLock>,
    /// `SL::spSC4` and the ApplicationInterface service.
    pub app: Option<&'a dyn AppUtil>,
    /// `SL::spMS2`.
    pub ms2: Option<&'a dyn MessageServer2Interface>,
    /// GraphicSystemInterface service.
    pub gs: Option<&'a dyn GraphicSystemPause>,
    /// AnimationTickManagerInterface service (iid 0x86ACA2EC, SID 0x86ACA2ED).
    pub atm: Option<&'a dyn AnimationTickPause>,
    /// SimulatorInterface service (iid 0x46957A59, SID 0x86958C4E).
    pub sim: Option<&'a dyn SimulatorPause>,
    /// UIScriptService service.
    pub ui_script: Option<&'a dyn UIScriptService>,
    /// `LM()->GetLanguageUtility(0)`.
    pub language_utility: Option<&'a dyn LanguageUtilityMoney>,
}

/// Static initialisation is empty. The header constants (percentage, colour and resource families) are `const`s of their owning crates, so there is nothing to set up at startup.
pub fn utility_static_init() {}

// ---------------------------------------------------------------------------------------------
// Diálogos modais
// ---------------------------------------------------------------------------------------------

/// Returns false while a mouse button is held (virtual keys 1, 4, 2, checked in that order), when a modal window is open, or when there is no city or the UI is locked. The window manager is not null-checked here.
pub fn get_popup_modal_dialogs_safe(svc: &UtilityServices) -> bool {
    let key = svc.get_key_state.expect("GetKeyState");
    for vk in [1, 4, 2] {
        if key(vk) < 0 {
            return false;
        }
    }
    let wm = svc.wm.expect("cIGZWinMgr: the original calls it without a null check");
    if wm.is_modal() {
        return false;
    }
    match svc.city {
        Some(city) => city.ui_get_lock_count() == 0,
        None => false,
    }
}

/// Returns the game service's popup-dialogs-enabled flag, or `false` when there is no game service.
pub fn get_popup_modal_dialogs_enabled(svc: &UtilityServices) -> bool {
    match svc.app {
        Some(app) => app.get_popup_dialogs_enabled(),
        None => false,
    }
}

// ---------------------------------------------------------------------------------------------
// AutoDisableAppSwitching
// ---------------------------------------------------------------------------------------------

/// AutoDisableAppSwitching: on the Mac the constructor and the destructor are empty.
pub struct AutoDisableAppSwitching;

impl AutoDisableAppSwitching {
    /// Constructor is a no-op; the guard only marks the scope.
    pub fn new() -> Self {
        AutoDisableAppSwitching
    }
}

impl Default for AutoDisableAppSwitching {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for AutoDisableAppSwitching {
    /// Destructor is a no-op.
    fn drop(&mut self) {}
}

// ---------------------------------------------------------------------------------------------
// AutoFlushInputMessageQueue
// ---------------------------------------------------------------------------------------------

/// The timer (unit 4) that `AutoFlushInputMessageQueue` keeps.
/// The framework does not have a timer type yet; whoever constructs it passes one already created
/// with `Units = 4`.
pub trait TimerOps {
    /// Starts the timer.
    fn start(&mut self);
    /// Returns the time elapsed since the timer started.
    fn get_elapsed_time(&self) -> u32;
    /// Restarts the timer and returns the elapsed time.
    fn restart(&mut self) -> u32;
}

/// Auto-flush of the input message queue, with its interval and timer.
pub struct AutoFlushInputMessageQueue<'a> {
    interval: u32,
    timer: Box<dyn TimerOps + 'a>,
    wm: Option<&'a dyn WinMgrUtil>,
}

impl<'a> AutoFlushInputMessageQueue<'a> {
    /// Stores the interval, builds the timer (unit 4) and starts it.
    pub fn new(interval: u32, mut timer: Box<dyn TimerOps + 'a>, wm: Option<&'a dyn WinMgrUtil>) -> Self {
        timer.start();
        Self { interval, timer, wm }
    }

    /// Before the interval has passed, returns the elapsed time without flushing. Once it has passed, empties the window manager's input queue (if one is present) and restarts the timer.
    pub fn flush(&mut self) -> u32 {
        let elapsed = self.timer.get_elapsed_time();
        if elapsed < self.interval {
            return elapsed;
        }
        if let Some(wm) = self.wm {
            wm.flush_input_message_queue();
        }
        self.timer.restart()
    }
}

impl Drop for AutoFlushInputMessageQueue<'_> {
    /// Flushes the queue on drop.
    fn drop(&mut self) {
        self.flush();
    }
}

// ---------------------------------------------------------------------------------------------
// GamePause / AutoGamePause
// ---------------------------------------------------------------------------------------------

/// `pause` selects pausing or resuming. The other four select drawing, animations, simulation and the city clock.
pub fn pause_game(pause: bool, graphics: bool, animation: bool, simulation: bool, clock: bool, svc: &UtilityServices) {
    if graphics && let Some(gs) = svc.gs {
        if pause { gs.pause_draw() } else { gs.unpause_draw() }
    }
    if animation && let Some(atm) = svc.atm {
        atm.pause_animation_system(pause);
    }
    if simulation && let Some(sim) = svc.sim {
        if pause { sim.hidden_pause() } else { sim.hidden_resume() }
    }
    if !clock {
        return;
    }
    if let Some(app) = svc.app {
        app.hidden_pause_clock(pause);
    }
}

/// AutoGamePause: bytes +0..+3 guardam os quatro bools.
pub struct AutoGamePause<'a> {
    flags: [bool; 4],
    svc: UtilityServices<'a>,
}

impl<'a> AutoGamePause<'a> {
    /// Constructor pauses the game with the given graphics, animation, simulation and clock flags.
    pub fn new(graphics: bool, animation: bool, simulation: bool, clock: bool, svc: UtilityServices<'a>) -> Self {
        let flags = [graphics, animation, simulation, clock];
        pause_game(true, flags[0], flags[1], flags[2], flags[3], &svc);
        Self { flags, svc }
    }
}

impl Drop for AutoGamePause<'_> {
    /// Drop resumes the game (pause set to false).
    fn drop(&mut self) {
        let f = self.flags;
        pause_game(false, f[0], f[1], f[2], f[3], &self.svc);
    }
}

// ---------------------------------------------------------------------------------------------
// Strings
// ---------------------------------------------------------------------------------------------

/// The currency symbol is '§' (UTF-8 C2 A7). Formatting is delegated to the language utility's money-string formatter.
pub fn format_money_string(value: i64, out: &mut EngineString, svc: &UtilityServices) {
    let symbol = EngineString::from_str("\u{a7}");
    let lu = svc.language_utility.expect("RZ::LM()->GetLanguageUtility(0)");
    lu.make_money_string(value, out, Some(&symbol));
}

/// The language utility at index 0 of the language manager, as the [`LanguageUtilityMoney`] trait
/// that [`format_money_string`] calls.
pub struct LanguageMoney(pub Rc<dyn av_win::controls::value_support::LanguageUtility>);

impl LanguageUtilityMoney for LanguageMoney {
    fn make_money_string(&self, value: i64, out: &mut EngineString, symbol: Option<&EngineString>) -> bool {
        let mut s = String::new();
        let r = self.0.make_money_string(value, &mut s, symbol.map(av_iface::EngineString::to_char));
        *out = EngineString::from_str(&s);
        r
    }
}

/// Variant that takes the language utility directly (language 0). There is no check for a missing utility, which panics here.
pub fn make_money_string_lm(value: i64, out: &mut EngineString) {
    let lu =
        LanguageMoney(av_win::controls::value_support::language_utility().expect("RZ::LM()->GetLanguageUtility(0)"));
    let svc = UtilityServices { language_utility: Some(&lu), ..Default::default() };
    format_money_string(value, out, &svc);
}

/// Walks the string character by character and truncates at the last whole character that fits in `max_len` bytes, so multi-byte characters are never split. Returns true if it truncated.
/// `get_char_length` stands in for the window library's character-length routine, because av_lib does not depend on that library.
pub fn limit_string_length(
    s: &mut EngineString,
    max_len: u32,
    get_char_length: &dyn Fn(&[u8], u32, i32) -> u32,
) -> bool {
    let len = s.strlen().trunc::<u32>();
    let mut pos: u32 = 0;
    if len != 0 {
        let data = s.as_str().as_bytes();
        loop {
            let c = get_char_length(&data[pos as usize..], len - pos, -2);
            if c == 0 {
                break;
            }
            let next = c + pos;
            if next <= max_len {
                pos = next;
            }
            if len <= pos || next > max_len {
                break;
            }
        }
    }
    if pos >= len {
        return false;
    }
    s.resize(pos as usize);
    true
}

// ---------------------------------------------------------------------------------------------
// Janelas por script
// ---------------------------------------------------------------------------------------------

/// Fetches the UI script service from the framework (see [`SID_UI_SCRIPT_SERVICE`]) and asks it to create the window. Returns null if there is no service.
pub fn create_window_from_script(
    key: &PersistResourceKey,
    parent: Option<&Rc<dyn WinInterface>>,
    id: u32,
) -> Option<Rc<dyn WinInterface>> {
    let ui = ui_script_service()?;
    ui.create_window_from_script(key, parent, id)
}

/// The dialog a script lays out for its window `id`, without any window: see
/// [`UIScriptService::describe_window_from_script`].
pub fn describe_window_from_script(key: &PersistResourceKey, id: u32) -> Option<av_win::question::Layout> {
    ui_script_service()?.describe_window_from_script(key, id)
}

/// Creates a window from a script resource key under the given parent window.
pub fn create_window_from_script_key(
    key: &PersistResourceKey,
    parent: Option<&Rc<dyn WinInterface>>,
    id: u32,
    svc: &UtilityServices,
) -> Option<Rc<dyn WinInterface>> {
    svc.ui_script?.create_window_from_script(key, parent, id)
}

/// Variant that also takes an interface ID and returns the created object through an out-pointer.
pub fn create_window_from_script_iid(
    key: &PersistResourceKey,
    parent: Option<&Rc<dyn WinInterface>>,
    id: u32,
    riid: u32,
    ppv: *mut *mut c_void,
    svc: &UtilityServices,
) -> bool {
    match svc.ui_script {
        Some(ui) => ui.create_window_from_script_iid(key, parent, id, riid, ppv),
        None => false,
    }
}

// ---------------------------------------------------------------------------------------------
// Navegador
// ---------------------------------------------------------------------------------------------

/// URL fixa de `ViewExternalWebBrowser`: `CFURLCreateWithBytes(.., 41, UTF8)`.
pub const EXTERNAL_WEB_URL: &str = "http://www.aspyr.com/games.php/mac/sc4rh/";

/// Ignores both arguments and opens the fixed publisher web URL. Opens it through `/usr/bin/open`, which has the same effect on macOS as a Launch Services call.
pub fn view_external_web_browser(_url: &EngineString, _flag: bool) -> bool {
    std::process::Command::new("/usr/bin/open").arg(EXTERNAL_WEB_URL).status().is_ok_and(|s| s.success())
}

// ---------------------------------------------------------------------------------------------
// Mensagens
// ---------------------------------------------------------------------------------------------

/// Message type for progress updates (`0x4A44667F`).
pub const K_MESSAGE_PROGRESS: u32 = <msg::Sc4MessageProgress as MessageId>::ID;

/// Returns false when no message service is available. Otherwise builds a standard message with the type, four data values and the optional unknown interface pointer. Posts it when `post` is set, otherwise sends it.
/// Reference counting is handled by the Rc rather than explicit add and release calls.
#[allow(clippy::too_many_arguments)]
pub fn broadcast_message2_inl(
    post: bool,
    msg_type: u32,
    d1: u32,
    d2: u32,
    d3: u32,
    d4: u32,
    unknown_iface: Option<Rc<dyn Object>>,
    svc: &UtilityServices,
) -> bool {
    let Some(ms2) = svc.ms2 else { return false };
    let msg = StandardMessage::new();
    msg.set_type(msg_type);
    msg.set_data(1, u64::from(d1));
    msg.set_data(2, u64::from(d2));
    msg.set_data(3, u64::from(d3));
    msg.set_data(4, u64::from(d4));
    msg.set_unknown(unknown_iface);
    let msg: MessageRef = msg;
    if post {
        ms2.message_post(&msg, false);
    } else {
        ms2.message_send(&msg);
    }
    true
}

/// Broadcasts the message by posting it rather than sending it.
pub fn broadcast_message2(
    msg_type: u32,
    d1: u32,
    d2: u32,
    d3: u32,
    d4: u32,
    unknown_iface: Option<Rc<dyn Object>>,
    svc: &UtilityServices,
) -> bool {
    broadcast_message2_inl(true, msg_type, d1, d2, d3, d4, unknown_iface, svc)
}

/// Broadcasts the message by sending it.
pub fn send_message2(
    msg_type: u32,
    d1: u32,
    d2: u32,
    d3: u32,
    d4: u32,
    unknown_iface: Option<Rc<dyn Object>>,
    svc: &UtilityServices,
) -> bool {
    broadcast_message2_inl(false, msg_type, d1, d2, d3, d4, unknown_iface, svc)
}

/// Sends a progress message carrying the value and a copy of the text, through the message service. No null check is made on that service.
pub fn send_progress_message(value: u32, text: &EngineString, svc: &UtilityServices) {
    let msg = StandardMessage::new();
    let copy = text.as_str().to_string();
    msg.set_type(K_MESSAGE_PROGRESS);
    msg.set_string(Some(copy));
    msg.set_data(1, u64::from(value));
    let msg: MessageRef = msg;
    svc.ms2.expect("SL::spMS2").message_send(&msg);
}

// ---------------------------------------------------------------------------------------------
// DisplayResourceError
// ---------------------------------------------------------------------------------------------

/// Default error text, used for codes outside 3..=20 and for codes 12 and 13.
pub const K_RESOURCE_ERROR_DEFAULT: &[u8] =
    b"Unable to find game data. This is likely an installation problem or operating system problem.";

/// Error texts for codes 3 through 20, one per language code page, as byte strings.
pub const K_RESOURCE_ERROR_TABLE: [&[u8]; 18] = [
    // 3
    b"Donn\xe9es du jeu introuvables. Il s'agit peut-\xeatre d'un probl\xe8me d'installation ou de syst\xe8me d'exploitation.",
    // 4
    b"Es k\xf6nnen keine Spieldateien gefunden werden. Dies ist wahrscheinlich ein des System- oder Installationsproblem.",
    // 5
    b"Impossibile trovare i dati del gioco. Probabilmente si tratta di un problema di installazione o del sistema operativo.",
    // 6
    b"No se encuentran los datos del juego. Puede deberse a un problema de la instalaci\xf3n o del sistema operativo",
    // 7
    b"Geen spelgegevens gevonden. Dit probleem houdt waarschijnlijk verband met de installatie of met het besturingssysteem.",
    // 8
    b"Kan ikke finde spil-data. Dette er formentlig et problem med installationen eller operativ systemet.",
    // 9
    b"Kan inte hitta speldata. Felet orsakades antagligen av ett installationsproblem eller ett problem med operativsystemet.",
    // 10
    b"Kan ikke finne spilldata. Dette er sannsynligvis et problem med installasjonen eller operativsystemet.",
    // 11
    b"Pelitiedostoja ei l\xf6ydy. Kyseess\xe4 on todenn\xe4k\xf6isesti joko asennusongelma tai k\xe4ytt\xf6j\xe4rjestelm\xe4n toimintaan liittyv\xe4 ongelma.",
    // 12
    b"Unable to find game data. This is likely an installation problem or operating system problem.",
    // 13
    b"Unable to find game data. This is likely an installation problem or operating system problem.",
    // 14
    b"N\xe3o foi poss\xedvel encontrar os dados do jogo. Provavelmente ocorreu um erro durante a instala\xe7\xe3o, ou com seu sistema operacional.",
    // 15
    b"\x83Q\x81[\x83\x80\x83f\x81[\x83^\x82\xf0\x94\xad\x8c\xa9\x82\xc5\x82\xab\x82\xdc\x82\xb9\x82\xf1\x81B\x83C\x83\x93\x83X\x83g\x81[\x83\x8b\x82\xe0\x82\xb5\x82\xad\x82\xcd\x82n\x82r\x82\xc9\x96\xe2\x91\xe8\x82\xaa\x94\xad\x90\xb6\x82\xb5\x82\xbd\x82\xe6\x82\xa4\x82\xc5\x82\xb7\x81B",
    // 16
    b"Nie mo\xbfna odnale\x9f\xe6 zainstalowanej gry. Powodem mo\xbfe by\xe6 niepoprawna instalacja gry b\xb9d\x9f b\xb3\xb9d systemu operacyjnego.",
    // 17
    b"\xce\xde\xb7\xa8\xd5\xd2\xb5\xbd\xd3\xce\xcf\xb7\xb5\xb5\xb0\xb8\xbc\xd0\xa3\xac\xcb\xc6\xba\xf5\xb7\xa2\xc9\xfa\xb0\xb2\xd7\xb0\xce\xca\xcc\xe2\xbb\xf2\xd7\xf7\xd2\xb5\xcf\xb5\xcd\xb3\xb5\xc4\xce\xca\xcc\xe2\xa1\xa3",
    // 18
    b"\xa7\xe4\xa4\xa3\xa8\xec\xb9C\xc0\xb8\xc0\xc9\xae\xd7\xa7\xa8\xa1A\xa6\xfc\xa5G\xb5o\xa5\xcd\xa6w\xb8\xcb\xb0\xdd\xc3D\xa9\xce\xa7@\xb7~\xa8t\xb2\xce\xaa\xba\xb0\xdd\xc3D\xa1C",
    // 19
    b"\xe4\xc1\xe8\xbe\xba\xa2\xe9\xcd\xc1\xd9\xc5\xe0\xa1\xc1 \xbb\xd1\xad\xcb\xd2\xcd\xd2\xa8\xe0\xa1\xd4\xb4\xa8\xd2\xa1\xa1\xd2\xc3\xb5\xd4\xb4\xb5\xd1\xe9\xa7\xe4\xc1\xe8\xb6\xd9\xa1\xb5\xe9\xcd\xa7 \xcb\xc3\xd7\xcd\xc3\xd0\xba\xba\xbb\xaf\xd4\xba\xd1\xb5\xd4\xa1\xd2\xc3\xc1\xd5\xbb\xd1\xad\xcb\xd2",
    // 20
    b"\xb0\xd4\xc0\xd3 \xb5\xa5\xc0\xcc\xc5\xcd\xb8\xa6 \xc3\xa3\xc0\xbb \xbc\xf6 \xbe\xf8\xbd\xc0\xb4\xcf\xb4\xd9. \xbc\xb3\xc4\xa1\xb0\xa1 \xc0\xdf\xb8\xf8\xb5\xc7\xbe\xfa\xb0\xc5\xb3\xaa OS\xbf\xcd \xb0\xfc\xb7\xc3\xb5\xc8 \xb9\xae\xc1\xa6\xb0\xa1 \xc0\xd6\xbd\xc0\xb4\xcf\xb4\xd9.",
];

/// The text chosen for the language.
pub fn resource_error_text(language: u32) -> &'static [u8] {
    match language.wrapping_sub(3) {
        i @ 0..=17 => K_RESOURCE_ERROR_TABLE[i as usize],
        _ => K_RESOURCE_ERROR_DEFAULT,
    }
}

/// Shows the error text for the language in a message box with flag 0. The message box function is passed in as `message_box`.
pub fn display_resource_error(language: u32, message_box: &dyn Fn(&[u8], u8)) {
    message_box(resource_error_text(language), 0);
}

// ---------------------------------------------------------------------------------------------
// Nomes de arquivo
// ---------------------------------------------------------------------------------------------

/// Writes a valid file name derived from `src` into `dst`, with no extra options.
fn make_file_name_valid(src: &EngineString, dst: &mut EngineString) {
    framework::file::make_file_name_valid(src, dst, None);
}

/// Writes a file-name-safe version of `src` into `dst`.
pub fn sanitize_file_name(src: &EngineString, dst: &mut EngineString) {
    sanitize_file_name_with(src, dst, &make_file_name_valid);
}

/// Body of the file-name sanitizer, with the validity step passed in as `mfnv`: copies the input
/// into a string, runs `mfnv` on it, erases one of the two spaces of each "  " (the search always
/// starts from the beginning, until none is found), trims it, and writes the result into `dst`.
pub fn sanitize_file_name_with(
    src: &EngineString,
    dst: &mut EngineString,
    mfnv: &dyn Fn(&EngineString, &mut EngineString),
) {
    let tmp = EngineString::from_str(src.as_str());
    let mut out = EngineString::new();
    mfnv(&tmp, &mut out);
    let mut s = out.as_str().to_string();
    while let Some(i) = s.find("  ") {
        s.remove(i);
    }
    let mut t = EngineString::from_str(&s);
    t.trim();
    dst.copy_from(&t);
}

// ---------------------------------------------------------------------------------------------
// Snapshot e recurso como arquivo
// ---------------------------------------------------------------------------------------------

/// Reads the colour buffer of the given rectangle through the graphics driver's snapshot extension and returns it as a shared buffer. Returns None when there is no driver or no extension.
pub fn take_snapshot(x: i32, y: i32, w: u32, h: u32) -> Option<Rc<dyn graphic::buffer::BufferInterface>> {
    let drv = ctx().try_g_driver()?;
    let ext = drv.query_snapshot_extension()?;
    ext.copy_color_buffer(x, y, w.cast_signed(), h.cast_signed(), None)
}

/// Runs `f`, drawing and the snapshot reads it performs with the 3D view at scale 1 when the frame is at a Retina scale. Without a graphics driver or the snapshot extension, `f` runs as it is.
/// While `f` runs, [`in_region_snapshot_scope`] is true, so the terrain view (`av_terrain::ste_terrain_view3_d::thumbnail_draws_all_rows`) draws every row of the region thumbnail. av_city does not depend on av_terrain.
pub fn snapshot_scope(f: &mut dyn FnMut()) {
    let _depth = SnapshotScopeDepth::enter();
    let Some(drv) = ctx().try_g_driver() else { return f() };
    match drv.query_snapshot_extension() {
        Some(ext) => ext.snapshot_scope(f),
        None => f(),
    }
}

/// Raises [`SNAPSHOT_SCOPE_DEPTH`] and lowers it on drop, also when `f` unwinds.
struct SnapshotScopeDepth;

impl SnapshotScopeDepth {
    fn enter() -> Self {
        THREAD_STATE.with(|tls| tls.snapshot_scope_depth.set(tls.snapshot_scope_depth.get() + 1));
        Self
    }
}

impl Drop for SnapshotScopeDepth {
    fn drop(&mut self) {
        THREAD_STATE.with(|tls| tls.snapshot_scope_depth.set(tls.snapshot_scope_depth.get() - 1));
    }
}

/// B0407 (port-only): true while a [`snapshot_scope`] is running on this thread (scopes nest).
pub fn in_region_snapshot_scope() -> bool {
    THREAD_STATE.with(|tls| tls.snapshot_scope_depth.get() > 0)
}

/// Class ID of the database serial-record-as-file object.
pub const CLSID_DB_SERIAL_RECORD_AS_FILE: u32 = 0x0a32_c0da;
/// Interface ID of the serial-record-as-file interface.
pub const IID_DB_SERIAL_RECORD_AS_FILE: u32 = 0x8a32_c0ac;
/// Interface ID of the file interface. The serial-record object answers queries for it with its embedded file subobject.
pub const IID_FILE: u32 = 0xe020_3645;

/// Class id under which `GetResourceAsFile` asks the component registry to create the record-as-file object.
pub const CLSID_GZ_DB_SERIAL_RECORD_AS_IGZ_FILE: u32 = 0x0a32_c0da;
/// Interface id requested together with the class id when creating the record-as-file object.
pub const IID_IGZ_DB_SERIAL_RECORD_AS_IGZ_FILE: u32 = 0x8a32_c0ac;
/// Interface id of the file interface, requested through the interface lookup into the output pointer.
pub const IID_IGZ_FILE: u32 = 0xe020_3645;

/// Interface exposing a serial database record as a file. Its own methods sit above the base unknown interface methods.
pub trait DBSerialRecordAsFileInterface: Object {
    /// Sets the DB serial record (`set_db_serial_record`).
    fn set_db_serial_record(&self, rec: Option<Rc<dyn PersistDBSerialRecord>>) -> bool;
    /// Gets the DB serial record (`get_db_serial_record`).
    fn get_db_serial_record(&self) -> Option<Rc<dyn PersistDBSerialRecord>>;
    /// The file subobject, as the reader interface that the file consumers in this port take
    /// (`as_igz_file`):
    /// the INI file reader and the image reader.
    fn as_igz_file(&self) -> Option<Rc<dyn framework::ini::IniFileSource>>;
}
framework::interface_id!(dyn DBSerialRecordAsFileInterface = IID_IGZ_DB_SERIAL_RECORD_AS_IGZ_FILE);

/// A serial database record viewed as a file. Only the methods that callers in this crate use are implemented. The file face is `framework::ini::IniFileSource`, which the ini file and network loaders read.
/// The class lives in this crate rather than the persistence module. The app's resource manager registers it with the component registry. Reference counting is handled by `Rc`.
pub struct DBSerialRecordAsFile {
    me: std::rc::Weak<DBSerialRecordAsFile>,
    /// The DB serial record, held through a shared reference.
    record: std::cell::RefCell<Option<Rc<dyn PersistDBSerialRecord>>>,
}

impl DBSerialRecordAsFile {
    /// Starts with the given record, or none. The record is held through a cloned `Rc`.
    pub fn new(rec: Option<Rc<dyn PersistDBSerialRecord>>) -> Rc<Self> {
        Rc::new_cyclic(|me| Self { me: me.clone(), record: std::cell::RefCell::new(rec) })
    }
    /// Stores the new record, taking a shared reference to it and dropping the previous one. Returns true.
    pub fn set_db_serial_record(&self, rec: Option<Rc<dyn PersistDBSerialRecord>>) -> bool {
        *self.record.borrow_mut() = rec;
        true
    }
    /// Returns the held record, if any.
    pub fn get_db_serial_record(&self) -> Option<Rc<dyn PersistDBSerialRecord>> {
        self.record.borrow().clone()
    }
    fn rec(&self) -> Option<Rc<dyn PersistDBSerialRecord>> {
        self.record.borrow().clone()
    }
    /// Current position in the record, or -1 when no record is held.
    pub fn position(&self) -> i32 {
        self.rec().map_or(-1, |r| r.get_position().cast_signed())
    }
    /// Size of the record, or 0 when no record is held.
    pub fn length(&self) -> u32 {
        self.rec().map_or(0, |r| r.get_size())
    }
    /// Seeks to the start. Returns 0 on success, or -1 on failure or when no record is held.
    pub fn seek_to_begin(&self) -> i32 {
        match self.rec() {
            Some(r) if r.seek_absolute(0) => 0,
            _ => -1,
        }
    }
    /// Reads up to the requested count into the buffer. The count is reduced to the bytes left after the current position.
    /// Returns false without a record.
    pub fn read_with_count(&self, buf: &mut [u8], count: &mut u32) -> bool {
        let Some(r) = self.rec() else { return false };
        let pos = r.get_position();
        let size = r.get_size();
        if count.wrapping_add(pos) > size {
            *count = size.wrapping_sub(pos);
        }
        let n = (*count as usize).min(buf.len());
        r.get_field_void(&mut buf[..n], *count)
    }
}

/// DBSerialRecordAsFileInterface (0x8a32c0ac): interface answers it with the object itself.
impl DBSerialRecordAsFileInterface for DBSerialRecordAsFile {
    /// Same as the public setter: keeps the new record, drops the old one, and returns true.
    fn set_db_serial_record(&self, rec: Option<Rc<dyn PersistDBSerialRecord>>) -> bool {
        DBSerialRecordAsFile::set_db_serial_record(self, rec)
    }
    /// Returns the held record, if any.
    fn get_db_serial_record(&self) -> Option<Rc<dyn PersistDBSerialRecord>> {
        DBSerialRecordAsFile::get_db_serial_record(self)
    }
    /// Returns this object viewed as the file interface.
    fn as_igz_file(&self) -> Option<Rc<dyn framework::ini::IniFileSource>> {
        self.me.upgrade().map(|f| f as Rc<dyn framework::ini::IniFileSource>)
    }
}

impl Object for DBSerialRecordAsFile {
    // Answers queries for the record-as-file interface, the base unknown interface, and the file interface. The file interface returns the file view.
    // Interfaces are listed in the order used for comparison.
    framework::interfaces! { DBSerialRecordAsFile {
        dyn DBSerialRecordAsFileInterface,
        dyn Object,
        dyn framework::file::FileInterface,
    } }
}

impl framework::file::FileInterface for DBSerialRecordAsFile {
    /// Always reports failure. This object cannot be opened through this call.
    fn open(&self, access: i32, create: i32, share: i32) -> bool {
        framework::ini::IniFileSource::open(self, access, create, share)
    }
    /// True when a record is held.
    fn is_open(&self) -> bool {
        framework::ini::IniFileSource::is_open(self)
    }
    /// Closes the held record, releases it, and clears the held reference. Returns false when no record is held, true otherwise.
    fn close(&self) -> bool {
        framework::ini::IniFileSource::close(self)
    }
    /// Current position, or -1 with no record.
    fn position(&self) -> i32 {
        DBSerialRecordAsFile::position(self)
    }
    /// Size of the record, or 0 with no record.
    fn length(&self) -> u32 {
        DBSerialRecordAsFile::length(self)
    }
    /// Seeks to the beginning. Returns 0 on success, -1 otherwise.
    fn seek_to_begin(&self) -> i32 {
        DBSerialRecordAsFile::seek_to_begin(self)
    }
    /// Seeks relative to the current position by `delta`. Returns the new position, or -1 without a record or when the seek fails.
    fn seek_to_relative_position(&self, delta: i32) -> i32 {
        match self.rec() {
            Some(r) if r.seek_relative(delta) => r.get_position().cast_signed(),
            _ => -1,
        }
    }
    /// Seeks to an absolute position. Returns that position on success, or -1 on failure.
    fn seek_to_position(&self, pos: u32) -> i32 {
        match self.rec() {
            Some(r) if r.seek_absolute(pos) => pos.cast_signed(),
            _ => -1,
        }
    }
    /// Reads into the buffer. Returns false without a record, otherwise reads the full buffer.
    fn read(&self, buf: &mut [u8]) -> bool {
        let Some(r) = self.rec() else { return false };
        let n = buf.len().trunc::<u32>();
        r.get_field_void(buf, n)
    }
    /// Reads up to the count into the buffer, clamped to the remaining bytes. Returns false without a record.
    fn read_with_count(&self, buf: &mut [u8], count: &mut u32) -> bool {
        DBSerialRecordAsFile::read_with_count(self, buf, count)
    }
    /// Writes the data into the record. Returns false without a record.
    fn write(&self, bytes: &[u8]) -> bool {
        framework::ini::IniFileSource::write(self, bytes)
    }
    /// True when a record is held.
    fn exists(&self) -> bool {
        framework::ini::IniFileSource::exists(self)
    }
    /// Returns an empty string, since this object has no path.
    fn get_path(&self) -> String {
        String::new()
    }
    /// Paths cannot be set on this object, so the call does nothing.
    fn set_path(&self, _path: &str) {}
    /// Reports the open modes: access 0, create 3, share 1. Returns false without a record.
    /// Access is always 1 here, because the resource loader only opens read-only records.
    fn get_open_modes(&self, access: &mut i32, create: &mut i32, share: &mut i32) -> bool {
        *access = 0;
        *create = 3;
        *share = 1;
        if self.record.borrow().is_none() {
            return false;
        }
        *access = framework::ini::IniFileSource::open_access(self);
        true
    }
    /// This object is a database record exposed as a file.
    fn is_db_serial_record_file(&self) -> bool {
        true
    }
}

impl framework::ini::IniFileSource for DBSerialRecordAsFile {
    /// Always returns false.
    fn open(&self, _access: i32, _create: i32, _share: i32) -> bool {
        false
    }
    /// True when a record is held.
    fn is_open(&self) -> bool {
        self.record.borrow().is_some()
    }
    /// Without a held record, returns false. Otherwise closes the record, releases it, clears the held reference, and returns true.
    fn close(&self) -> bool {
        let Some(r) = self.record.borrow_mut().take() else { return false };
        if let Some(db) = r.as_igz_persist_db_record() {
            db.close();
        }
        drop(r);
        true
    }
    /// True when a record is held.
    fn exists(&self) -> bool {
        self.record.borrow().is_some()
    }
    /// Paths cannot be set on this object, so the call does nothing.
    fn set_path(&self, _path: &str) {}
    /// Returns the access flags, fixed at 1 (read-only).
    /// The persistence trait does not expose the record's access flags yet, and the resource loader only opens read-only records.
    fn open_access(&self) -> i32 {
        if self.record.borrow().is_none() {
            return 0;
        }
        1
    }
    /// Returns the full contents: seeks to the beginning, then reads to the end.
    fn contents(&self) -> Vec<u8> {
        if self.seek_to_begin() != 0 {
            return Vec::new();
        }
        let len = self.length();
        let mut buf = vec![0u8; len as usize];
        let mut n = len;
        if !self.read_with_count(&mut buf, &mut n) {
            return Vec::new();
        }
        buf.truncate(n as usize);
        buf
    }
    /// Writes the data into the record. Returns false without a record.
    fn write(&self, bytes: &[u8]) -> bool {
        self.rec().is_some_and(|r| r.set_field_void(bytes))
    }
    fn is_db_record(&self) -> bool {
        true
    }
    /// Current position as an unsigned value. -1 wraps to `u32::MAX` when no record is held.
    fn position(&self) -> u32 {
        DBSerialRecordAsFile::position(self).cast_unsigned()
    }
    fn length(&self) -> u32 {
        DBSerialRecordAsFile::length(self)
    }
    /// Returns -1 when there is no record or when the relative seek fails; otherwise returns the record's current position.
    fn seek_to_relative_position(&self, delta: i32) -> u32 {
        match self.rec() {
            Some(r) if r.seek_relative(delta) => r.get_position(),
            _ => u32::MAX,
        }
    }
    /// Returns `pos` if the absolute seek succeeds, otherwise -1 (also -1 when there is no record).
    fn seek_to_position(&self, pos: u32) -> u32 {
        match self.rec() {
            Some(r) if r.seek_absolute(pos) => pos,
            _ => u32::MAX,
        }
    }
    /// Returns false when there is no record; otherwise reads into the buffer through the record's field read.
    fn read(&self, buf: &mut [u8]) -> bool {
        match self.rec() {
            Some(r) => r.get_field_void(buf, buf.len().trunc::<u32>()),
            None => false,
        }
    }
}

/// Opens the resource at `key` as a DB record through the resource manager, passing the write flag through. The resource manager is not checked for null.
/// Wraps the record in a serial-record file object and returns it as an `FileInterface`. Returns None if the record cannot be opened or the wrapper cannot be created; in those cases the record is closed. The record and serial record are released when the function returns.
pub fn get_resource_file(key: &PersistResourceKey, write: bool) -> Option<Rc<dyn framework::file::FileInterface>> {
    let rm = ctx().rm();
    // Holds the opened record until it is known to be usable.
    let mut rec = None;
    if !rm.open_db_record(key, &mut rec, write) {
        return None;
    }
    let rec = rec?;
    // Narrows the record to its serial-record interface.
    let mut out = None;
    if let Some(serial) = Rc::clone(&rec).as_serial_record() {
        // Creates the file wrapper instance for the serial record.
        if let Some(inst) = ctx().create::<dyn DBSerialRecordAsFileInterface>(CLSID_GZ_DB_SERIAL_RECORD_AS_IGZ_FILE) {
            // Takes the wrapper's file interface as the result.
            if let Some(file) = framework::object::role::<dyn framework::file::FileInterface, _>(&inst) {
                out = Some(file);
                // Hands the serial record to the wrapper.
                inst.set_db_serial_record(Some(serial));
            }
            // Releases the wrapper instance's own reference.
        }
    }
    if out.is_none() {
        // On failure, closes the record and returns None.
        rec.close();
    }
    out
}

// ---------------------------------------------------------------------------------------------
// WinGameDelay
// ---------------------------------------------------------------------------------------------

use crate::thread_state::THREAD_STATE;
use av_win::controls::grid::{CellCoordinates, WinGridData, WinGridInterface};
use av_win::{WinRef, Window};

/// Delay type 0 counts milliseconds; any other value counts `Paint` calls.
pub const DELAY_TYPE_TIME: u32 = 0;

/// The game delay window, holding the window, its delay type, a timer (unit 4), a wait value, and a
/// counter.
pub struct WinGameDelay {
    pub win: Window,
    pub delay_type: u32,
    pub timer: std::cell::RefCell<av_win::controls::grid::Timer>,
    pub delay: u32,
    pub count: std::cell::Cell<u32>,
}

impl WinGameDelay {
    pub fn new(delay: u32, delay_type: u32) -> Rc<WinGameDelay> {
        av_win::win::finish_new(WinGameDelay {
            win: Window::new(),
            delay_type,
            timer: std::cell::RefCell::new(av_win::controls::grid::Timer::new(4)),
            delay,
            count: std::cell::Cell::new(delay),
        })
    }

    /// Ends the modal with code 0: posts the end-modal message to the window manager
    /// (`gz_win_msg_post`).
    fn end_modal(&self) {
        if let Some(wm) = self.win.wm() {
            wm.win_msg_post(av_win::msg::END_MODAL, self.win.handle(), 0);
        }
    }
}

impl WinInterface for WinGameDelay {
    av_win::impl_win_plumbing!(win);

    /// Initialises the window base, starts the timer, and closes the modal immediately if the counter is already zero.
    fn init(&self) -> bool {
        av_win::win::base::init(self);
        {
            // Starts the timer. There is no matching stop, so no elapsed time is accumulated.
            let mut t = self.timer.borrow_mut();
            if !t.is_timer_running() {
                t.restart();
            }
        }
        let c = self.count.get().wrapping_sub(1);
        self.count.set(c);
        if c == 0 {
            self.end_modal();
        }
        true
    }

    fn on_paint(&self) -> bool {
        if self.delay_type == DELAY_TYPE_TIME {
            if self.timer.borrow().get_elapsed_time() < self.delay {
                return true;
            }
        } else {
            let c = self.count.get().wrapping_sub(1);
            self.count.set(c);
            if c != 0 {
                return true;
            }
        }
        self.end_modal();
        true
    }
}

impl Drop for WinGameDelay {
    /// Drop does nothing itself; the timer and window fields are released by their own drops.
    fn drop(&mut self) {}
}

/// Shows a modal game delay of `delay` units. The flag is inverted: `true` selects milliseconds (`DelayType` 0) and `false` counts `Paint` calls (`DelayType` 1).
/// The delay window is added to the window manager as a modal, then shut down and released. The window manager is not checked for null.
pub fn game_delay(delay: u32, use_millis: bool) {
    let win = WinGameDelay::new(delay, u32::from(use_millis ^ true));
    let win: WinRef = win;
    let wm = av_win::services::wm().expect("RZ::WM() (: not checked by the original)");
    wm.do_modal_win(&win); // +0x148
    win.shutdown(); // +0x28
    // Release: the end of the Rc.
}

// ---------------------------------------------------------------------------------------------
// WinGridPopupStringListMenu / DoPopupStringListMenu
// ---------------------------------------------------------------------------------------------

/// WinGridPopupStringListMenu: um WinGrid (0x400 B) com outros OnKeyDown/OnMouseUpL.
pub struct WinGridPopupStringListMenu {
    pub win: Window,
    pub grid: WinGridData,
}

impl WinGridPopupStringListMenu {
    /// Creates the popup grid with the fixed window ID 105471.
    pub fn new() -> Rc<WinGridPopupStringListMenu> {
        av_win::win::finish_new(WinGridPopupStringListMenu {
            win: Window::new(),
            grid: WinGridData::new(av_win::controls::grid::DEFAULT_FLAGS),
        })
    }

    /// Posts the end-modal message to the window manager, with the given code (`gz_win_msg_post`).
    fn end_modal(&self, code: u64) {
        if let Some(wm) = self.win.wm() {
            wm.win_msg_post(av_win::msg::END_MODAL, self.win.handle(), code);
        }
    }
}

/// Os slots de WinGrid (`grid_igzwin_overrides`!) menos os dois que a classe troca.
impl WinInterface for WinGridPopupStringListMenu {
    av_win::impl_win_plumbing!(win);

    fn query_interface(&self, iid: u32) -> bool {
        iid == av_win::controls::grid::IID_IGZWINGRID || av_win::win::base::query_interface(iid)
    }
    framework::delegate! { to self.grid, hooks self;
        fn do_message(&self, m: &mut av_win::Message) -> bool;
        fn init(&self) -> bool;
        fn shutdown(&self) -> bool;
        fn set_area(&self, l: i32, t: i32, r: i32, b: i32);
    }
    fn set_flag(&self, mask: u32, on: bool) -> u32 {
        self.grid.set_win_flag(self, mask, on)
    }
    fn set_fill_color_native(&self, native: u32) {
        self.grid.set_fill_color(self, native);
    }
    fn on_paint(&self) -> bool {
        self.grid.on_paint(self)
    }
    fn on_character(&self, _ch: i8) -> bool {
        false
    }
    framework::delegate! { to self.grid, hooks self;
        fn on_key_up(&self, key: u32, flags: u32) -> bool;
        fn on_set_focus(&self, old: Option<&WinRef>) -> bool;
        fn on_kill_focus(&self, new: Option<&WinRef>) -> bool;
        fn on_mouse_down_l(&self, x: i32, y: i32, flags: u32) -> bool;
        fn on_mouse_move(&self, x: i32, y: i32, flags: u32) -> bool;
        fn on_mouse_wheel(&self, x: i32, y: i32, flags: u32, delta: i32) -> bool;
    }

    /// Escape (27) closes the modal with -1 (`0xFFFFFFFF`).
    fn on_key_down(&self, key: u32, _flags: u32) -> bool {
        if key == 27 {
            self.end_modal(0xffff_ffff);
        }
        true
    }

    /// A click outside the window closes the modal with -1.
    /// A click on a cell selects that cell and closes the modal with its row index.
    fn on_mouse_up_l(&self, x: i32, y: i32, _flags: u32) -> bool {
        if !self.is_point_in_window_window_coordinates(x, y) {
            self.end_modal(0xffff_ffff);
            return true;
        }
        let mut result = 0i32;
        let mut cell = CellCoordinates::default();
        self.do_cursor_hit_test(x, y, &mut result, &mut cell);
        if result != 5 {
            return true;
        }
        self.add_cell_to_selection(cell.col, cell.row, true);
        self.end_modal(i64::from(cell.row).cast_unsigned());
        true
    }
}

impl WinGridInterface for WinGridPopupStringListMenu {
    fn grid_data(&self) -> &WinGridData {
        &self.grid
    }
    fn as_igz_win_grid(&self) -> &dyn WinGridInterface {
        self
    }
}

impl Drop for WinGridPopupStringListMenu {
    /// Drop does nothing itself; the grid base's drop (shutdown) runs afterwards.
    fn drop(&mut self) {
        let this: &WinGridPopupStringListMenu = self;
        this.grid.shutdown(this);
    }
}

/// Shows a modal drop-down list of the given texts at the given position.
/// Returns the chosen line index, or -1 if dismissed, and copies the chosen text into `out`.
pub fn do_popup_string_list_menu(
    parent: Option<&WinRef>,
    x: i32,
    y: i32,
    items: &[EngineString],
    out: Option<&mut EngineString>,
    id: u32,
) -> i32 {
    let (mut x, mut y) = (x, y);
    let wm = av_win::services::wm().expect("RZ::WM()");
    // Gets the main window (`get_main_window`).
    let main = wm.get_main_window();
    if let Some(w) = parent.cloned().or_else(|| main.clone()) {
        w.window_to_screen_coordinates(&mut x, &mut y); // +0x1e0
    }
    let main = main.expect("GetMainWindow");
    // Acquires the "Arial MT" font with arguments 0, 14, 0, true from the font service
    // (`font_acquire`).
    let fo = av_win::services::font_sys().expect("RZ::FO()");
    let font = fo.font_acquire("Arial MT", 0, 14, 0, true).expect("FontAcquire");

    let menu = WinGridPopupStringListMenu::new();
    menu.private_buffer(true); // +0x320
    menu.set_id(id); // +0x200
    let light = menu.make_fill_color(214, 219, 255); // +0x360
    let dark = menu.make_fill_color(94, 107, 172);
    menu.set_fill_color_rgb3(214, 219, 255); // +0x338
    menu.set_default_font_color(dark, 0); // +0x88
    menu.set_default_font_color(light, 1);
    menu.set_default_font_color(light, 4);
    menu.set_default_font_color(dark, 5);
    menu.set_gutters(3, 3, 3, 3); // +0xc0
    menu.act_like_a_listbox(1, 1, false); // +0xf0
    menu.set_grid_flag(8192); // +0x50
    menu.set_grid_flag(16384);
    menu.clear_grid_flag(2); // +0x60
    menu.clear_grid_flag(4);
    let n = items.len().trunc::<i32>();
    menu.set_cell_limits(1, n); // +0x180
    menu.make_drop_down(); // +0x458
    let mut max_w = 100;
    for s in items {
        let b = s.as_str().as_bytes();
        menu.set_cell_text_value(0, i32::MAX, Some(b), b.len().trunc::<u32>(), 1, false); // +0x380
        max_w = max_w.max(font.get_string_width(b)); // +0x180
    }
    let line_h = font.char_height(&[]); // +0x128 CharHeight(nullptr, 0)
    let mut h = n.wrapping_mul(line_h).wrapping_add(8);
    let w;
    if main.get_h() - y < h {
        // Gets the main window's height (`get_h`).
        let mh = main.get_h();
        menu.set_grid_flag(4);
        h = mh - y;
        w = max_w + 20;
    } else {
        w = max_w + 12;
    }
    if x + w > main.get_w() {
        x = main.get_w() - w - 4;
    }
    if x < 0 {
        x = 4;
    }
    menu.set_default_font(Some(font.clone())); // +0x78
    menu.set_column_width(0, 1, max_w + 6); // +0x208
    menu.set_row_height(0, n, line_h); // +0x218
    menu.win_move_to(x, y); // +0x1c0
    menu.set_size(w, h); // +0x1a8
    menu.set_selection(0, 0); // +0x158
    menu.refresh(); // +0x30
    let win: WinRef = menu.clone();
    let r = wm.do_modal_win(&win).cast_signed(); // +0x148
    if let Some(out) = out {
        if r == -1 {
            *out = EngineString::new(); // erase(0, npos)
        } else {
            // Gets the selection (`get_selection`) and its cell text value (`get_cell_text_value`).
            // Without a selection the original reads stack garbage; here `out` stays as it is.
            if let Some(c) = menu.get_selection()
                && let Some(t) = menu.get_cell_text_value(c.col, c.row)
            {
                *out = EngineString::from_str(&t);
            }
        }
    }
    menu.shutdown(); // +0x20; the Release (+0x10) of menu and of the source is the end of the Rc's.
    r
}

#[cfg(test)]
mod tests;

// The game's services, as looked up by this module.

/// The simulator service ID of `SysServPtr<SimulatorInterface, 0x8695664e, 0x46956659>`.
pub const SID_SIMULATOR: u32 = 0x4695_6659;

/// `SysServPtr<WinMgrInterface, 0x5a4, 0xa417445e>` (`WM()`) typed: GetSystemService(0xa417445e,
/// 0x5a4), the window manager the game's modal dialogs run their loop in.
pub fn win_mgr() -> Option<Rc<dyn av_win::mgr::WinMgrInterface>> {
    ctx().try_win_mgr()
}

/// Looks up the UI script service (IDs `0x5a356e15`, `0xfa3562fa`).
pub fn ui_script_service() -> Option<Rc<dyn UIScriptService>> {
    ctx().service::<dyn UIScriptService>(SID_UI_SCRIPT_SERVICE)
}

/// Creates a window from a script through the game's UI script service; returns nothing if the service is unavailable.
pub fn game_create_window_from_script(
    key: &PersistResourceKey,
    parent: Option<&Rc<dyn WinInterface>>,
    id: u32,
) -> Option<Rc<dyn WinInterface>> {
    ui_script_service()?.create_window_from_script(key, parent, id)
}

/// Creates a window from a script, requesting the given interface through the game's UI script service.
pub fn game_create_window_from_script_iid(
    key: &PersistResourceKey,
    parent: Option<&Rc<dyn WinInterface>>,
    id: u32,
    riid: u32,
    ppv: *mut *mut c_void,
) -> bool {
    match ui_script_service() {
        Some(ui) => ui.create_window_from_script_iid(key, parent, id, riid, ppv),
        None => false,
    }
}

/// Pauses or resumes the game: the animation tick manager, the simulator and the game service pointer are told the new state.
/// The graphics pause is handled by the graphics system, which no UI caller requests; every UI caller passes `graphics = false`.
pub fn game_pause(pause: bool, graphics: bool, animation: bool, simulation: bool, clock: bool) {
    let game = GameServices::get();
    pause_game(pause, graphics, animation, simulation, clock, &game.util());
}

struct GameAtm(Rc<dyn AnimationTickManagerInterface>);
impl AnimationTickPause for GameAtm {
    fn pause_animation_system(&self, pause: bool) {
        self.0.pause_animation_system(pause);
    }
}
struct GameSim(Rc<dyn SimulatorInterface>);
impl SimulatorPause for GameSim {
    fn hidden_pause(&self) {
        self.0.hidden_pause();
    }
    fn hidden_resume(&self) {
        self.0.hidden_resume();
    }
}
struct GameApp(Rc<dyn ApplicationInterface>);
impl AppUtil for GameApp {
    fn get_popup_dialogs_enabled(&self) -> bool {
        AppUtil::get_popup_dialogs_enabled(&*self.0)
    }
    fn hidden_pause_clock(&self, pause: bool) {
        AppUtil::hidden_pause_clock(&*self.0, pause);
    }
}

/// The game services this module looks up at one moment: the UI script service, the animation tick manager, the simulator and the game service pointer. `util()` lends them as [`UtilityServices`].
pub struct GameServices {
    ui_script: Option<Rc<dyn UIScriptService>>,
    atm: Option<GameAtm>,
    sim: Option<GameSim>,
    app: Option<GameApp>,
}

impl GameServices {
    /// The game's services now.
    pub fn get() -> GameServices {
        GameServices {
            ui_script: ui_script_service(),
            atm: crate::sl_accessor::atm_typed().map(GameAtm),
            sim: ctx().try_simulator_service().map(GameSim),
            app: ctx().try_sc4().map(GameApp),
        }
    }

    /// The services as this module's functions take them.
    pub fn util(&self) -> UtilityServices<'_> {
        UtilityServices {
            ui_script: self.ui_script.as_deref(),
            atm: self.atm.as_ref().map(|a| a as &dyn AnimationTickPause),
            sim: self.sim.as_ref().map(|s| s as &dyn SimulatorPause),
            app: self.app.as_ref().map(|a| a as &dyn AppUtil),
            ..Default::default()
        }
    }
}

/// RAII guard: pauses the game via [`game_pause`] on construction and resumes it on drop.
pub struct GameAutoPause {
    flags: [bool; 4],
}

impl GameAutoPause {
    pub fn new(graphics: bool, animation: bool, simulation: bool, clock: bool) -> GameAutoPause {
        game_pause(true, graphics, animation, simulation, clock);
        GameAutoPause { flags: [graphics, animation, simulation, clock] }
    }
}

impl Drop for GameAutoPause {
    fn drop(&mut self) {
        let f = self.flags;
        game_pause(false, f[0], f[1], f[2], f[3]);
    }
}

/// Formats a money amount as a string, using the language utility (index 0) and the currency symbol `\xa7`.
pub fn make_money_string(value: i64) -> EngineString {
    let lu = av_win::controls::value_support::language_utility().expect("RZ::LM()->GetLanguageUtility(0)");
    let mut s = String::new();
    lu.make_money_string(value, &mut s, Some("\u{a7}"));
    EngineString::from_str(&s)
}
