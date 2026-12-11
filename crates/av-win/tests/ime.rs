//! Covers the IME classes: identifiers, constructor defaults, data handling (`Set()`, UTF-16 conversion), the server's stubs and a recording IMM platform, the proxy's message flow and `OnTick` query, the composition window's layout, colours, attributes and underline painting, the candidate list's init and `SetupWindow` with a recording grid, and text edit integration. Expected values are worked out by hand.

mod common;

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use av_win::com::{self, WinObject};
use av_win::controls::r#gen::{self, gen_flag};
use av_win::controls::ime::candidate_list::{self, WinGridOps, WinIMECandidateList, WinIMECandidateListInterface};
use av_win::controls::ime::composition::{self, WinIMEComposition, WinIMECompositionInterface};
use av_win::controls::ime::data::{self, IMECandidateListDataEx, IMECompositionStringDataEx};
use av_win::controls::ime::proxy::{self, WinIMEProxy, WinIMEProxyInterface};
use av_win::controls::ime::server::{WinIMEServer, WinIMEServerInterface};
use av_win::controls::ime::{self, IMEPlatform, LanguageManagerInterface, attr, msg_type};
use av_win::controls::text_edit::{self, WinTextEdit, WinTextEditInterface, flag};
use av_win::draw::{FontInterface, FontSysInterface};
use av_win::flags::*;
use av_win::ids;
use av_win::message::{Message, msg};
use av_win::mgr::WindowManager;
use av_win::rz::MessageTarget;
use av_win::services;
use av_win::testing::{self, MonoFont};
use av_win::win::{self, WinInterface, WinRef};
use common::*;
use framework::cast::*;
use framework::math::Rect;

// ---------------------------------------------------------------------------
// Fixtures
// ---------------------------------------------------------------------------

fn setup() -> (Rc<WindowManager>, WinRef) {
    let (wm, _gs) = testing::setup(800, 600);
    ime::framework_clear_tick();
    ime::set_ime_server_service(None);
    ime::set_language_manager_service(None);
    ime::set_ms2_service(None);
    candidate_list::set_grid_ctor(None);
    text_edit::set_sdl_mod_state_hook(None);
    let main = wm.get_main_window().unwrap();
    (wm, main)
}

fn mono(cw: i32, lh: i32) -> Rc<dyn FontInterface> {
    MonoFont::new(cw, lh)
}

/// `WCM()->SetSystemFont(1754676300`, font): the font the edits and the
/// IME windows fall back to.
fn system_font(f: &Rc<dyn FontInterface>) {
    services::wcm().unwrap().set_system_font(text_edit::FONT_DEFAULT, Some(f.clone()));
}

fn utf16(s: &str) -> Vec<u16> {
    s.encode_utf16().collect()
}

fn text_of(e: &dyn WinTextEditInterface) -> String {
    String::from_utf8_lossy(&e.get_text()).into_owned()
}

/// A text edit at (l, t, r, b) under `parent` holding the focus.
fn focused_edit(wm: &WindowManager, parent: &WinRef, text: &str, l: i32, t: i32, r: i32, b: i32) -> Rc<WinTextEdit> {
    let e = text_edit::new_text_edit(flag::EDITABLE);
    e.set_area(l, t, r, b);
    assert!(parent.child_add(&as_ref(&e)));
    e.set_text_string(text, false);
    wm.set_focus(Some(&as_ref(&e)));
    e
}

fn ms_send(m: &mut Message) {
    services::ms().unwrap().message_send(m);
}

fn send(msg_type: u32) {
    ms_send(&mut Message::new(msg_type, 0, 0, 0));
}

/// The input-method platform of a test: records the calls, answers what it
/// is told.
#[derive(Default)]
struct FakeImm {
    available: Cell<bool>,
    composition_enabled: Cell<bool>,
    log: RefCell<Vec<String>>,
}

impl FakeImm {
    fn new(available: bool) -> Rc<FakeImm> {
        let f = Rc::new(FakeImm::default());
        f.available.set(available);
        f.composition_enabled.set(true);
        f
    }
    fn rec(&self, s: String) {
        self.log.borrow_mut().push(s);
    }
    fn take(&self) -> Vec<String> {
        std::mem::take(&mut *self.log.borrow_mut())
    }
}

impl IMEPlatform for FakeImm {
    fn is_ime_available(&self) -> bool {
        self.rec("IsIMEAvailable".into());
        self.available.get()
    }
    fn set_enabled(&self, enabled: bool) {
        self.rec(format!("SetEnabled({enabled})"));
    }
    fn get_composition_enabled(&self) -> bool {
        self.rec("GetCompositionEnabled".into());
        self.composition_enabled.get()
    }
    fn set_composition_enabled(&self, on: bool) -> bool {
        self.rec(format!("SetCompositionEnabled({on})"));
        self.composition_enabled.set(on);
        true
    }
    fn set_composition_active(&self, active: bool, was_active: bool) -> bool {
        self.rec(format!("SetCompositionActive({active},{was_active})"));
        true
    }
    fn set_candidate_list_active(&self, active: bool, was_active: bool) -> bool {
        self.rec(format!("SetCandidateListActive({active},{was_active})"));
        true
    }
    fn set_candidate_list_selection(&self, index: u32, count: u64) -> bool {
        self.rec(format!("SetCandidateListSelection({index},{count})"));
        u64::from(index) < count
    }
}

/// LanguageManagerInterface answering a fixed language.
struct Lang(u32);

impl LanguageManagerInterface for Lang {
    fn get_current_language(&self) -> u32 {
        self.0
    }
}

type FontCall = (String, i32, u32, i32, bool);

/// The font system: records `FontAcquire` and hands out one font.
struct FontSys {
    font: Rc<dyn FontInterface>,
    calls: RefCell<Vec<FontCall>>,
}

impl FontSysInterface for FontSys {
    fn font_acquire(
        &self,
        name: &str,
        size: i32,
        style: u32,
        code_page: i32,
        use_fallback: bool,
    ) -> Option<Rc<dyn FontInterface>> {
        self.calls.borrow_mut().push((name.to_string(), size, style, code_page, use_fallback));
        Some(self.font.clone())
    }
    fn font_acquire_by_id(
        &self,
        _id: i32,
        _size: u32,
        _a: i32,
        _style: u32,
        _flag: bool,
    ) -> Option<Rc<dyn FontInterface>> {
        None
    }
    fn font_release(&self, _font: &Rc<dyn FontInterface>) -> bool {
        true
    }
}

fn install_font_sys(font: Rc<dyn FontInterface>) -> Rc<FontSys> {
    let fs = Rc::new(FontSys { font, calls: RefCell::new(Vec::new()) });
    services::set_font_sys(Some(fs.clone()));
    fs
}

/// A WinGrid stand-in: a plain window plus a log of the WinGridInterface
/// calls.
struct FakeGrid {
    win: WinRef,
    used: Cell<Rect>,
    log: RefCell<Vec<String>>,
}

impl FakeGrid {
    fn rec(&self, s: String) {
        self.log.borrow_mut().push(s);
    }
    fn take(&self) -> Vec<String> {
        std::mem::take(&mut *self.log.borrow_mut())
    }
}

impl WinGridOps for FakeGrid {
    fn as_igz_win(&self) -> Option<WinRef> {
        Some(self.win.clone())
    }
    fn set_grid_flag(&self, grid_flag: u32) {
        self.rec(format!("SetFlag({grid_flag:#x})"));
    }
    fn clear_grid_flag(&self, grid_flag: u32) {
        self.rec(format!("ClearFlag({grid_flag:#x})"));
    }
    fn set_default_font(&self, font: Option<Rc<dyn FontInterface>>) {
        self.rec(format!("SetDefaultFont({})", font.is_some()));
    }
    fn set_default_font_color(&self, color: u32, index: i32) {
        self.rec(format!("SetDefaultFontColor({color:#x},{index})"));
    }
    fn set_gutters(&self, l: i32, t: i32, r: i32, b: i32) {
        self.rec(format!("SetGutters({l},{t},{r},{b})"));
    }
    fn set_cell_gutters(&self, l: i32, t: i32, r: i32, b: i32) {
        self.rec(format!("SetCellGutters({l},{t},{r},{b})"));
    }
    fn act_like_a_listbox(&self, a: i32, b: i32, c: bool) {
        self.rec(format!("ActLikeAListbox({a},{b},{c})"));
    }
    fn set_selection(&self, column: i32, row: i32) {
        self.rec(format!("SetSelection({column},{row})"));
    }
    fn get_cell_used_range(&self) -> Rect {
        self.rec("GetCellUsedRange".into());
        self.used.get()
    }
    fn set_column_width(&self, column: i32, count: i32, width: i32) {
        self.rec(format!("SetColumnWidth({column},{count},{width})"));
    }
    fn set_default_row_height(&self, height: i32) {
        self.rec(format!("SetDefaultRowHeight({height})"));
    }
    fn delete_rows(&self, start: i32, count: i32, flags: i32) {
        self.rec(format!("DeleteRows({start},{count},{flags})"));
    }
    fn make_cell_visible(&self, column: i32, row: i32) {
        self.rec(format!("MakeCellVisible({column},{row})"));
    }
    fn set_cell_text_value(&self, column: i32, row: i32, text: &[u8], a: i32, b: bool) {
        self.rec(format!("SetCellTextValue({column},{row},{:?},{a},{b})", String::from_utf8_lossy(text)));
    }
}

thread_local! {
    static GRIDS: RefCell<Vec<(u32, Rc<FakeGrid>)>> = const { RefCell::new(Vec::new()) };
}

// Registered as a grid constructor hook, whose signature returns an `Option`.
#[allow(
    clippy::unnecessary_wraps,
    reason = "used as a fn() -> Option<_> constructor value in a class table or factory"
)]
fn fake_grid_ctor(flags: u32) -> Option<Rc<dyn WinGridOps>> {
    let g = Rc::new(FakeGrid {
        win: win::new_gzwin(),
        used: Cell::new(Rect::new(0, 0, 0, 0)),
        log: RefCell::new(Vec::new()),
    });
    GRIDS.with(|l| l.borrow_mut().push((flags, g.clone())));
    Some(g)
}

fn install_grid() {
    GRIDS.with(|l| l.borrow_mut().clear());
    candidate_list::set_grid_ctor(Some(fake_grid_ctor));
}

fn last_grid() -> (u32, Rc<FakeGrid>) {
    GRIDS.with(|l| l.borrow().last().cloned()).expect("a grid was made")
}

/// A `MS()` client of a message type that records what it gets and, with
/// `answer`, answers the proxy's `QUERY_TEXT_INPUT`.
struct Listener {
    got: RefCell<Vec<(u32, u64, u64, u64)>>,
    answer: Cell<Option<(u64, u64)>>,
}

impl MessageTarget for Listener {
    fn do_message(&self, m: &mut Message) -> bool {
        self.got.borrow_mut().push((m.msg_type, m.p1, m.p2, m.p3));
        if let Some((x, y)) = self.answer.get() {
            m.p1 = 1;
            m.p2 = x;
            m.p3 = y;
        }
        true
    }
}

fn listen(msg_type: u32) -> Rc<Listener> {
    let l = Rc::new(Listener { got: RefCell::new(Vec::new()), answer: Cell::new(None) });
    let t: Rc<dyn MessageTarget> = l.clone();
    services::ms().unwrap().add_notification(&t, msg_type);
    l
}

/// A server (`NoIme` or the given platform) installed as the IME service.
fn install_server(platform: Option<Rc<FakeImm>>) -> Rc<WinIMEServer> {
    let s = match platform {
        Some(p) => WinIMEServer::with_platform(p),
        None => WinIMEServer::new(),
    };
    ime::set_ime_server_service(Some(s.clone()));
    s
}

fn composition_of(p: &WinIMEProxy) -> Rc<WinIMEComposition> {
    let w = p.get_composition_win().expect("composition window");
    let any: Rc<dyn std::any::Any> = w;
    any.downcast::<WinIMEComposition>().expect("a cGZWinIMEComposition")
}

fn candidate_list_of(p: &WinIMEProxy) -> Rc<WinIMECandidateList> {
    let w = p.get_candidate_list_win().expect("candidate list window");
    let any: Rc<dyn std::any::Any> = w;
    any.downcast::<WinIMECandidateList>().expect("a cGZWinIMECandidateList")
}

fn is_child(parent: &WinRef, child: &WinRef) -> bool {
    parent.win().children().iter().any(|c| Rc::ptr_eq(c, child))
}

// ---------------------------------------------------------------------------
// Identifiers
// ---------------------------------------------------------------------------

#[test]
fn identifiers_match_the_binary() {
    let _ = setup();
    // WinCOMDirector ctor: AddCls(717508973 / 717508976 / 717508979, …).
    assert_eq!(ime::CLSID_GZWIN_IME_PROXY, 717508973);
    assert_eq!(ime::CLSID_GZWIN_IME_COMPOSITION, 717508976);
    assert_eq!(ime::CLSID_GZWIN_IME_CANDIDATE_LIST, 717508979);
    let clsids = com::registered_clsids();
    for c in [717508973u32, 717508976, 717508979] {
        assert!(clsids.contains(&c), "{c} registered");
        assert!(ids::DIRECTOR_CLSIDS.contains(&c));
    }
    // Application's GetClassObject(717508971, 717507303) for the server (no
    // director registers it: the game falls back to `new`).
    assert!(!clsids.contains(&ime::CLSID_GZWIN_IME_SERVER));
    // The interface lookup cmpl immediates: 0x2ac44ae7, 0x2ac44ae9, 0xe98b2f57,
    // 0x2ac44a90, 0x2ac44a93; SystemService 0x287fb697.
    assert_eq!(ime::IID_IGZWINIMESERVER, 717507303);
    assert_eq!(ime::IID_IGZWINIMEPROXY, 717507305);
    assert_eq!(ime::IID_IGZMESSAGETARGET, 3918212951);
    assert_eq!(ime::IID_IGZWINIMECOMPOSITION, 717507216);
    assert_eq!(ime::IID_IGZWINIMECANDIDATELIST, 717507219);
    assert_eq!(ime::IID_IGZSYSTEMSERVICE, 679458455);
    // SystemService(0x2ac45447, 0xfff0bdc1) / (0x2ac45449, 0xfff0bdc0).
    assert_eq!((ime::SERVICE_IME_SERVER, ime::PRIORITY_IME_SERVER), (717509703, -999999));
    assert_eq!((ime::SERVICE_IME_PROXY, ime::PRIORITY_IME_PROXY), (717509705, -1000000));
    // The messages (cmpl immediates of the DoMessage functions, the
    // AddNotification arguments, OnTick's `movl $0xbe10a20`).
    assert_eq!(msg_type::START_COMPOSITION, 717507598);
    assert_eq!(msg_type::END_COMPOSITION, 717507601);
    assert_eq!(msg_type::COMPOSITION_STRING, 717507604);
    assert_eq!(msg_type::COMPOSITION_CARET, 717507610);
    assert_eq!(msg_type::COMPOSITION_POSITION, 717507611);
    assert_eq!(msg_type::START_CANDIDATE_LIST, 717508305);
    assert_eq!(msg_type::END_CANDIDATE_LIST, 717508308);
    assert_eq!(msg_type::CANDIDATE_LIST_DATA, 717508312);
    assert_eq!(msg_type::CANDIDATE_LIST_SELECTION, 717508336);
    assert_eq!(msg_type::QUERY_TEXT_INPUT, 199297568);
    // SetID(0xac57ece) / SetID(0xac57ed7).
    assert_eq!(ime::ID_COMPOSITION_WIN, 180715214);
    assert_eq!(ime::ID_CANDIDATE_LIST_WIN, 180715223);
    // `movl $0x11ff` (WinTextEdit(4607)), `movl $0x19bff` (WinGrid).
    assert_eq!(composition::TEXT_EDIT_FLAGS, 4607);
    assert_eq!(candidate_list::GRID_CTOR_FLAGS, 105471);
    // The Korean language (LanguageManager 20).
    assert_eq!(ime::LANGUAGE_KOREAN, framework::language::Language::Korean.id());
    // SetupDefaultFonts: SystemFont(0x68963c4c), FontAcquire(…, 0x12, …).
    assert_eq!((proxy::FONT_DEFAULT, proxy::DEFAULT_FONT_SIZE), (1754676300, 18));
}

#[test]
fn class_factories_answer_their_interfaces() {
    let _ = setup();
    let p = com::get_class_object(ime::CLSID_GZWIN_IME_PROXY, ime::IID_IGZWINIMEPROXY).expect("proxy");
    assert!(ime::as_ime_proxy(&p).is_some());
    let c = com::get_class_object(ime::CLSID_GZWIN_IME_COMPOSITION, ime::IID_IGZWINIMECOMPOSITION)
        .and_then(|o| o.as_win())
        .unwrap();
    assert!(ime::as_ime_composition(&*c).is_some());
    let l = com::get_class_object(ime::CLSID_GZWIN_IME_CANDIDATE_LIST, ime::IID_IGZWINIMECANDIDATELIST)
        .and_then(|o| o.as_win())
        .unwrap();
    assert!(ime::as_ime_candidate_list(&*l).is_some());
    // The composition answers WinTextEditInterface (WinTextEdit's
    // The interface lookup) and WinInterface; the candidate list WinGenInterface.
    for iid in [ime::IID_IGZWINIMECOMPOSITION, ids::IID_IGZWINTEXTEDIT, ids::IID_IGZWIN, ids::IID_IGZUNKNOWN] {
        assert!(c.query_interface(iid));
    }
    assert!(!c.query_interface(ime::IID_IGZWINIMECANDIDATELIST));
    for iid in [ime::IID_IGZWINIMECANDIDATELIST, ids::IID_IGZWINGEN, ids::IID_IGZWIN] {
        assert!(l.query_interface(iid));
    }
    assert!(!l.query_interface(ids::IID_IGZWINTEXTEDIT));
    assert!(r#gen::as_win_gen(&*l).is_some());
}

// ---------------------------------------------------------------------------
// The data
// ---------------------------------------------------------------------------

#[test]
fn composition_data_ctor_and_set() {
    let _ = setup();
    // Without a language manager the language is 0.
    let ex = IMECompositionStringDataEx::new();
    assert_eq!(ex.data().borrow().language, 0);
    ime::set_language_manager_service(Some(Rc::new(Lang(15))));
    let ex = IMECompositionStringDataEx::new();
    // Default composition string data: language from the current-language lookup, caret 0, active 0, then `Set()` on the empty string: null pointers, length 0.
    {
        let d = ex.data();
        let d = d.borrow();
        assert_eq!((d.string.clone(), d.attributes.clone(), d.length, d.caret, d.language), (None, None, 0, 0, 15));
    }
    assert!(!ex.active());
    assert_eq!(ex.byte_0x50(), 0);
    // `Set()` with a string and an attribute vector that never had storage: the attribute pointer is the vector's null begin.
    ex.assign_string(&utf16("abc"));
    ex.data().borrow_mut().caret = 2;
    ex.set();
    {
        let d = ex.data();
        let d = d.borrow();
        assert_eq!(d.string.as_deref(), Some(&utf16("abc")[..]));
        assert_eq!(d.attributes, None);
        assert_eq!((d.length, d.caret, d.language), (3, 2, 15));
    }
    // With attributes; a long string (11 units and more) stores the same.
    ex.assign_attributes(&[1, 2, 3]);
    ex.set();
    assert_eq!(ex.data().borrow().attributes.as_deref(), Some(&[1u8, 2, 3][..]));
    ex.assign_string(&utf16("abcdefghijklm"));
    ex.set();
    assert_eq!(ex.data().borrow().length, 13);
    // An emptied vector keeps its storage: its begin is not null.
    ex.assign_attributes(&[]);
    ex.set();
    assert_eq!(ex.data().borrow().attributes.as_deref(), Some(&[][..]));
    // An empty string nulls both pointers; caret and language stay.
    ex.assign_string(&[]);
    ex.set();
    let d = ex.data();
    let d = d.borrow();
    assert_eq!((d.string.clone(), d.attributes.clone(), d.length, d.caret, d.language), (None, None, 0, 2, 15));
    // Reading past the copies gives 0.
    assert_eq!((d.unit(5), d.attribute(5)), (0, 0));
}

#[test]
fn candidate_data_ctor_and_set() {
    let _ = setup();
    ime::set_language_manager_service(Some(Rc::new(RefCell::new(framework::LanguageManager::new()))));
    // Default candidate list data: language 1 (from the framework manager), selection 0, active 0, `Set()` on no strings.
    let ex = IMECandidateListDataEx::new();
    {
        let d = ex.data();
        let d = d.borrow();
        assert_eq!((d.candidates.clone(), d.count, d.selection, d.language), (None, 0, 0, 1));
    }
    // `Set()`: every string ends in a NUL afterwards (one is pushed when the string is empty or does not already end in one), count = number of strings.
    ex.assign_strings(vec![utf16("ab"), vec![], vec![0x63, 0], vec![0x64, 0, 0x65]]);
    ex.data().borrow_mut().selection = 3;
    ex.set();
    {
        let d = ex.data();
        let d = d.borrow();
        assert_eq!(d.count, 4);
        assert_eq!(
            d.candidates.as_ref().unwrap(),
            &vec![vec![0x61, 0x62, 0], vec![0], vec![0x63, 0], vec![0x64, 0, 0x65, 0]]
        );
        // SetupWindow copies up to the first NUL.
        assert_eq!(d.candidate(0), utf16("ab"));
        assert_eq!(d.candidate(1), Vec::<u16>::new());
        assert_eq!(d.candidate(3), vec![0x64]);
        assert_eq!(d.candidate(9), Vec::<u16>::new());
        assert_eq!(d.selection, 3);
    }
    assert_eq!(ex.table_len(), 4);
    // A second Set() adds nothing.
    ex.set();
    assert_eq!(ex.strings()[0], vec![0x61, 0x62, 0]);
    // No strings: null table, count 0, the selection stays.
    ex.assign_strings(Vec::new());
    ex.set();
    let d = ex.data();
    assert_eq!((d.borrow().candidates.clone(), d.borrow().count, d.borrow().selection), (None, 0, 3));
}

#[test]
fn convert_string_encoding_from_utf16() {
    // The UTF-16 to UTF-8 conversion: 1, 2 or 3 bytes per code unit by value, surrogate halves converted one at a time; the number of units consumed is returned.
    assert_eq!(data::convert_string_encoding_utf16(&utf16("Aé€"), 3), (3, "Aé€".as_bytes().to_vec()));
    assert_eq!(
        data::convert_string_encoding_utf16(&[0x7F, 0x80, 0x7FF, 0x800], 4).1,
        vec![0x7F, 0xC2, 0x80, 0xDF, 0xBF, 0xE0, 0xA0, 0x80]
    );
    assert_eq!(data::convert_string_encoding_utf16(&utf16("😀"), 2).1, vec![0xED, 0xA0, 0xBD, 0xED, 0xB8, 0x80]);
    // Units past the slice read as 0 (NUL bytes).
    assert_eq!(data::convert_string_encoding_utf16(&[0x41], 2), (2, vec![0x41, 0]));
    assert_eq!(data::convert_string_encoding_utf16(&[], 0), (0, Vec::new()));
}

// ---------------------------------------------------------------------------
// WinIMEServer
// ---------------------------------------------------------------------------

#[test]
fn server_defaults_and_mac_stubs() {
    let _ = setup();
    let s = WinIMEServer::new();
    assert_eq!((s.service_id(), s.service_priority(), s.service_id_copy()), (717509703, -999999, 717509703));
    assert!(!s.is_initialized());
    assert!(s.get_enabled());
    assert!(s.message_server().is_none() && s.message_server2().is_none());
    for (iid, ok) in [(1, true), (717507303, true), (679458455, true), (717507305, false), (582615329, false)] {
        assert_eq!(<WinIMEServer as framework::Object>::interface_ids().contains(&iid), ok, "{iid}");
    }
    // the typed faces are the server itself; SystemServiceInterface has none in the port
    let face = framework::object::RoleLookup::role::<dyn av_win::controls::ime::WinIMEServerInterface>(&s).unwrap();
    assert!(std::ptr::addr_eq(Rc::as_ptr(&face), Rc::as_ptr(&s)));
    assert!(framework::Object::by_id(s.clone(), 679458455).is_none());
    // The Mac stubs.
    assert!(!s.is_ime_available());
    assert!(s.get_composition_enabled());
    assert!(s.set_composition_enabled(false));
    assert!(s.get_composition_enabled());
    assert!(!s.get_composition_active());
    s.composition_data_ex().set_active(true);
    assert!(s.get_composition_active());
    assert!(s.set_composition_active(false));
    assert!(s.get_composition_active());
    assert!(!s.get_candidate_list_active());
    assert!(s.set_candidate_list_active(true));
    // SetCandidateListSelection: `index < number of strings`.
    assert!(!s.set_candidate_list_selection(0));
    s.candidate_list_data_ex().assign_strings(vec![utf16("a"), utf16("b")]);
    assert!(s.set_candidate_list_selection(1));
    assert!(!s.set_candidate_list_selection(2));
    assert_eq!(s.candidate_list_data_ex().data().borrow().selection, 0);
    // SetEnabled only stores.
    s.set_enabled(false);
    assert!(!s.get_enabled());
    // GetCompositionStringData / GetCandidateListData: the Ex objects' data.
    assert!(Rc::ptr_eq(&s.get_composition_string_data(), &s.composition_data_ex().data()));
    assert!(Rc::ptr_eq(&s.get_candidate_list_data(), &s.candidate_list_data_ex().data()));
}

#[test]
fn server_set_composition_string_does_not_call_set() {
    let _ = setup();
    let s = WinIMEServer::new();
    // `set_composition_string` assigns the string; the public part keeps what the constructor's `Set()` made.
    assert!(s.set_composition_string(Some(&utf16("ab")), 2));
    assert_eq!(s.composition_data_ex().string(), utf16("ab"));
    assert_eq!(s.get_composition_string_data().borrow().length, 0);
    assert!(s.get_composition_string_data().borrow().string.is_none());
    // `len` units: past the source they read as 0; a null source or length
    // 0 gives an empty string.
    s.set_composition_string(Some(&[0x41]), 3);
    assert_eq!(s.composition_data_ex().string(), vec![0x41, 0, 0]);
    s.set_composition_string(Some(&[0x41]), 0);
    assert!(s.composition_data_ex().string().is_empty());
    s.set_composition_string(Some(&[0x41]), 1);
    s.set_composition_string(None, 5);
    assert!(s.composition_data_ex().string().is_empty());
}

#[test]
fn server_init_and_shutdown_with_a_platform() {
    let _ = setup();
    let ms2: Rc<dyn framework::message2::MessageServer2Interface> = framework::message2::MessageServer2::new();
    ime::set_ms2_service(Some(ms2.clone()));
    let imm = FakeImm::new(true);
    let s = WinIMEServer::with_platform(imm.clone());
    // Init: obtains the message services; if the server is enabled it is cleared, then the virtual `SetEnabled(true)` runs and reaches the platform.
    assert!(s.init());
    assert!(s.is_initialized());
    assert!(Rc::ptr_eq(&s.message_server().unwrap(), &services::ms().unwrap()));
    assert!(Rc::ptr_eq(&s.message_server2().unwrap(), &ms2));
    assert_eq!(imm.take(), vec!["SetEnabled(true)"]);
    assert!(s.get_enabled());
    assert!(s.init());
    assert!(imm.take().is_empty());
    // The stubs' platform calls.
    assert!(s.is_ime_available());
    s.composition_data_ex().set_active(true);
    s.set_composition_active(false);
    s.set_candidate_list_active(true);
    s.set_candidate_list_selection(4);
    assert_eq!(
        imm.take(),
        vec![
            "IsIMEAvailable",
            "SetCompositionActive(false,true)",
            "SetCandidateListActive(true,false)",
            "SetCandidateListSelection(4,0)"
        ]
    );
    // Shutdown: releases the services and calls `SetEnabled(false)`.
    assert!(s.shutdown());
    assert!(!s.is_initialized() && s.message_server().is_none() && s.message_server2().is_none());
    assert_eq!(imm.take(), vec!["SetEnabled(false)"]);
    assert!(s.shutdown());
    assert!(imm.take().is_empty());
    // Disabled before Init: no SetEnabled from Init.
    s.init();
    imm.take();
    s.shutdown();
    imm.take();
    assert!(!s.get_enabled());
    s.init();
    assert!(imm.take().is_empty());
    // The last reference: Shutdown first (SetEnabled is unchanged here).
    s.set_enabled(true);
    imm.take();
    drop(s);
    assert_eq!(imm.take(), vec!["SetEnabled(false)"]);
}

// ---------------------------------------------------------------------------
// WinIMEProxy
// ---------------------------------------------------------------------------

#[test]
fn proxy_defaults() {
    let _ = setup();
    let p = WinIMEProxy::new();
    assert_eq!((p.service_id(), p.service_priority(), p.service_id_copy()), (717509705, -1000000, 717509705));
    assert!(!p.is_initialized());
    assert_eq!(p.tick_count(), 0);
    assert_eq!(p.position(), (i32::MAX, i32::MAX));
    assert!(!p.skip_query());
    assert!(p.get_composition_win_enabled() && p.get_candidate_list_win_enabled());
    assert!(p.get_composition_win().is_none() && p.get_candidate_list_win().is_none());
    assert!(p.get_composition_font().is_none() && p.get_candidate_list_font().is_none());
    assert!(p.ime_server().is_none() && p.window_manager().is_none() && p.message_server().is_none());
    for (iid, ok) in [(1, true), (717507305, true), (3918212951, true), (679458455, true), (717507303, false)] {
        assert_eq!(<WinIMEProxy as framework::Object>::interface_ids().contains(&iid), ok, "{iid}");
    }
    // The enable flags and fonts store as given.
    p.set_composition_win_enabled(false);
    p.set_candidate_list_win_enabled(false);
    assert!(!p.get_composition_win_enabled() && !p.get_candidate_list_win_enabled());
    let f = mono(8, 16);
    p.set_composition_font(Some(f.clone()));
    p.set_candidate_list_font(Some(f.clone()));
    assert!(Rc::ptr_eq(&p.get_composition_font().unwrap(), &f));
    assert!(Rc::ptr_eq(&p.get_candidate_list_font().unwrap(), &f));
    p.set_composition_font(None);
    assert!(p.get_composition_font().is_none());
}

#[test]
fn proxy_on_the_mac_never_ticks() {
    let (wm, main) = setup();
    let font = mono(8, 16);
    system_font(&font);
    let server = install_server(None);
    let p = WinIMEProxy::new();
    // Init: acquires the services, calls `SetEnabled(true)` on the server, and subscribes to the four notifications. `IsIMEAvailable` is false, so no `AddToTick` happens.
    assert!(p.init());
    assert!(Rc::ptr_eq(&p.message_server().unwrap(), &services::ms().unwrap()));
    assert!(p.ime_server().is_some());
    assert!(Rc::ptr_eq(&p.window_manager().unwrap(), &wm));
    assert!(!ime::framework_is_in_tick(&p.as_tick_service().unwrap()));
    assert_eq!(ime::framework_tick_count(), 0);
    assert!(server.get_enabled());
    // The messages reach the proxy through MS().
    send(msg_type::START_COMPOSITION);
    let c = p.get_composition_win().expect("StartComposition made a window");
    assert!(is_child(&main, &c));
    send(msg_type::END_COMPOSITION);
    assert!(p.get_composition_win().is_none());
    assert!(!is_child(&main, &c));
    // Shutdown: unregisters the notifications (that message does nothing), and calls `SetEnabled(false)` on the server service.
    assert!(p.shutdown());
    assert!(!server.get_enabled());
    send(msg_type::START_COMPOSITION);
    assert!(p.get_composition_win().is_none());
    assert!(p.message_server().is_none() && p.ime_server().is_none() && p.window_manager().is_none());
}

#[test]
fn proxy_on_tick_queries_for_text_input() {
    let (wm, main) = setup();
    let font = mono(8, 16);
    system_font(&font);
    let imm = FakeImm::new(true);
    install_server(Some(imm.clone()));
    let p = WinIMEProxy::new();
    p.init();
    // IsIMEAvailable → AddToTick.
    let ts = p.as_tick_service().unwrap();
    assert!(ime::framework_is_in_tick(&ts));
    imm.take();
    let query = listen(msg_type::QUERY_TEXT_INPUT);
    let tick = |n: u32| {
        for _ in 0..n {
            ime::framework_tick(16);
        }
    };
    // `OnTick`: the counter increments; only every 4th tick proceeds.
    tick(3);
    assert_eq!(p.tick_count(), 3);
    assert!(query.got.borrow().is_empty());
    // No window has the focus yet. Tick 4: the "focus" (null) is the one of the last query
    // (the stored focus is null), and 4 & 7 != 0: nothing.
    assert!(wm.get_focus().is_none());
    tick(1);
    assert!(query.got.borrow().is_empty());
    // Tick 8: 8 & 7 == 0 goes on. (The original calls the interface lookup
    // through the null focus; here it is no text window.) The query
    // {0x0BE10A20, 0, 2, 2}; nobody answers: composition goes off.
    tick(4);
    assert_eq!(p.last_focus(), 0);
    assert_eq!(*query.got.borrow(), vec![(msg_type::QUERY_TEXT_INPUT, 0, 2, 2)]);
    assert_eq!(imm.take(), vec!["GetCompositionEnabled", "SetCompositionEnabled(false)"]);
    assert_eq!(p.position(), (i32::MAX, i32::MAX));
    // Tick 12: a new focus window (the main window, no text window): the
    // query again; composition is off now, only the check.
    wm.set_focus(Some(&main));
    tick(4);
    assert_eq!(p.last_focus(), main.win().handle());
    assert_eq!(query.got.borrow().len(), 2);
    assert_eq!(imm.take(), vec!["GetCompositionEnabled"]);
    // Tick 16: same focus, 16 & 7 == 0: the query; tick 20: 20 & 7 != 0:
    // nothing.
    tick(4);
    assert_eq!(query.got.borrow().len(), 3);
    tick(4);
    assert_eq!(query.got.borrow().len(), 3);
    imm.take();
    // Tick 24 with an answer: the position is kept, composition untouched.
    query.answer.set(Some((40, 50)));
    tick(4);
    assert_eq!(query.got.borrow().len(), 4);
    assert_eq!(p.position(), (40, 50));
    assert!(imm.take().is_empty());
    // A focused text edit takes text (the interface lookup 588913751): no query,
    // the position is reset.
    let e = focused_edit(&wm, &main, "x", 10, 10, 100, 30);
    tick(4);
    assert_eq!(p.last_focus(), e.win.handle());
    assert_eq!(query.got.borrow().len(), 4);
    assert_eq!(p.position(), (i32::MAX, i32::MAX));
    // The skip-query flag stops before the query (after the reset).
    p.set_skip_query(true);
    wm.set_focus(Some(&main));
    query.answer.set(None);
    tick(4);
    assert_eq!(p.last_focus(), main.win().handle());
    assert_eq!(query.got.borrow().len(), 4);
    // Shutdown: RemoveFromTick.
    p.shutdown();
    assert!(!ime::framework_is_in_tick(&ts));
}

#[test]
fn proxy_composition_window_flow() {
    let (wm, main) = setup();
    let edit_font = mono(8, 16);
    system_font(&edit_font);
    let ime_font = mono(10, 20);
    let fs = install_font_sys(ime_font.clone());
    let server = install_server(None);
    let e = focused_edit(&wm, &main, "hello", 100, 50, 300, 70);
    e.set_insertion_index(3);
    let p = WinIMEProxy::new();
    p.init();
    send(msg_type::START_COMPOSITION);
    let c = composition_of(&p);
    let cw: WinRef = c.clone();
    // `StartComposition`: `SetupDefaultFonts` acquires both fonts using the system font's name, size 18.
    assert_eq!(*fs.calls.borrow(), vec![("Mono".to_string(), 0, 18, 0, true), ("Mono".to_string(), 0, 18, 0, true)]);
    assert!(Rc::ptr_eq(&p.get_composition_font().unwrap(), &ime_font));
    assert!(Rc::ptr_eq(&p.get_candidate_list_font().unwrap(), &ime_font));
    // A child of the main window, in front, not sortable.
    assert!(Rc::ptr_eq(&main.win().children()[0], &cw));
    assert!(!c.get_flag(SORTABLE));
    assert_eq!(c.get_id(), ime::ID_COMPOSITION_WIN);
    assert!(c.get_flag(INITIALIZED) && c.get_flag(PRIVATE_BUFFER));
    // 4607 → 4603 by the ctor; SINGLE_LINE (clears WRAPPED), OUTLINE,
    // EDITABLE and ENABLE_CLIPBOARD off: 0x3E8.
    assert_eq!(c.edit.flags(), 0x3E8);
    assert!(c.edit.caret_on());
    assert_eq!((c.get_text_gutter_x(), c.get_text_gutter_y()), (0, 0));
    assert!(Rc::ptr_eq(&c.ime.target().unwrap(), &as_ref(&e)));
    assert!(Rc::ptr_eq(&c.ime.target_edit().unwrap(), &as_ref(&e)));
    // SetWindowPosition took the target's font and sits at its caret: (5 +
    // 3 * 8, 0) in the edit, (129, 50) in the main window; one line (16)
    // plus 2.
    assert!(Rc::ptr_eq(&c.get_font().unwrap(), &edit_font));
    let a = c.get_area();
    assert_eq!((a.left, a.top, a.bottom - a.top), (129, 50, 18));
    // It has the capture, and gets the three messages.
    assert!(Rc::ptr_eq(&wm.get_capture().unwrap(), &cw));
    // The server's string through COMPOSITION_STRING: "abc", attributes 0,
    // 1, 5 (stored as 0), caret 2.
    let ex = server.composition_data_ex();
    ex.assign_string(&utf16("abc"));
    ex.assign_attributes(&[0, 1, 5]);
    ex.data().borrow_mut().caret = 2;
    ex.set();
    ms_send(&mut ime::ime_message(msg_type::COMPOSITION_STRING, &server.get_composition_string_data()));
    assert_eq!(text_of(&*c), "abc");
    // SetW(2 * 0 + 3 * 8 + 4).
    assert_eq!(c.get_w(), 28);
    assert_eq!(c.ime.attributes(), vec![0, 1, 0]);
    assert_eq!(c.get_insertion_index(), 2);
    assert_eq!(c.ime.language(), 0);
    // COMPOSITION_CARET moves the caret only.
    ex.data().borrow_mut().caret = 1;
    ms_send(&mut ime::ime_message(msg_type::COMPOSITION_CARET, &server.get_composition_string_data()));
    assert_eq!(c.get_insertion_index(), 1);
    // COMPOSITION_POSITION re-places it (the edit's caret moved).
    e.set_insertion_index(5);
    send(msg_type::COMPOSITION_POSITION);
    assert_eq!((c.get_l(), c.get_t()), (100 + 5 + 5 * 8, 50));
    // A character goes to the target window.
    let mut ch = Message::new(msg::CHARACTER, u64::from(b'z'), 0, 0);
    c.do_message(&mut ch);
    assert_eq!(text_of(&*e), "helloz");
    // END_COMPOSITION: DestroyWindow; Shutdown gave the focus back and
    // released the capture.
    wm.set_focus(Some(&main));
    send(msg_type::END_COMPOSITION);
    assert!(p.get_composition_win().is_none());
    assert!(!is_child(&main, &cw));
    assert!(!c.get_flag(INITIALIZED));
    assert!(c.ime.target().is_none() && c.ime.target_edit().is_none());
    assert!(wm.get_capture().is_none());
    assert!(Rc::ptr_eq(&wm.get_focus().unwrap(), &as_ref(&e)));
    // After Shutdown the window no longer listens.
    ms_send(&mut ime::ime_message(msg_type::COMPOSITION_STRING, &server.get_composition_string_data()));
    assert_eq!(text_of(&*c), "abc");
    // A second composition: both fonts already exist, so `SetupDefaultFonts` acquires nothing.
    send(msg_type::START_COMPOSITION);
    assert!(p.get_composition_win().is_some());
    assert_eq!(fs.calls.borrow().len(), 2);
    send(msg_type::END_COMPOSITION);
    // Disabled: no window.
    p.set_composition_win_enabled(false);
    send(msg_type::START_COMPOSITION);
    assert!(p.get_composition_win().is_none());
}

#[test]
fn proxy_falls_back_to_new_without_the_class() {
    let (_wm, main) = setup();
    system_font(&mono(8, 16));
    // If the class object does not provide the composition interface, the lookup fails and `StartComposition` creates a new composition window directly.
    com::add_cls(ime::CLSID_GZWIN_IME_COMPOSITION, || Some(WinObject::Win(win::new_gzwin())));
    let p = WinIMEProxy::new();
    p.init();
    p.start_composition();
    let c = composition_of(&p);
    assert!(is_child(&main, &(c as WinRef)));
    // With a queried position the window goes there.
    p.end_composition();
    let q = listen(msg_type::QUERY_TEXT_INPUT);
    q.answer.set(Some((300, 200)));
    let imm = FakeImm::new(true);
    let p2 = WinIMEProxy::new();
    install_server(Some(imm));
    p2.init();
    for _ in 0..4 {
        ime::framework_tick(0);
    }
    assert_eq!(p2.position(), (300, 200));
    p2.start_composition();
    let c2 = composition_of(&p2);
    assert_eq!((c2.get_l(), c2.get_t()), (300, 200));
}

#[test]
fn proxy_candidate_list_flow() {
    let (wm, main) = setup();
    let font = mono(8, 16);
    system_font(&font);
    install_grid();
    let server = install_server(None);
    let e = focused_edit(&wm, &main, "hello", 100, 50, 300, 70);
    let p = WinIMEProxy::new();
    p.init();
    send(msg_type::START_CANDIDATE_LIST);
    let l = candidate_list_of(&p);
    let lw: WinRef = l.clone();
    assert!(is_child(&main, &lw));
    assert!(!l.get_flag(SORTABLE));
    // Initialising the window manager took the focus; the target is the edit.
    assert!(Rc::ptr_eq(&l.ime.target().unwrap(), &as_ref(&e)));
    assert!(Rc::ptr_eq(&wm.get_focus().unwrap(), &lw));
    // CANDIDATE_LIST_DATA with the server's candidates.
    let ex = server.candidate_list_data_ex();
    ex.assign_strings(vec![utf16("ab"), utf16("c")]);
    ex.data().borrow_mut().selection = 1;
    ex.set();
    let (_, grid) = last_grid();
    grid.take();
    ms_send(&mut ime::ime_message(msg_type::CANDIDATE_LIST_DATA, &server.get_candidate_list_data()));
    let log = grid.take();
    assert!(log.contains(&"SetCellTextValue(1,0,\"ab\",1,false)".to_string()));
    assert!(log.contains(&"SetSelection(0,1)".to_string()));
    // CANDIDATE_LIST_SELECTION runs SetupWindow too.
    ex.data().borrow_mut().selection = 0;
    ms_send(&mut ime::ime_message(msg_type::CANDIDATE_LIST_SELECTION, &server.get_candidate_list_data()));
    assert!(grid.take().contains(&"SetSelection(0,0)".to_string()));
    // END_CANDIDATE_LIST: destroyed, the focus back to the edit.
    send(msg_type::END_CANDIDATE_LIST);
    assert!(p.get_candidate_list_win().is_none());
    assert!(!is_child(&main, &lw));
    assert!(Rc::ptr_eq(&wm.get_focus().unwrap(), &as_ref(&e)));
    // Disabled: nothing.
    p.set_candidate_list_win_enabled(false);
    send(msg_type::START_CANDIDATE_LIST);
    assert!(p.get_candidate_list_win().is_none());
}

#[test]
fn server_proxy_and_windows_with_a_fake_imm() {
    let (wm, main) = setup();
    let font = mono(8, 16);
    system_font(&font);
    install_grid();
    ime::set_language_manager_service(Some(Rc::new(Lang(15))));
    let imm = FakeImm::new(true);
    let server = install_server(Some(imm.clone()));
    server.init();
    let _e = focused_edit(&wm, &main, "", 50, 50, 250, 70);
    let p = WinIMEProxy::new();
    p.init();
    assert!(ime::framework_is_in_tick(&p.as_tick_service().unwrap()));
    // What an IME platform does: fill the server's data, Set(), send.
    let ex = server.composition_data_ex();
    ex.assign_string(&utf16("日本"));
    ex.assign_attributes(&[attr::TARGET_CONVERTED, attr::CONVERTED]);
    ex.data().borrow_mut().caret = 2;
    ex.set();
    send(msg_type::START_COMPOSITION);
    ms_send(&mut ime::ime_message(msg_type::COMPOSITION_STRING, &server.get_composition_string_data()));
    let c = composition_of(&p);
    assert_eq!(text_of(&*c), "日本");
    // Two 3-byte characters: the caret after both is byte 6.
    assert_eq!(c.get_insertion_index(), 6);
    // The language (15) differs from the stored one (0): stored, colours redone.
    assert_eq!(c.ime.language(), 15);
    let cl = server.candidate_list_data_ex();
    cl.assign_strings(vec![utf16("日"), utf16("火")]);
    cl.set();
    send(msg_type::START_CANDIDATE_LIST);
    ms_send(&mut ime::ime_message(msg_type::CANDIDATE_LIST_DATA, &server.get_candidate_list_data()));
    let (_, grid) = last_grid();
    assert!(grid.take().contains(&"SetCellTextValue(1,1,\"火\",1,false)".to_string()));
    send(msg_type::END_CANDIDATE_LIST);
    send(msg_type::END_COMPOSITION);
    assert!(p.get_composition_win().is_none() && p.get_candidate_list_win().is_none());
    p.shutdown();
    server.shutdown();
    assert_eq!(ime::framework_tick_count(), 0);
}

// ---------------------------------------------------------------------------
// WinIMEComposition
// ---------------------------------------------------------------------------

/// A composition window initialised under `main` (through `ChildAdd`).
fn add_composition(main: &WinRef) -> Rc<WinIMEComposition> {
    let c = WinIMEComposition::new();
    assert!(main.child_add(&as_ref(&c)));
    c
}

fn comp_data(s: &str, attrs: Option<&[u8]>, caret: u32, language: u32) -> data::IMECompositionStringData {
    let u = utf16(s);
    data::IMECompositionStringData {
        length: u.len().trunc::<u32>(),
        string: if u.is_empty() { None } else { Some(u) },
        attributes: attrs.map(<[u8]>::to_vec),
        caret,
        language,
    }
}

#[test]
fn composition_ctor_defaults() {
    let _ = setup();
    let c = WinIMEComposition::new();
    // Constructor: the text edit is created with flag 4607, which yields flags 4603; the remaining fields start zeroed and the underline colours are 0xFFFFFFFF.
    assert_eq!(c.edit.flags(), 4603);
    assert_eq!(c.ime.flags(), 0);
    assert_eq!(c.ime.font_colors(), [0; 8]);
    assert_eq!(c.ime.attribute_colors(), [0xFFFF_FFFF; 4]);
    assert_eq!(c.ime.language(), 0);
    assert!(c.ime.attributes().is_empty() && c.ime.target().is_none() && c.ime.target_edit().is_none());
    assert!(!c.get_flag(INITIALIZED));
}

#[test]
fn composition_window_position() {
    let (wm, main) = setup();
    system_font(&mono(8, 16));
    // Without a window manager there is no focus window: no target, and the position is (2, 2). Height: one line (16) plus 2.
    services::set_wm(None);
    let lone = WinIMEComposition::new();
    lone.init();
    assert!(lone.ime.target().is_none());
    assert_eq!((lone.get_l(), lone.get_t(), lone.get_h()), (2, 2, 18));
    services::set_wm(Some(wm.clone()));
    // A target that is not a text edit: (2, 2) in its coordinates.
    let plain = Rec::new("plain", &log());
    plain.set_area(200, 100, 400, 300);
    assert!(main.child_add(&as_ref(&plain)));
    wm.set_focus(Some(&as_ref(&plain)));
    let c = add_composition(&main);
    assert!(c.ime.target().is_some() && c.ime.target_edit().is_none());
    assert_eq!((c.get_l(), c.get_t(), c.get_h()), (202, 102, 18));
    // A text edit: the insertion point, clamped to the edit's size.
    let e = focused_edit(&wm, &main, "abcdefghijklmnopqrstuvwxyz", 10, 400, 60, 420);
    e.set_insertion_index(4);
    let c = add_composition(&main);
    assert_eq!((c.get_l(), c.get_t()), (10 + 5 + 4 * 8, 400));
    // Past the edit's width (x = 5 + 20 * 8; `set_insertion_index` does not scroll): clamped to the edit's width.
    e.set_insertion_index(20);
    assert_eq!(e.get_position_from_line_and_column(0, 20), (165, 0));
    c.set_window_position();
    assert_eq!((c.get_l(), c.get_t()), (10 + 50, 400));
    // Below the edit's height (line 2: y = 32): clamped to GetH() (20).
    e.set_text_string("ab\ncd\nef", false);
    e.set_insertion_index(7);
    assert_eq!(e.get_insertion_line_and_column(), (2, 1));
    c.set_window_position();
    assert_eq!((c.get_l(), c.get_t()), (10 + 5 + 8, 400 + 20));
    // Korean: no extra 2 pixels.
    let korean = comp_data("a", None, 0, ime::LANGUAGE_KOREAN);
    let k = Rc::new(RefCell::new(korean));
    c.do_message(&mut ime::ime_message(msg_type::COMPOSITION_STRING, &k));
    assert_eq!(c.ime.language(), 20);
    c.set_window_position();
    assert_eq!(c.get_h(), 16);
}

#[test]
fn composition_window_colors() {
    let (wm, main) = setup();
    system_font(&mono(8, 16));
    // Without a text edit target (the main window has the focus).
    let c = add_composition(&main);
    // Window colours: fill colours are created as packed RGB in the test graphics system and set through `set_composition_font_color`, kept and packed into the edit's colours.
    assert_eq!(c.ime.font_colors(), [0, 0xFFFFFF, 0, 0xFFFFFF, 0, 0xFFFFFF, 0xFF0000, 0x808080]);
    let colors = c.edit.colors();
    assert_eq!(
        &colors[..8],
        &[0xFF000000, 0xFFFFFFFF, 0xFF000000, 0xFFFFFFFF, 0xFF000000, 0xFFFFFFFF, 0xFFFF0000, 0xFF808080]
    );
    assert_eq!(c.ime.attribute_colors(), [0xFFFFFF, 0, 0, 0xC00000]);
    assert_eq!(c.get_fill_color_rgb(), 0xFFFFFF);
    // GetCompositionFontColor: index <= 7 through the edit's GetFontColor.
    assert_eq!(c.get_composition_font_color(6), Some(0xFF0000));
    assert_eq!(c.get_composition_font_color(8), None);
    assert!(!c.set_composition_font_color(8, 0x123456));
    // A text edit target with its own colours: they are copied; colour 0
    // underlines 1 and 2, colour 1 underlines 0; its fill colour.
    let e = focused_edit(&wm, &main, "x", 10, 10, 200, 30);
    e.set_font_color_idx(0, 0x112233);
    e.set_font_color_idx(1, 0x445566);
    e.set_font_color_idx(4, 0x778899);
    e.set_fill_color_rgb3(0x0A, 0x0B, 0x0C);
    let c = add_composition(&main);
    assert_eq!(c.get_font_color(0), Some(0x112233));
    assert_eq!(c.get_font_color(1), Some(0x445566));
    assert_eq!(c.get_font_color(4), Some(0x778899));
    assert_eq!(c.ime.attribute_colors(), [0x445566, 0x112233, 0x112233, 0xC00000]);
    assert_eq!(c.get_fill_color_rgb(), 0x0A0B0C);
    // The composition colours stay those of the first part.
    assert_eq!(c.ime.font_colors()[0], 0);
    // Korean: colour 0 = colour 4, colour 1 and the fill = the highlight
    // fill colour (0x808080 from colour 7).
    let k = Rc::new(RefCell::new(comp_data("a", None, 0, ime::LANGUAGE_KOREAN)));
    c.do_message(&mut ime::ime_message(msg_type::COMPOSITION_STRING, &k));
    assert_eq!(c.get_font_color(0), Some(0x778899));
    assert_eq!(c.get_font_color(1), Some(0x808080));
    assert_eq!(c.get_fill_color_rgb(), 0x808080);
}

#[test]
fn composition_string_attributes_and_caret() {
    let (_wm, main) = setup();
    system_font(&mono(8, 16));
    let c = add_composition(&main);
    // Null data: nothing.
    c.set_composition_string(None);
    assert_eq!(text_of(&*c), "");
    // "aéb": 4 bytes of UTF-8; attributes per unit; caret 2 = after 'é'
    // (GetCharLength steps 1 and 2).
    let d = comp_data("aéb", Some(&[3, 4, 255]), 2, 0);
    c.set_composition_string(Some(&d));
    assert_eq!(c.get_text(), "aéb".as_bytes().to_vec());
    assert_eq!(c.get_w(), 4 * 8 + 4);
    assert_eq!(c.ime.attributes(), vec![3, 0, 0]);
    assert_eq!(c.get_insertion_index(), 3);
    // Without attributes the vector stays; without a string the text stays.
    let d = comp_data("xy", None, 0, 0);
    c.set_composition_string(Some(&d));
    assert_eq!(text_of(&*c), "xy");
    assert_eq!(c.ime.attributes(), vec![3, 0, 0]);
    assert_eq!(c.get_insertion_index(), 0);
    let mut d = comp_data("", Some(&[1]), 1, 0);
    d.length = 1;
    c.set_composition_string(Some(&d));
    assert_eq!(text_of(&*c), "xy");
    assert_eq!(c.ime.attributes(), vec![1]);
    assert_eq!(c.get_insertion_index(), 1);
    // A caret past the text steps one byte per character.
    let d = comp_data("", None, 5, 0);
    c.set_composition_caret_position(Some(&d));
    assert_eq!(c.get_insertion_index(), 2);
}

#[test]
fn composition_paint_underlines() {
    let (_wm, main) = setup();
    let font = RecFont::new(8, 16);
    let f: Rc<dyn FontInterface> = font.clone();
    system_font(&f);
    let c = add_composition(&main);
    // The edit's own painting comes first: capture it with no underlines.
    c.set_composition_string(Some(&comp_data("aéb", Some(&[0, 0, 0]), 0, 0)));
    let _ = take_dc_log(c.as_win());
    assert!(c.on_paint());
    let edit_part = take_dc_log(c.as_win());
    // Attributes 1, 2, 3 on 'a', 'é', 'b' (bytes 0, 1, 3).
    c.set_composition_string(Some(&comp_data("aéb", Some(&[1, 2, 3]), 0, 0)));
    let _ = take_dc_log(c.as_win());
    font.take();
    assert!(c.on_paint());
    let all = take_dc_log(c.as_win());
    assert_eq!(&all[..edit_part.len()], &edit_part[..]);
    // h = 16, ascent 12: 12 + 16 / 5 = 15 below the line top (the area's bottom, 18, is
    // larger). x from GetPositionFromLineAndColumn (gutter 0), to x + GetAdvanceWidth (8). Colours
    // from the stored colour values: 1 → black, 2 → black, 3 → 0xC00000, packed by
    // ConvertNativeToPackedRGB.
    assert_eq!(c.win().area_to_draw_to(), Rect::new(0, 0, 36, 18));
    assert_eq!(
        &all[edit_part.len()..],
        &[
            "SetColor(0xff000000)",
            "Line(0,15,8,15)",
            "SetColor(0xff000000)",
            "Line(8,15,16,15)",
            "Line(8,16,16,16)",
            "SetColor(0xffc00000)",
            "Line(24,15,32,15)",
        ]
    );
    // GetAdvanceWidth gets each character's bytes.
    let adv: Vec<String> = font.take().into_iter().filter(|s| s.starts_with("GetAdvanceWidth")).collect();
    assert_eq!(adv, vec!["GetAdvanceWidth(\"a\")", "GetAdvanceWidth(\"é\")", "GetAdvanceWidth(\"b\")"]);
    // Korean: only the edit's painting.
    let k = Rc::new(RefCell::new(comp_data("aéb", Some(&[1, 2, 3]), 0, ime::LANGUAGE_KOREAN)));
    c.do_message(&mut ime::ime_message(msg_type::COMPOSITION_STRING, &k));
    let _ = take_dc_log(c.as_win());
    c.on_paint();
    assert!(!take_dc_log(c.as_win()).iter().any(|s| s.starts_with("Line")));
}

#[test]
fn composition_flags_and_the_slot_mixup() {
    let (_wm, main) = setup();
    system_font(&mono(8, 16));
    let c = add_composition(&main);
    let edit_flags = c.edit.flags();
    // `set_composition_flag` sets the edit's flags to `composition_flags | f`: the edit flags become 2 (WRAPPED, then nothing to clear), and the composition flags stay 0.
    c.set_composition_flag(flag::WRAPPED);
    assert_eq!(c.get_composition_flags(), 0);
    assert_eq!(c.edit.flags(), flag::WRAPPED);
    // Setting the composition flags: bit 1 turns the edit's OUTLINE on.
    c.set_edit_flags(edit_flags);
    c.set_composition_flags(composition::comp_flag::OUTLINE | 0x100);
    assert_eq!(c.get_composition_flags(), 0x101);
    assert!(c.is_composition_flag_set(0x100));
    assert_eq!(c.edit.flags(), edit_flags | flag::OUTLINE);
    c.set_composition_flags(0x100);
    assert_eq!(c.edit.flags(), edit_flags);
    // `clear_composition_flag` sets the edit flags to `composition_flags & !f`.
    c.clear_composition_flag(0x100);
    assert_eq!(c.get_composition_flags(), 0x100);
    assert_eq!(c.edit.flags(), 0);
    c.clear_composition_flag(0x1);
    assert_eq!(c.edit.flags(), 0);
    // Before Init, SetCompositionFlags only stores.
    let fresh = WinIMEComposition::new();
    let f0 = fresh.edit.flags();
    fresh.set_composition_flags(1);
    assert_eq!((fresh.get_composition_flags(), fresh.edit.flags()), (1, f0));
}

#[test]
fn composition_set_caret_color_does_nothing() {
    let (_wm, main) = setup();
    system_font(&mono(8, 16));
    let c = add_composition(&main);
    let before = c.get_caret_color();
    // `set_caret_color` calls the caret colour getter on a copy of its argument.
    c.set_caret_color(0x00FF00);
    assert_eq!(c.get_caret_color(), before);
    // Through the WinTextEditInterface interface as well (the same function).
    let te = text_edit::query_text_edit(c.as_win()).unwrap();
    te.set_caret_color(0x00FF00);
    assert_eq!(c.get_caret_color(), before);
    // A plain WinTextEdit does change it.
    let e = text_edit::new_text_edit(0);
    e.set_caret_color(0x00FF00);
    assert_eq!(e.get_caret_color(), Some(0x00FF00));
}

#[test]
fn composition_is_a_text_edit() {
    let (wm, main) = setup();
    system_font(&mono(8, 16));
    let c = add_composition(&main);
    // query_text_edit reaches it through the caster `ime::register` adds.
    let te = text_edit::query_text_edit(c.as_win()).expect("cIGZWinTextEdit");
    te.set_text_string("hello", false);
    assert_eq!(text_of(&*c), "hello");
    assert_eq!(te.get_text_length(), 5);
    assert!(text_edit::as_text_edit(c.as_win()).is_none());
    assert!(ime::as_ime_composition(c.as_win()).is_some());
    assert!(composition::as_composition(c.as_win()).is_some());
    // The proxy's OnTick counts a focused composition as a text window.
    let imm = FakeImm::new(true);
    install_server(Some(imm.clone()));
    let p = WinIMEProxy::new();
    p.init();
    let q = listen(msg_type::QUERY_TEXT_INPUT);
    wm.set_focus(Some(&as_ref(&c)));
    for _ in 0..4 {
        ime::framework_tick(0);
    }
    assert_eq!(p.last_focus(), c.win.handle());
    assert!(q.got.borrow().is_empty());
    // A composition as the target of another composition: its text edit.
    let c2 = add_composition(&main);
    assert!(Rc::ptr_eq(&c2.ime.target_edit().unwrap(), &as_ref(&c)));
    // `DoMessage` passes the edit's caret message only to the base window's handler.
    let mut blink = Message::new(text_edit::MSG_CARET_BLINK, 0, 0, 0);
    let on = c.edit.caret_on();
    c.do_message(&mut blink);
    assert_eq!(c.edit.caret_on(), on);
}

// ---------------------------------------------------------------------------
// WinIMECandidateList
// ---------------------------------------------------------------------------

#[test]
fn candidate_list_init_sequence() {
    let (wm, main) = setup();
    system_font(&mono(8, 16));
    install_grid();
    let e = focused_edit(&wm, &main, "x", 100, 50, 300, 70);
    let l = WinIMECandidateList::new();
    assert_eq!(l.ime.colors(), [0; 6]);
    assert!(main.child_add(&as_ref(&l)));
    assert_eq!(l.get_id(), ime::ID_CANDIDATE_LIST_WIN);
    assert!(l.get_flag(INITIALIZED) && l.get_flag(PRIVATE_BUFFER));
    assert!(Rc::ptr_eq(&l.ime.target().unwrap(), &as_ref(&e)));
    // (0, 20 + 2) in the edit's coordinates; SetArea(10, 10, 100, 100) gave
    // the size.
    let a = l.get_area();
    assert_eq!((a.left, a.top, a.right - a.left, a.bottom - a.top), (100, 72, 90, 90));
    // The WinGen flags: moveable, the disabled buttons, no title bar, no
    // outline.
    let expected = gen_flag::MOVEABLE
        | gen_flag::CLOSE_DISABLED
        | gen_flag::GOBACK_DISABLED
        | gen_flag::MINMAX_DISABLED
        | gen_flag::NO_TITLE_BAR
        | gen_flag::NO_OUTLINE;
    assert_eq!(l.r#gen.flags_raw(), expected);
    assert!(l.r#gen.title_bar().is_none());
    assert_eq!(l.r#gen.gutters(), (16, 16));
    assert_eq!(l.get_fill_color_rgb(), 0x808080);
    // The system font, the six colours.
    assert!(l.get_font().is_some());
    assert_eq!(l.ime.colors(), [0, 0xFFFFFF, 0, 0xFFFFFF, 0xFFFFFF, 0]);
    // `new WinGrid(105471)` and its set-up, in call order.
    let (flags, grid) = last_grid();
    assert_eq!(flags, 105471);
    assert_eq!(
        grid.take(),
        vec![
            "SetDefaultFont(true)",
            "SetGutters(0,0,0,0)",
            "ActLikeAListbox(2,1,true)",
            "ClearFlag(0x2)",
            "ClearFlag(0x4)",
            "SetFlag(0x200)",
            "SetFlag(0x20)",
            "ClearFlag(0x40)",
            "SetFlag(0x1000)",
            "ClearFlag(0x1)",
            "SetDefaultFontColor(0x0,0)",
            "SetDefaultFontColor(0xffffff,1)",
            "SetDefaultFontColor(0x0,2)",
            "SetDefaultFontColor(0xffffff,3)",
            "SetDefaultFontColor(0xffffff,4)",
            "SetDefaultFontColor(0x0,5)",
        ]
    );
    let gw = grid.win.clone();
    assert!(!gw.get_flag(ENABLED));
    assert_eq!(gw.get_fill_color_rgb(), 0xFFFFFF);
    assert!(is_child(&as_ref(&l), &gw));
    // Initialising the window manager took the focus; shutdown gives it back.
    assert!(Rc::ptr_eq(&wm.get_focus().unwrap(), &as_ref(&l)));
    assert!(l.shutdown());
    assert!(Rc::ptr_eq(&wm.get_focus().unwrap(), &as_ref(&e)));
    assert!(l.ime.target().is_none());
    // Without a target window: (32, 32). Without a grid constructor the
    // window has no grid.
    candidate_list::set_grid_ctor(None);
    services::set_wm(None);
    let lone = WinIMECandidateList::new();
    lone.init();
    assert_eq!((lone.get_l(), lone.get_t()), (32, 32));
    assert!(lone.ime.grid().is_none());
}

#[test]
fn candidate_list_setup_window_layout() {
    let (wm, main) = setup();
    system_font(&mono(8, 16));
    install_grid();
    let _e = focused_edit(&wm, &main, "x", 100, 50, 300, 70);
    let l = WinIMECandidateList::new();
    main.child_add(&as_ref(&l));
    let (_, grid) = last_grid();
    grid.take();
    let mut d = data::IMECandidateListData {
        candidates: Some(vec![vec![0x61, 0x62, 0], vec![0x63, 0], vec![0x64, 0x65, 0x66, 0x67, 0]]),
        count: 3,
        selection: 1,
        language: 0,
    };
    // `SetupWindow`: h = 16, g = 2; the number column is 12 (the texts `1` to `3` are 8 + 2) + 4 = 16; the candidate column (`defg`) is 32 + 2 + 4 = 38; rows 3.
    l.setup_window(Some(&d));
    assert_eq!(
        grid.take(),
        vec![
            "GetCellUsedRange",
            "SetDefaultRowHeight(16)",
            "SetCellTextValue(0,0,\"1\",1,false)",
            "SetCellTextValue(1,0,\"ab\",1,false)",
            "SetCellTextValue(0,1,\"2\",1,false)",
            "SetCellTextValue(1,1,\"c\",1,false)",
            "SetCellTextValue(0,2,\"3\",1,false)",
            "SetCellTextValue(1,2,\"defg\",1,false)",
            "SetCellGutters(2,2,2,2)",
            "SetColumnWidth(0,1,20)",
            "SetColumnWidth(1,1,42)",
            "SetSelection(0,1)",
            "MakeCellVisible(0,1)",
        ]
    );
    // The grid (42 + 16, (16 + 4) * 3) at (6, 6); the window 14 / 12 larger,
    // inside the main window: not moved.
    let ga = grid.win.get_area();
    assert_eq!((ga.left, ga.top, ga.right, ga.bottom), (6, 6, 64, 66));
    let a = l.get_area();
    assert_eq!((a.left, a.top, a.right, a.bottom), (100, 72, 172, 144));
    // Rows in use are deleted first: DeleteRows(0, rows, 3).
    grid.used.set(Rect::new(0, 0, 2, 3));
    l.set_candidate_list_data(Some(&d));
    assert_eq!(&grid.take()[..3], &["GetCellUsedRange", "DeleteRows(0,3,3)", "SetDefaultRowHeight(16)"]);
    grid.used.set(Rect::new(0, 0, 0, 0));
    // No candidates: two 16-wide columns, no rows.
    d.count = 0;
    l.setup_window(Some(&d));
    assert_eq!(
        grid.take(),
        vec![
            "GetCellUsedRange",
            "SetDefaultRowHeight(16)",
            "SetCellGutters(2,2,2,2)",
            "SetColumnWidth(0,1,20)",
            "SetColumnWidth(1,1,20)",
            "SetSelection(0,1)",
            "MakeCellVisible(0,1)",
        ]
    );
    assert_eq!((l.get_w(), l.get_h()), (16 + 20 + 14, 12));
    // More than 8 candidates: 9 rows.
    d.candidates = Some((0..10).map(|i| vec![0x30 + i.trunc::<u16>(), 0]).collect());
    d.count = 10;
    l.setup_window(Some(&d));
    grid.take();
    assert_eq!(grid.win.get_h(), (16 + 4) * 9);
    assert_eq!(l.get_h(), (16 + 4) * 9 + 12);
    // Null data: the grid reset only.
    l.setup_window(None);
    assert_eq!(grid.take(), vec!["GetCellUsedRange", "SetDefaultRowHeight(16)"]);
}

#[test]
fn candidate_list_stays_inside_the_parent() {
    let (wm, main) = setup();
    system_font(&mono(8, 16));
    install_grid();
    let _e = focused_edit(&wm, &main, "x", 100, 50, 300, 70);
    let l = WinIMECandidateList::new();
    main.child_add(&as_ref(&l));
    let d = data::IMECandidateListData { candidates: Some(vec![vec![0x61, 0]]), count: 1, selection: 0, language: 0 };
    l.setup_window(Some(&d));
    let (w, h) = (l.get_w(), l.get_h());
    // Past the right and bottom edges: shifted to end at 799 / 599.
    l.win_move_to(780, 590);
    l.setup_window(Some(&d));
    let a = l.get_area();
    assert_eq!((a.right, a.bottom), (799, 599));
    assert_eq!((a.right - a.left, a.bottom - a.top), (w, h));
    // Left of 0: the left edge moves to 1 and the right one stays (the
    // window narrows).
    l.win_move_to(-5, 10);
    l.setup_window(Some(&d));
    let a = l.get_area();
    assert_eq!((a.left, a.top, a.right, a.bottom), (1, 10, w - 5, 10 + h));
}

#[test]
fn candidate_list_messages_colors_flags_and_font() {
    let (wm, main) = setup();
    system_font(&mono(8, 16));
    install_grid();
    let e = focused_edit(&wm, &main, "", 100, 50, 300, 70);
    let l = WinIMECandidateList::new();
    main.child_add(&as_ref(&l));
    let (_, grid) = last_grid();
    grid.take();
    // `DoMessage`: both data messages run `SetupWindow`; a character goes to the target.
    let d = Rc::new(RefCell::new(data::IMECandidateListData {
        candidates: Some(vec![vec![0x61, 0]]),
        count: 1,
        selection: 0,
        language: 0,
    }));
    l.do_message(&mut ime::ime_message(msg_type::CANDIDATE_LIST_DATA, &d));
    assert!(grid.take().contains(&"SetCellTextValue(1,0,\"a\",1,false)".to_string()));
    l.do_message(&mut ime::ime_message(msg_type::CANDIDATE_LIST_SELECTION, &d));
    assert!(!grid.take().is_empty());
    let mut ch = Message::new(msg::CHARACTER, u64::from(b'q'), 0, 0);
    l.do_message(&mut ch);
    assert_eq!(text_of(&*e), "q");
    // The colours: index <= 5.
    assert_eq!(l.get_candidate_list_font_color(5), Some(0));
    assert_eq!(l.get_candidate_list_font_color(6), None);
    assert!(l.set_candidate_list_font_color(2, 0x123456));
    assert_eq!(l.get_candidate_list_font_color(2), Some(0x123456));
    assert!(!l.set_candidate_list_font_color(6, 1));
    // The flags: setting and clearing a candidate-list flag both go through `set_candidate_list_flags`.
    l.set_candidate_list_flag(0x4);
    l.set_candidate_list_flag(0x1);
    assert_eq!(l.get_candidate_list_flags(), 0x5);
    assert!(l.is_candidate_list_flag_set(0x4));
    l.clear_candidate_list_flag(0x4);
    assert_eq!(l.get_candidate_list_flags(), 0x1);
    l.set_candidate_list_flags(0x30);
    assert_eq!(l.get_candidate_list_flags(), 0x30);
    // SetFont: replaces and returns the init flag; the grid keeps its font.
    let f = mono(4, 8);
    assert!(l.set_font(Some(f.clone())));
    assert!(Rc::ptr_eq(&l.get_font().unwrap(), &f));
    assert!(grid.take().is_empty());
    assert!(!WinIMECandidateList::new().set_font(None));
}

/// `as_ime_composition` / `as_ime_candidate_list`: IID answered and typed face present, else None.
#[test]
fn ime_faces_need_the_iid_and_the_face() {
    let _ = setup();
    let plain: WinRef = av_win::win::new_gzwin();
    assert!(ime::as_ime_composition(&*plain).is_none());
    assert!(ime::as_ime_candidate_list(&*plain).is_none());
    let c = com::get_class_object(ime::CLSID_GZWIN_IME_COMPOSITION, ime::IID_IGZWINIMECOMPOSITION)
        .and_then(|o| o.as_win())
        .unwrap();
    assert!(c.ime_composition_face().is_some());
    assert!(c.ime_candidate_list_face().is_none());
    assert!(ime::as_ime_candidate_list(&*c).is_none());
    let l = com::get_class_object(ime::CLSID_GZWIN_IME_CANDIDATE_LIST, ime::IID_IGZWINIMECANDIDATELIST)
        .and_then(|o| o.as_win())
        .unwrap();
    assert!(l.ime_candidate_list_face().is_some());
    assert!(ime::as_ime_composition(&*l).is_none());
}

/// Registry census: the proxy's init subscribes to exactly these four messages, in this order.
#[test]
fn proxy_subscription_list_is_the_originals() {
    assert_eq!(proxy::REGISTERED_MESSAGES, [717507598, 717507601, 717508305, 717508308]);
    assert_eq!(proxy::REGISTERED_MESSAGES, [0x2ac4_4c0e, 0x2ac4_4c11, 0x2ac4_4ed1, 0x2ac4_4ed4]);
}
