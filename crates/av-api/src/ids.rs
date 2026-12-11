//! Moved from `avenue::ids` (step 3a, the avenue split): the carved domain crates and the app share it.
//!
//! IDs shared by more than one module of the crate. Every value comes from
//! the binary (sc4skel tables, SysServPtr<I, IID, SID> template symbols) or
//! from a literal in the original, cited per constant. A module keeps the IDs
//! only it uses in its own file.

use crate::msg::{self, MessageId};
// Interface ID for ApplicationInterface, stored at offset 0x18 of the application object. It is also the service ID under which the ApplicationInterface service pointer is registered.

/// Interface ID for ApplicationInterface, stored at offset 0x18 of the application object. It is also the service ID under which the ApplicationInterface service pointer is registered.
pub const IID_APP: u32 = 0x26ce01c0;
/// The application service ID and the `App` IID.
pub const SERVICE_ID_APP: u32 = 0x66;
pub const SERVICE_PRIORITY_APP: i32 = -2_000_000;
pub const IID_IGZAPP: u32 = 0x66;
/// QI cases that return `this` (0xca263481 primary, 0xe98b2f57 MessageTarget).
pub const IID_APP_PRIMARY: u32 = 0xca263481;
pub const IID_IGZMESSAGETARGET: u32 = 0xe98b2f57;
pub const IID_IGZWINMESSAGEFILTER: u32 = 0xc6ae7085;
/// The message target 2 interface ID.
pub const IID_IGZMESSAGETARGET2: u32 = 0x452294aa;
/// Interface ID for SystemServiceInterface.
pub const IID_IGZSYSTEMSERVICE: u32 = 0x287fb697;
pub const IID_IGZUNKNOWN: u32 = 1;

// ---- services: (SID, IID) pairs of GetFramework()->GetSystemService ----

/// SysServPtr<MessageServer2Interface, 1696765127, 83526747>.
pub const SID_MESSAGE_SERVER2: u32 = 0x04fa845b;
pub const IID_IGZMESSAGESERVER2: u32 = 0x652294c7;
/// SysServPtr<MessageServer, 3238549282, 1678128007> (`SL::OnAppInit1`).
pub const SID_MESSAGE_SERVER: u32 = 0x64063387;
pub const IID_IGZMESSAGESERVER: u32 = 0xc1085722;
/// SysServPtr<PersistResourceManagerInterface, 1701547772, 90935406>.
pub const SID_RESOURCE_MANAGER: u32 = 0x056b906e;
pub const IID_IGZPERSISTRESOURCEMANAGER: u32 = 0x656b8efc;
/// SysServPtr<GraphicSystemInterface, 7546940, 3289776732>; GraphicSystem2Interface by QI.
pub const SID_GRAPHIC_SYSTEM: u32 = 0xc416025c;
pub const IID_IGZGRAPHICSYSTEM: u32 = 0x0073283c;
pub const IID_IGZGRAPHICSYSTEM2: u32 = 0xc47b747c;
/// SysServPtr<CommandServerInterface, 3415221562, 3952097842> (`SL::OnAppInit1`).
pub const SID_COMMAND_SERVER: u32 = 0xeb903a32;
pub const IID_IGZCOMMANDSERVER: u32 = 0xcb90253a;
/// SysServPtr<RealtimeDebugDisplay, 1616159483, 2215944898>.
pub const SID_REALTIME_DEBUG_DISPLAY: u32 = 0x8414a2c2;
pub const IID_IGZREALTIMEDEBUGDISPLAY: u32 = 0x6054a2fb;
/// SysServPtr<SndSysInterface, 274757586, 600755104>.
pub const SID_SOUND_SYSTEM: u32 = 0x23cecba0;
pub const IID_IGZSNDSYS: u32 = 0x106077d2;
/// SysServPtr<TextureBindingFactoryInterface, 4206944793, 448848154>.
pub const SID_TEXTURE_BINDING_FACTORY: u32 = 0x1ac0e11a;
pub const IID_IS3DTEXTUREBINDINGFACTORY: u32 = 0xfac0e219;
/// SysServPtr<UIScriptService, 4197802746, 1513451029>.
pub const SID_UI_SCRIPT_SERVICE: u32 = 0x5a356e15;
pub const IID_IGZUISCRIPTSERVICE: u32 = 0xfa3562fa;
/// Service pointer for `Registry`, identified by CLSID 2721538364 and IID 621243294. Used during resource setup.
pub const SID_REGISTRY: u32 = 0x25076b9e;
pub const IID_IGZREGISTRY: u32 = 0xa237613c;
/// SysServPtr<FontSysInterface, 6764896, 543635808>.
pub const SID_FONT_SYSTEM: u32 = 0x20673960;
pub const IID_IGZFONTSYS: u32 = 0x00673960;

// The 22 system services are fetched through `COM()->GetClassObject(CLSID, IID)` in this order, with a plain `new` fallback where one exists. Values are the literal CLSID and IID constants.

pub const CLSID_GZALLOCATORSERVICE: u32 = 0xa9a1db23;
pub const IID_IGZALLOCATORSERVICE: u32 = 0x3ae4beaa;
pub const CLSID_GZFILESYSTEM: u32 = 0x2073215d;
pub const IID_IGZFILESYSTEM: u32 = 0xe0203660;
pub const CLSID_GZMESSAGESERVER: u32 = 0x04063236;
pub const CLSID_GZMESSAGESERVER2: u32 = 0x252294e9;
pub const CLSID_GZCOMMANDSERVER: u32 = 0x8b985476;
pub const CLSID_GAMEDATAREGISTRY: u32 = 0x8898ed08;
pub const IID_GAMEDATAREGISTRY: u32 = 0xe898ed03;
pub const CLSID_GZLUASCRIPTSERVER: u32 = 0xcbd101a9;
pub const IID_IGZLUASCRIPTSERVER: u32 = 0x4bd10129;
pub const CLSID_RZLANGUAGEMANAGER: u32 = 0xa3024279;
pub const IID_IGZLANGUAGEMANAGER: u32 = 0x0054b7d5;
pub const CLSID_GRAPHIC_SYSTEM: u32 = 0xa499932c;
pub const CLSID_CANVAS: u32 = 0x445fabbb;
pub const IID_IGZCANVAS: u32 = 0x66b217a1;
pub const CLSID_GZFONTSYS: u32 = 0x20673960;
pub const CLSID_GZWINMGR: u32 = 0x84174448;
pub const IID_IGZWINMGR: u32 = 0x000005a4;
pub const CLSID_GZWINCTRLMGR: u32 = 0xc2c2eb0f;
pub const IID_IGZWINCTRLMGR: u32 = 0x22c2eb1f;
pub const CLSID_GZCLIPBOARDMANAGER: u32 = 0xc7ec0014;
pub const IID_IGZCLIPBOARDMANAGER: u32 = 0x07ec0010;
pub const CLSID_GZWINIMESERVER: u32 = 0x2ac4516b;
pub const IID_IGZWINIMESERVER: u32 = 0x2ac44ae7;
pub const CLSID_GZWINIMEPROXY: u32 = 0x2ac4516d;
pub const IID_IGZWINIMEPROXY: u32 = 0x2ac44ae9;
pub const CLSID_GZPERSISTRESOURCEMANAGER: u32 = 0x656b8f27;
pub const CLSID_S3DTEXTUREBINDINGFACTORY: u32 = 0x9ac0e23c;
pub const CLSID_S3DMATERIALMANAGER: u32 = 0x9ac0e23d;
pub const IID_IS3DMATERIALMANAGER: u32 = 0xfac0e21a;
pub const CLSID_GZWWWSYSTEM: u32 = 0x849b190a;
pub const IID_IGZWWWSYSTEM: u32 = 0x449b1912;

// Objects fetched from COM during application initialisation.
// The config rule manager, obtained via `GetClassObject(169706117, 169706116)` and stored on the
// application object.

/// The config rule manager (GetClassObject(169706117, 169706116) into the application object).
pub const CLSID_CONFIGRULEMANAGER: u32 = 0x0a1d8285;
pub const IID_CONFIGRULEMANAGER: u32 = 0x0a1d8284;
/// The `Image` factory.
pub const CLSID_GZGIMEXFACTORY: u32 = 0xa2ffb5d3;
pub const IID_IGZGIMEXFACTORY: u32 = 0x02ffbb60;
/// The string detokenizer (fallback: the default string detokenizer).
pub const CLSID_SCSTRINGDETOKENIZER: u32 = 0xaa2c8c2a;
pub const IID_ISCSTRINGDETOKENIZER: u32 = 0x8a2c3240;
/// Lua interpreter (CLSID == IID in the call).
pub const CLSID_SCLUA_INTERPRETER: u32 = 0xea10c4a2;
/// The window location saver.
pub const CLSID_SLWINLOCATIONSAVER: u32 = 0xaa601692;
pub const IID_ISLWINLOCATIONSAVER: u32 = 0xaa6016b1;

// ---- app messages ----

/// Message server 1: `RequestQuit` is handled by the app's message handler and registered for notification during init.
pub const MSG_APP_QUIT: u32 = <msg::Ms1Notification as MessageId>::ID;
/// StandardMessage posted (`MessageSend`) in Init before the subscriptions.
pub const MSG_APP_PRE_FRONTEND: u32 = <msg::AppInitBegin as MessageId>::ID;
/// PostAppMessage(0x28e9397b, false) at the end of Init.
pub const MSG_APP_FRONTEND_READY: u32 = <msg::AppInitDone as MessageId>::ID;
/// The nine message-server-2 types the app subscribes to during init, in this order.
pub const APP_MS2_NOTIFICATIONS: [u32; 9] = [
    <msg::TypeMouse as MessageId>::ID,
    <msg::TypeKey as MessageId>::ID,
    <msg::AppIdle as MessageId>::ID,
    <msg::Msg49a780b2 as MessageId>::ID,
    <msg::ObliterateEnd as MessageId>::ID,
    <msg::RegionScreenInit as MessageId>::ID,
    <msg::RegionScreenShutdown as MessageId>::ID,
    <msg::CityInitC as MessageId>::ID,
    <msg::CityPreShutdown as MessageId>::ID,
];
/// When the splash screen's transition timer fires, it posts a general message to the target at offset 0x150.
pub const MSG_SPLASH_DONE: u32 = <msg::SplashDone as MessageId>::ID;
/// cWinApp: MS2 notification + `ProcessCommand` id that opens the cheat dialog.
pub const MSG_CHEAT_CODE_DIALOG: u32 = <msg::CheatEntry as MessageId>::ID;

// ---- UI resources ----

/// UI layout resources: `TypeID` 0, group 0x96a006b0 (`CreateWindowFromScript` keys).
pub const UI_LAYOUT_TYPE: u32 = 0;
pub const UI_LAYOUT_GROUP: u32 = 0x96a006b0;
/// Images (PNG, GimexFactory) `TypeID`.
pub const TYPE_PNG: u32 = 0x856ddbac;
/// `LText` (localized strings) `TypeID`.
pub const TYPE_LTEXT: u32 = 0x2026960b;
/// cWinApp window ID (`SetID` in `cWinApp::Init`).
pub const WIN_ID_WINAPP: u32 = 0x6104489a;
