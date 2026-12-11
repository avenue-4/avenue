//! IDs and constants of the engine's log and tools modules,
//! as printed by the original (signed ones also given as u32). Checked by
//! `tests/ids.rs` against the original game.

// ---------------------------------------------------------------- Log ----

/// `Log::cService` system service ID (`SystemService(162962510, 8999999)`).
pub const SID_LOG_SERVICE: u32 = 162962510; // 0x09B69C4E
/// `Log::cIService` IID (interface answers it with `this + 0x28`).
pub const IID_LOG_SERVICE: u32 = 162962502; // 0x09B69C46
/// Service priority.
pub const LOG_SERVICE_PRIORITY: i32 = 8999999; // 0x0089543F
/// `Log::cIOutputBackEnd` IID.
pub const IID_LOG_OUTPUT_BACKEND: u32 = 1236814587; // 0x49B84AFB

/// Default output level everywhere (service `f90`, back end `f24`).
pub const LEVEL_DEFAULT: i32 = i32::MAX;

/// `Output`/`OutputLevel` format into a 1024-byte stack buffer; longer
/// messages are re-printed into a 1025-byte buffer, i.e. truncated to 1024.
pub const LOG_FORMAT_BUFFER: usize = 1024;

/// `OutputLowLevel` drops a message when its re-entrancy counter reaches this.
pub const LOG_MAX_DEPTH: u32 = 4;

/// `cDefaultOutputBackEnd::Output` builds the line in a 4000-byte stack
/// buffer when `prefix + group + ": " + text <= 3967`; otherwise it writes
/// the four pieces separately.
pub const LOG_LINE_STACK_LIMIT: usize = 3967;

/// Separator between group and text (`kSeparatorLen = 2`).
pub const LOG_SEPARATOR: &str = ": ";

/// Name template of default back ends (`sprintf("BackEnd%d", sInstantiationCount++)`).
pub const DEFAULT_BACKEND_NAME_PREFIX: &str = "BackEnd";

/// Framework options read by `cService::Init` (lists of `group=level` or
/// `level` tokens separated by `:`).
pub const OPTION_FILTER_LEVEL: &str = "filterLevel";
pub const OPTION_LOG_LEVEL: &str = "logLevel";

/// Commands registered by `CommandSupport` (`Lib`) that drive `Log`.
pub const CMD_CREATE_GZLOG: u32 = 1807486381; // 0x6BBC0DAD "CreateGZLog"
pub const CMD_GZLOG: u32 = 0x8BA12D18; // printed -1952371432, "GZLog"
pub const CMD_SET_GZLOG_LEVEL: u32 = 1271158812; // 0x4BC4581C "SetGZLogLevel"

// -------------------------------------------------------------- Tools ----

/// Identifier of the tools COM director.
pub const DIRECTOR_ID: u32 = 1549045916; // 0x5C54909C

/// CLSIDs registered by the director's constructor (`AddCls`).
pub const CLSID_WIN_TEST_SERVICE: u32 = 1141764774; // 0x440DF2A6 (dead, not ported)
pub const CLSID_REALTIME_DEBUG_DISPLAY: u32 = 68461233; // 0x0414A2B1
pub const CLSID_WIN_DEBUG_DISPLAY: u32 = 0xC414BAE9; // printed -1005274391

/// IID used by `OnStart` to fetch the RTD as a system service.
pub const IID_SYSTEM_SERVICE: u32 = 679458455;

/// `RealtimeDebugDisplay` system service ID / priority / interface IID.
pub const SID_REALTIME_DEBUG_DISPLAY: u32 = 0x8414A2C2; // printed -2079022398 (= 2215944898)
pub const RTD_PRIORITY: i32 = 4000000;
pub const IID_REALTIME_DEBUG_DISPLAY: u32 = 1616159483; // 0x6054A2FB
/// Allocation size of the service object (`_Znwm(96)`).
pub const RTD_OBJECT_SIZE: usize = 96;

/// MessageServer (v1) used by the RTD and the overlay window.
pub const SID_MESSAGE_SERVER: u32 = 1678128007; // 0x64063387
pub const IID_MESSAGE_SERVER: u32 = 3238549282; // 0xC1085722 (printed -1056418014)

/// Messages posted by the RTD.
pub const MSG_RTD_SHOW: u32 = 1653602310; // 0x628FF806
pub const MSG_RTD_HIDE: u32 = 0xE28FF811; // printed -493881327
/// Posted on every Add*, sent (synchronously) on every Remove*.
pub const MSG_RTD_RELAYOUT: u32 = 1116639346; // 0x428E9072

/// Kinds of RTD entry; this constant is the text kind.
pub const RTD_KIND_TEXT: u8 = 0;
pub const RTD_KIND_BAR_GRAPH: u8 = 1;
pub const RTD_KIND_STRIP_METER: u8 = 2;

/// Value-entry dirty threshold: a value is dirty when `|new - old| > 1.0`.
pub const RTD_DIRTY_THRESHOLD: f32 = 1.0;

/// Preference that gates the whole module (`MacPreferences::GetBoolean(kShowFps, 0)`).
pub const PREF_SHOW_FPS: &str = "kShowFps";
/// Framework option checked by `PostAppInit` to install the spy hot key (`"Sp" + "y"`).
pub const OPTION_GZSPY: &str = "GZSpy";

// ----------------------------------------------- DebugDisplayWindow (Window) --

/// Window ID and name of the overlay.
pub const WIN_DEBUG_DISPLAY_ID: u32 = 1252757829; // 0x4AAB9145
pub const WIN_DEBUG_DISPLAY_NAME: &str = "cGZWinDebugDisplay";
pub const WIN_DEBUG_DISPLAY_OBJECT_SIZE: usize = 424;
/// Interface ID of the window interface, used when creating the overlay.
pub const IID_IGZWIN: u32 = 582615329; // 0x22BA0121

/// Text row window (`WinRTDEntry`).
pub const WIN_RTD_ENTRY_NAME: &str = "cGZWinRTDEntry";
/// The entry's ID is set to this value during initialisation. Once the window itself has been initialised, the ID is set again to a second value.
pub const WIN_RTD_ENTRY_ID_FIRST: u32 = 0x4AAB911C;
pub const WIN_RTD_ENTRY_ID: u32 = 0x8A0AF5A2; // printed -1978993246
/// Graph row window (`WinRTDGraphEntry`).
pub const WIN_RTD_GRAPH_ENTRY_NAME: &str = "cGZWinRTDGraphEntry";
pub const WIN_RTD_GRAPH_ENTRY_ID: u32 = 1252757804; // 0x4AAB912C

/// Font of the text rows: the font system is asked for the named font, "Arial, Arial MT", at size
/// 11.
pub const RTD_FONT_NAME: &str = "Arial, Arial MT";
pub const RTD_FONT_SIZE: i32 = 11;
/// `FontSys` service ID / IID.
pub const SID_FONT_SYSTEM: u32 = 543635808;
pub const IID_FONT_SYSTEM: u32 = 6764896;

/// Initial overlay area is (4, 4, 8, 8). On setup, the maximum text width is the screen width minus 4, and the overlay does not grow upward.
pub const OVERLAY_INITIAL_AREA: (i32, i32, i32, i32) = (4, 4, 8, 8);
pub const OVERLAY_TEXT_WIDTH_MARGIN: u32 = 4;
/// `sDefWidthText = (u16)(screenW + 65276)` i.e. `screenW - 260` modulo 2^16.
pub const RTD_TEXT_WIDTH_ADD: u16 = 65276;

/// Initial values of the WinRTDEntry statics in `__DATA` (read from the binary).
pub const RTD_STATIC_FG_COLOR_INITIAL: u32 = 0xFFFFFFFF;
pub const RTD_STATIC_DEF_WIDTH_TEXT_INITIAL: i32 = 384;
pub const RTD_STATIC_DEF_HEIGHT_TEXT_INITIAL: i32 = 15;
pub const RTD_STATIC_DEF_WIDTH_BAR_INITIAL: i32 = 384;
pub const RTD_STATIC_DEF_HEIGHT_BAR_INITIAL: i32 = 4;

/// Background colour applied the first time the entry is initialised.
pub const RTD_BG_RGB: (u8, u8, u8) = (0, 0, 0);
pub const RTD_FG_RGB: (u8, u8, u8) = (8, 220, 154);

/// Palette for graph entries, populated on first paint.
pub const RTD_GRAPH_PALETTE: [(u8, u8, u8); 16] = [
    (77, 164, 23),
    (226, 218, 52),
    (198, 32, 28),
    (0, 0, 127),
    (63, 0, 127),
    (0, 63, 127),
    (127, 0, 63),
    (127, 63, 0),
    (0, 63, 127),
    (0, 127, 63),
    (255, 0, 255),
    (255, 255, 0),
    (0, 255, 255),
    (0, 255, 255),
    (0, 255, 255),
    (0, 255, 255),
];

/// Key codes handled by the debug display's key-down handler.
pub const KEY_ESCAPE: u32 = 27;
pub const KEY_R: u32 = 82;

// -------------------------------------------------------------- WinSpy --

/// Window manager service used by the spy (`SysServPtr<WinMgrInterface, 1444, 2752988254>`).
pub const SID_WIN_MGR: u32 = 0xA417445E; // printed -1541979042
pub const IID_WIN_MGR: u32 = 1444;
/// Control manager (`SysServPtr<WinCtrlMgrInterface, 583199519, 3267554063>`).
pub const SID_WIN_CTRL_MGR: u32 = 0xC2C2EB0F; // printed -1027413233
pub const IID_WIN_CTRL_MGR: u32 = 583199519;
/// IID of `WinSpyHotKeyFilter` / `WinSpyMessageFilter` (WinMessageFilter).
pub const IID_WIN_MESSAGE_FILTER: u32 = 0xC6AE7085; // printed -961646459
/// IID answered by WinProcSpy / WinProcShowProperties / WinProcSpyMessages.
pub const IID_WIN_PROC: u32 = 585653646; // 0x22E85D8E
/// ID of the spy's frame window (looked up and destroyed before a new one is made).
pub const SPY_WINDOW_ID: u32 = 0x89668381; // printed -1989770367
/// Window property the spy sets (`VariantValue(true)`) on its own windows so the
/// tree walk skips them.
pub const SPY_OWN_WINDOW_PROPERTY: u32 = 1768569599;
/// CLSID / IID used to create the WinGen frame for the spy.
pub const CLSID_WIN_GEN: u32 = 0x88963E39; // printed -2003419591
pub const IID_WIN_GEN: u32 = 1401345302;
/// Window flags set on the spy frame: 32768 and 4096, each set to 1.
pub const SPY_FRAME_FLAGS: [u32; 2] = [32768, 4096];
/// Message type and sub-type of a key-down that the hot-key filter inspects.
pub const SPY_HOTKEY_MSG_TYPE: u32 = 26;
pub const SPY_HOTKEY_MSG_SUBTYPE: u32 = 5;
/// Key condition: `(key | 0x10) == 19` with modifier bit 0 set.
pub const SPY_HOTKEY_CODE: u32 = 19;
/// Object sizes.
pub const SPY_HOTKEY_FILTER_SIZE: usize = 24;
pub const SPY_PROC_SIZE: usize = 184;
/// Finder outline colour and thickness (`RGB(0,128,255)`, 2 px).
pub const SPY_FINDER_RGB: (u8, u8, u8) = (0, 128, 255);
pub const SPY_FINDER_OUTLINE: i32 = 2;
/// Message the finder sends to the window manager on mouse-up.
pub const SPY_FINDER_DONE_MSG: u32 = 15;
