//! COM identifiers of the `Window` module, copied from the original sources
//!. The original passes them as signed `int`; they
//! are kept here as the same 32-bit patterns in `u32`, with the signed value
//! the original prints in the doc comment so they can be grepped back.
//!
//! Every value names the function it was read from. Values that belong to a
//! single control live next to that control (`controls::*`); this module holds
//! the ones the core and more than one control use.

// const initialiser: `as` is the only conversion available in a const context
#[allow(clippy::cast_sign_loss)]
const fn s(v: i32) -> u32 {
    v as u32
}

// ---------------------------------------------------------------------------
// COM directors (GetDirectorID)
// ---------------------------------------------------------------------------

/// Director ID of the `Window` COM director.
pub const DIRECTOR_GZWIN: u32 = s(-1541979951);
/// Director ID of the platform child director, registered with `AddDirector` during director construction.
pub const DIRECTOR_GZWIN_PLATFORM: u32 = 68632762;

// Class IDs, listed in the order they are registered during director construction.

/// AddCls(-1027413233, `CreateWinCtrlMgr`)
pub const CLSID_GZWIN_CTRL_MGR: u32 = s(-1027413233);
/// AddCls(-1408731944, `CreateWinDragAndDropManager`)
pub const CLSID_GZWIN_DRAG_AND_DROP_MANAGER: u32 = s(-1408731944);
pub const CLSID_GZWIN_TOOLTIP_MGR: u32 = 583012558;
pub const CLSID_GZWIN_GEN: u32 = 1132909846;
/// AddCls(-1028675730, `CreateWinFlatRect`)
pub const CLSID_GZWIN_FLAT_RECT: u32 = s(-1028675730);
/// AddCls(1426, `CreateWinText`)
pub const CLSID_GZWIN_TEXT: u32 = 1426;
/// AddCls(588913752, `CreateWinTextEdit`) → new WinTextEdit(4607)
pub const CLSID_GZWIN_TEXT_EDIT: u32 = 588913752;
/// AddCls(1427, `CreateWinMsgBox`)
pub const CLSID_GZWIN_MSG_BOX: u32 = 1427;
/// AddCls(1432, `CreateWinListBox`) → new WinListBox(0)
pub const CLSID_GZWIN_LIST_BOX: u32 = 1432;
/// AddCls(1435, `CreateWinCombo`) → new WinCombo(1)
pub const CLSID_GZWIN_COMBO: u32 = 1435;
/// AddCls(447032996, `CreateWinFileBrowser`)
pub const CLSID_GZWIN_FILE_BROWSER: u32 = 447032996;
/// AddCls(988330721, `CreateWinTreeView`)
pub const CLSID_GZWIN_TREE_VIEW: u32 = 988330721;
/// AddCls(-2033480920, `CreateWinPieMenu`)
pub const CLSID_GZWIN_PIE_MENU: u32 = s(-2033480920);
pub const CLSID_GZWIN_BTN: u32 = 585956423;
/// AddCls(-2097256252, `CreateWinBMP`)
pub const CLSID_GZWIN_BMP: u32 = s(-2097256252);
pub const CLSID_GZWIN_SLIDER: u32 = 556945928;
pub const CLSID_GZWIN_SCROLLBAR: u32 = 1630689838;
pub const CLSID_GZWIN_SCROLLBAR2: u32 = 1262672477;
pub const CLSID_GZWIN_LINE_INPUT: u32 = 557014106;
pub const CLSID_GZWIN_OPT_GRP: u32 = s(-1590465343);
pub const CLSID_GZWIN_SPINNER: u32 = 1630331076;
pub const CLSID_GZWIN_OUTLINE: u32 = 1124328886;
/// AddCls(-483456207, `CreateWinTextTicker`)
pub const CLSID_GZWIN_TEXT_TICKER: u32 = s(-483456207);
/// AddCls(126779477, `CreateWinFolders`)
pub const CLSID_GZWIN_FOLDERS: u32 = 126779477;
/// AddCls(-626607681, `CreateWinGrid`) → new WinGrid(105471)
pub const CLSID_GZWIN_GRID: u32 = s(-626607681);
/// AddCls(-491126546, `CreateWin`) → new `Window()`
pub const CLSID_GZWIN: u32 = s(-491126546);
/// AddCls(717508973, `CreateWinIMEProxy`)
pub const CLSID_GZWIN_IME_PROXY: u32 = 717508973;
/// AddCls(717508976, `CreateWinIMEComposition`)
pub const CLSID_GZWIN_IME_COMPOSITION: u32 = 717508976;
/// AddCls(717508979, `CreateWinIMECandidateList`)
pub const CLSID_GZWIN_IME_CANDIDATE_LIST: u32 = 717508979;
/// AddCls(1122592702, `CreateWinKeyAccelerator`) → new `WinKeyAccelerator()`
pub const CLSID_GZWIN_KEY_ACCELERATOR: u32 = 1122592702;

/// Win32COMDirector ctor: AddCls(-2078849976, `CreateWinMgr`) → new `WinMgrW32()`
pub const CLSID_GZWIN_MGR: u32 = s(-2078849976);

/// Every CLSID WinCOMDirector registers itself, in registration order.
pub const DIRECTOR_CLSIDS: [u32; 30] = [
    CLSID_GZWIN_CTRL_MGR,
    CLSID_GZWIN_DRAG_AND_DROP_MANAGER,
    CLSID_GZWIN_TOOLTIP_MGR,
    CLSID_GZWIN_GEN,
    CLSID_GZWIN_FLAT_RECT,
    CLSID_GZWIN_TEXT,
    CLSID_GZWIN_TEXT_EDIT,
    CLSID_GZWIN_MSG_BOX,
    CLSID_GZWIN_LIST_BOX,
    CLSID_GZWIN_COMBO,
    CLSID_GZWIN_FILE_BROWSER,
    CLSID_GZWIN_TREE_VIEW,
    CLSID_GZWIN_PIE_MENU,
    CLSID_GZWIN_BTN,
    CLSID_GZWIN_BMP,
    CLSID_GZWIN_SLIDER,
    CLSID_GZWIN_SCROLLBAR,
    CLSID_GZWIN_SCROLLBAR2,
    CLSID_GZWIN_LINE_INPUT,
    CLSID_GZWIN_OPT_GRP,
    CLSID_GZWIN_SPINNER,
    CLSID_GZWIN_OUTLINE,
    CLSID_GZWIN_TEXT_TICKER,
    CLSID_GZWIN_FOLDERS,
    CLSID_GZWIN_GRID,
    CLSID_GZWIN,
    CLSID_GZWIN_IME_PROXY,
    CLSID_GZWIN_IME_COMPOSITION,
    CLSID_GZWIN_IME_CANDIDATE_LIST,
    CLSID_GZWIN_KEY_ACCELERATOR,
];

// ---------------------------------------------------------------------------
// Interface IDs
// ---------------------------------------------------------------------------

/// Object
pub const IID_IGZUNKNOWN: u32 = 1;
/// Interface IDs the window answers to in its query-interface handling: this base ID, 1, and 582615329.
pub const IID_GZWIN_BASE: u32 = s(-376754345);
/// WinInterface (0x22BA0121): the IID every `CreateWindowFromScript` and
/// GetChildAs/EnumChildren call uses.
pub const IID_IGZWIN: u32 = 582615329;
/// SystemServiceInterface: what director `OnStart` asks `GetClassObject` for.
pub const IID_IGZSYSTEMSERVICE: u32 = 679458455;
/// Query-interface ID that the window manager answers with the window manager interface.
pub const IID_IGZWINMGR: u32 = 1444;
/// WinCtrlMgrInterface (`WCM()`: SysServPtr<WinCtrlMgrInterface, 583199519, …>)
pub const IID_IGZWINCTRLMGR: u32 = 583199519;
/// Interface ID for the window procedure interface. Window procedures answer queries for this ID with the same value.
pub const IID_IGZWINPROC: u32 = 585653646;
/// WinMsgBoxInterface: `MsgBox` asks GetClassObject(1427, 1404)
pub const IID_IGZWINMSGBOX: u32 = 1404;
/// Interface ID for the button interface, also used when setting a button's toggle state.
pub const IID_IGZWINBTN: u32 = 34832;
/// WinTextInterface
pub const IID_IGZWINTEXT: u32 = 556588063;
/// WinTextEditInterface
pub const IID_IGZWINTEXTEDIT: u32 = 588913751;
/// WinListBoxInterface
pub const IID_IGZWINLISTBOX: u32 = 1093805099;
/// WinComboInterface
pub const IID_IGZWINCOMBO: u32 = 1093461142;
/// WinScrollbarInterface
pub const IID_IGZWINSCROLLBAR: u32 = 1630689837;
/// WinScrollbar2Interface
pub const IID_IGZWINSCROLLBAR2: u32 = 1262672467;
/// WinSliderInterface
pub const IID_IGZWINSLIDER: u32 = 556945927;
/// WinSpinnerInterface
pub const IID_IGZWINSPINNER: u32 = 1630331075;
/// WinLineInputInterface
pub const IID_IGZWINLINEINPUT: u32 = 557014105;
/// WinOptGrpInterface
pub const IID_IGZWINOPTGRP: u32 = s(-1590465344);
/// WinFlatRectInterface
pub const IID_IGZWINFLATRECT: u32 = s(-1028675729);
/// WinBMPInterface
pub const IID_IGZWINBMP: u32 = s(-1054021101);
/// WinGenInterface
pub const IID_IGZWINGEN: u32 = 1401345302;
/// WinGridInterface
pub const IID_IGZWINGRID: u32 = s(-626607682);
/// WinTreeViewInterface
pub const IID_IGZWINTREEVIEW: u32 = 988330706;
/// WinPieMenuInterface
pub const IID_IGZWINPIEMENU: u32 = 447564362;
/// WinTextTickerInterface
pub const IID_IGZWINTEXTTICKER: u32 = 53414716;
/// WinOutlineInterface
pub const IID_IGZWINOUTLINE: u32 = s(-486283858);
/// WinFileBrowserInterface
pub const IID_IGZWINFILEBROWSER: u32 = 983903844;
/// WinFoldersInterface
pub const IID_IGZWINFOLDERS: u32 = s(-1590472264);
/// WinFolderRowInterface
pub const IID_IGZWINFOLDERROW: u32 = s(-1590472285);
/// WinToolTipMgrInterface
pub const IID_IGZWINTOOLTIPMGR: u32 = 583012557;
/// WinToolTipInterface (the tip window)
pub const IID_IGZWINTOOLTIP: u32 = 583012559;
/// WinKeyAcceleratorInterface
pub const IID_IGZWINKEYACCELERATOR: u32 = s(-490622012);

// ---------------------------------------------------------------------------
// System services (SystemService ctor arguments) and the services Window
// consumes, as (service ID, interface IID) pairs.
// ---------------------------------------------------------------------------

/// WinMgrBase ctor: SystemService(-1541979042, 1250000, 5000001)
pub const SERVICE_GZWIN_MGR: u32 = s(-1541979042);
pub const PRIORITY_GZWIN_MGR: i32 = 1250000;
pub const TICK_PRIORITY_GZWIN_MGR: i32 = 5000001;
/// WinCtrlMgr: service ID == CLSID
pub const SERVICE_GZWIN_CTRL_MGR: u32 = s(-1027413233);
/// The control manager is registered as a system service with ID -1027413233 and tick priority 0. The two-argument service constructor sets the tick priority to the value passed in.
pub const PRIORITY_GZWIN_CTRL_MGR: i32 = 0;
pub const TICK_PRIORITY_GZWIN_CTRL_MGR: i32 = 0;

/// GraphicSystemInterface (`GS())`: service -1005190564, IID 7546940
pub const SERVICE_GRAPHIC_SYSTEM: u32 = s(-1005190564);
pub const IID_IGZGRAPHICSYSTEM: u32 = 7546940;
/// DrawSystemInterface: service -349264949, IID 1261347763
pub const SERVICE_DRAW_SYSTEM: u32 = s(-349264949);
pub const IID_IGZDRAWSYSTEM: u32 = 1261347763;
/// MessageServer (`MS())`: service 1678128007, IID -1056418014
pub const SERVICE_MESSAGE_SERVER: u32 = 1678128007;
pub const IID_IGZMESSAGESERVER: u32 = s(-1056418014);
/// SndMgrInterface (`SS()` in Window): service 452484091, IID 989354935
pub const SERVICE_SND_MGR: u32 = 452484091;
pub const IID_IGZSNDMGR: u32 = 989354935;
/// FontSysInterface: service 543635808, IID 6764896
pub const SERVICE_FONT_SYS: u32 = 543635808;
pub const IID_IGZFONTSYS: u32 = 6764896;
/// LanguageManagerInterface (`LM())`: service 1142837360, IID 5552085
pub const SERVICE_LANGUAGE_MGR: u32 = 1142837360;
pub const IID_IGZLANGUAGEMGR: u32 = 5552085;
/// The cursor manager `WinMgrBase::Init` asks COM for:
/// GetClassObject(1129512691, -1555281526), else `new CursorManager`.
pub const CLSID_CURSOR_MANAGER: u32 = 1129512691;
pub const IID_IGZCURSORMANAGER: u32 = s(-1555281526);
/// The framework service, looked up when setting the cursor position.
pub const SERVICE_FRAMEWORK: u32 = 602566817;

/// The interface lookup on a buffer for the draw-context provider
/// (the draw-context buffer base; the get, lock and unlock context calls).
pub const IID_DRAW_CONTEXT_BUFFER: u32 = s(-1422914773);
/// Interface ID for the buffer's shade/modulate interface, used by fade handling and presenting. It provides `SetShadeColor(r, g, b, a)` and `GetShadeColor`.
pub const IID_BUFFER_SHADE: u32 = s(-2032719017);

// ---------------------------------------------------------------------------
// Message-server messages (MessageServer, MS())
// ---------------------------------------------------------------------------

/// Message sent before the modal loop runs. It carries the message ID, the window's ID, the window itself, and the modal nesting count.
pub const MSG_BEGIN_MODAL: u32 = 1656388418;
/// Message sent once the modal loop has finished.
pub const MSG_END_MODAL: u32 = 1656388419;

// Window parameter keys, used when setting and getting window parameters.

/// `set_fade_state`: target alpha (VariantValue Uint8)
pub const PARAM_FADE_ALPHA: u32 = s(-420898565);
/// `set_fade_state`: start time in ms, `clock() * 1000 / 1_000_000` (Uint32)
pub const PARAM_FADE_START: u32 = s(-420898564);
/// `set_fade_state`: duration in ms (Sint32); `fade_advance` zeroes it at the end
pub const PARAM_FADE_DURATION: u32 = s(-420898563);
/// FadeTmpWin ctor sets it (empty variant); PrivateBuffer(false) checks it
/// to avoid spawning a fade window for a fade window.
pub const PARAM_FADE_TMP_WIN: u32 = s(-420898562);

// ---------------------------------------------------------------------------
// Misc
// ---------------------------------------------------------------------------

/// The transparent colour for private buffers, read from the control manager with `DefaultColor(144064364)`. It is not one of the 22 defaults set during control manager initialisation.
pub const SYSTEM_COLOR_PRIVATE_BUFFER_TRANSPARENT: u32 = 144064364;

/// Returned by `DoModalWin` when it cannot run (0x80000000).
pub const MODAL_FAILED: u32 = 0x8000_0000;
