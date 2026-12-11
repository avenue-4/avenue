//! COM / service / interface IDs of the script layer, copied from the
//! original `Lua5`, `Script`, `UIScript` and `LuaScriptServer` sources
//!. Signed decimal literals in the original are written here as
//! `u32` with the original decimal in the comment.

// --- COM directors -------------------------------------------------------
/// ScriptCOMDirector (`-97617726`).
pub const SCRIPT_COM_DIRECTOR: u32 = 0xFA2E_78C2;
/// UIScriptCOMDirector (`-1707779664`).
pub const UI_SCRIPT_COM_DIRECTOR: u32 = 0x9A35_59B0;
/// cSCLuaCOMDirector (the original game, `-904888437`).
pub const SCLUA_COM_DIRECTOR: u32 = 0xCA10_7F8B;

// --- Script ------------------------------------------------------------
/// ScriptTerp CLSID (`-1171359405`).
pub const CLSID_GZSCRIPT_TERP: u32 = 0xBA2E_7953;
/// ScriptVocab CLSID (`-1171359404`).
pub const CLSID_GZSCRIPT_VOCAB: u32 = 0xBA2E_7954;
/// ScriptTerp IID (`1512838512`).
pub const IID_IGZSCRIPT_TERP: u32 = 0x5A2C_1570;
/// ScriptVocab IID (`439082683`).
pub const IID_IGZSCRIPT_VOCAB: u32 = 0x1A2B_DEBB;
/// ScriptTarget (script begin/end/literal, `439082680`).
pub const IID_IGZSCRIPT_TARGET: u32 = 0x1A2B_DEB8;
/// Tag target (Begin/EndExecuteTag, `ApplyProperty`, `439082681`).
pub const IID_IGZSCRIPT_TAG_TARGET: u32 = 0x1A2B_DEB9;
/// Tag executor (`ExecuteTag`, `439082682`).
pub const IID_IGZSCRIPT_TAG_EXECUTOR: u32 = 0x1A2B_DEBA;

// --- UIScript ----------------------------------------------------------
/// UIScriptService CLSID (`-97164549`).
pub const CLSID_GZUISCRIPT_SERVICE: u32 = 0xFA35_62FB;
/// UIScriptService system-service ID (`1513451029`).
pub const SID_GZUISCRIPT_SERVICE: u32 = 0x5A35_6E15;
/// UIScriptService service priority.
pub const UI_SCRIPT_SERVICE_PRIORITY: i32 = -3_000_000;
/// UIScriptService IID (`-97164550`).
pub const IID_IGZUISCRIPT_SERVICE: u32 = 0xFA35_62FA;
/// Extra interface obtained from the service by querying for it (interface ID `2051688685`).
pub const IID_GZUISCRIPT_SERVICE_AUX: u32 = 0x7A4A_48ED;
/// ScriptableControlSet CLSID (`1513440661`).
pub const CLSID_GZSCRIPTABLE_CONTROL_SET: u32 = 0x5A35_4595;
/// ScriptableControlSet IID (`439705738`).
pub const IID_IGZSCRIPTABLE_CONTROL_SET: u32 = 0x1A35_608A;
/// Second interface of the control set (`4197802335`).
pub const IID_GZSCRIPTABLE_CONTROL_SET_AUX: u32 = 0xFA35_615F;
/// LegacyControl CLSID, also the token value of `LEGACY` (`-96140734`).
pub const CLSID_GZLEGACY_CONTROL: u32 = 0xFA45_0242;
/// ScriptableControl IID (`439705731`).
pub const IID_IGZSCRIPTABLE_CONTROL: u32 = 0x1A35_6083;
/// "control window access" IID (`-1706743861`).
pub const IID_SCRIPTABLE_CONTROL_WIN_ACCESS: u32 = 0x9A45_27CB;
/// Control render / hit-test IID (`1513447769`).
pub const IID_SCRIPTABLE_CONTROL_RENDER: u32 = 0x5A35_6159;
/// WinCustom CLSID (`1200430703`).
pub const CLSID_GZWIN_CUSTOM: u32 = 0x478D_1E6F;
/// WinCustomInterface IID (`1737301636`).
pub const IID_IGZWIN_CUSTOM: u32 = 0x678D_1E84;
/// WinInterface IID used to instantiate controls (`582615329`).
pub const IID_IGZWIN: u32 = 0x22BA_0121;
/// `WinGenInterface` IID, QI target of `DoExceptions` (`1401345302`).
pub const IID_IGZWINGEN: u32 = 0x5386_D516;
/// `SC3WinGen` / `WinGen` CLSID (`1132909846`).
pub const CLSID_SC3WINGEN: u32 = 0x4386_D516;
/// WinMgrInterface SID (`-1541979042`) / IID (`1444`).
pub const SID_GZWIN_MGR: u32 = 0xA417_445E;
pub const IID_IGZWIN_MGR: u32 = 0x5A4;

/// Window property set by `SetParameters`: the control CLSID (`-396432418`).
pub const WINPROP_CLSID: u32 = 0xE85E_EBDE;
/// Window property set by `SetParameters`: the control IID (`148300898`).
pub const WINPROP_IID: u32 = 0x08D6_E462;
/// Window property: captionres key `{LText, group, instance}` (`187791130`).
pub const WINPROP_CAPTION_RES_KEY: u32 = 0x0B31_771A;
/// Window property: captionres `{group, instance}` (always set, `986343686`).
pub const WINPROP_CAPTION_RES: u32 = 0x3ACA_6906;
/// Window property: the eight `comments*` strings (`-1161140103`).
pub const WINPROP_COMMENTS: u32 = 0xBACA_6879;

/// `LText` resource type (`539399691`).
pub const TYPE_LTEXT: u32 = 0x2026_960B;
/// PNG resource type (`-2056397908`).
pub const TYPE_PNG: u32 = 0x856D_DBAC;

// --- Lua -----------------------------------------------------------------
/// Lua5Interface IID (`1797788070`).
pub const IID_IGZLUA5: u32 = 0x6B28_11A6;
/// Lua5Thread IID (`-349695759`).
pub const IID_IGZLUA5_THREAD: u32 = 0xEB28_10F1;
/// Default Lua thread class (Lua5Thread, `724046071`).
pub const CLSID_GZLUA5_THREAD: u32 = 0x2B28_10F7;
/// cSCLua CLSIDs (`1260917162`, `-367999838`).
pub const CLSID_SCLUA: u32 = 0x4B28_11AA;
pub const CLSID_SCLUA_ALT: u32 = 0xEA10_C4A2;
/// Lua5CommandGenerator CLSID (`735133620`).
pub const CLSID_GZLUA5_COMMAND_GENERATOR: u32 = 0x2BD1_3FB4;
/// CommandGeneratorInterface IID (`193996063`).
pub const IID_IGZCOMMAND_GENERATOR: u32 = 0x0B90_251F;
/// Lua5CommandGenerator own IID (`735134943`).
pub const IID_GZLUA5_COMMAND_GENERATOR: u32 = 0x2BD1_44DF;
/// CommandServerInterface SID (`-342869454`) / IID (`-879745734`).
pub const SID_GZCOMMAND_SERVER: u32 = 0xEB90_3A32;
pub const IID_IGZCOMMAND_SERVER: u32 = 0xCB90_253A;
/// Status parameter ID inside a CommandParameterSet (`731487531`).
pub const COMMAND_STATUS_PARAMETER_ID: u32 = 0x2B99_9D2B;

/// LuaScriptServer SID (`1271988531`) / IID (`1271988521`) / priority.
pub const SID_GZLUA_SCRIPT_SERVER: u32 = 0x4BD1_0133;
pub const IID_IGZLUA_SCRIPT_SERVER: u32 = 0x4BD1_0129;
pub const LUA_SCRIPT_SERVER_PRIORITY: i32 = -999_999;
/// Messages posted by the script server.
pub const MSG_LUA_SCRIPT_STARTED: u32 = 0x6BA9_90D8; // 1806274776
pub const MSG_LUA_SCRIPT_ENDED: u32 = 0xCBA9_90D3; // -878079789
pub const MSG_LUA_SCRIPT_PAUSED: u32 = 0xEBAA_F9BE; // -341116482

/// Registry key (a number) holding the Lua4 tag -> metatable map.
pub const LUA4_TAG_MAP_KEY: f64 = 1_262_289_877.0;
/// Numeric key inside each tag metatable holding its tag number.
pub const LUA4_TAG_NUMBER_KEY: f64 = 187_693_250.0;

// --- Persist -------------------------------------------------------------
/// `PersistResourceManager` SID (`90935406`) / IID (`1701547772`).
pub const SID_PERSIST_RESOURCE_MANAGER: u32 = 0x056B_906E;
pub const IID_PERSIST_RESOURCE_MANAGER: u32 = 0x656B_8EFC;
/// Message server 2 SID (`83526747`) / IID (`1696765127`).
pub const SID_GZMESSAGE_SERVER2: u32 = 0x04FA_845B;
pub const IID_IGZMESSAGE_SERVER2: u32 = 0x6522_94C7;

#[cfg(test)]
mod tests;
