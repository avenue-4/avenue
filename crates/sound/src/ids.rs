//! COM identifiers, service IDs and resource types of the Sound module.
//! Most are signed 32-bit values; they are stored as the same bit patterns in `u32`.

// ---------------------------------------------------------------------------
// COM directors (GetDirectorID)
// ---------------------------------------------------------------------------

/// Director ID of the sound COM director.
pub const DIRECTOR_GZSOUND: u32 = (-372005877i32).cast_unsigned();
/// `SndSysMacCOMDirector::GetDirectorID` → -372006890
pub const DIRECTOR_GZSNDSYSMAC: u32 = (-372006890i32).cast_unsigned();
/// `cHitManCOMDirector::GetDirectorID` → -1691534033
pub const DIRECTOR_HITMAN: u32 = (-1691534033i32).cast_unsigned();
/// `cFreshnessCOMDirector::GetDirectorID` → -44826857
pub const DIRECTOR_FRESHNESS: u32 = (-44826857i32).cast_unsigned();

// ---------------------------------------------------------------------------
// Class IDs (AddCls in the directors)
// ---------------------------------------------------------------------------

/// Class ID for the sound system object, registered with the sound COM director.
pub const CLSID_GZSNDSYS: u32 = (-467867139i32).cast_unsigned();
/// Class ID for the sound manager object, registered with the sound COM director.
pub const CLSID_GZSNDMGR: u32 = 2063096728;
/// Class ID for the segment data source creator, registered with the sound COM director.
pub const CLSID_GZSNDSEGMENTDATASOURCECREATOR: u32 = (-601918506i32).cast_unsigned();
/// Class ID for the property cache object, registered with the sound COM director.
pub const CLSID_GZSNDPROPERTYCACHE: u32 = (-1655936107i32).cast_unsigned();
/// Class ID for the default event handler, registered with the sound COM director.
pub const CLSID_GZSNDDEFAULTEVENTHANDLER: u32 = 2110035404;
/// Class ID for the instance cache object, registered with the sound COM director.
pub const CLSID_GZSNDINSTANCECACHE: u32 = (-1107946572i32).cast_unsigned();

/// Class ID for the base sound object, registered with the Mac sound COM director.
/// It is also the default 2D data-source player class ID.
pub const CLSID_GZSND: u32 = (-34767055i32).cast_unsigned();
/// Class ID for the 3D sound object, registered with the Mac sound COM director.
pub const CLSID_GZSND3D: u32 = (-34767052i32).cast_unsigned();
/// Class ID for the Mac sound system object, registered with the Mac sound COM director.
pub const CLSID_GZSNDSYSMAC: u32 = (-372079595i32).cast_unsigned();

/// cHitManCOMDirector: AddCls(2065422739, `CreatecHitMan`)
pub const CLSID_HITMAN: u32 = 2065422739;
/// cHitManCOMDirector: AddCls(1003087584, `CreatecHitDebugInfo`)
pub const CLSID_HITDEBUGINFO: u32 = 1003087584;
/// cHitManCOMDirector: AddCls(1536446520, `CreatecHitResourceFactory`) (0x5b945038)
pub const CLSID_HITRESOURCEFACTORY: u32 = 1536446520;
/// cHitManCOMDirector: AddCls(-599401295, `CreatecHitSegmentTrackCreator`) (0xdc45dcb1)
pub const CLSID_HITSEGMENTTRACKCREATOR: u32 = (-599401295i32).cast_unsigned();
/// cHitManCOMDirector: AddCls(724482153, `CreatecHitSegmentDataSourceChannelCreator`)
pub const CLSID_HITSEGMENTDATASOURCECHANNELCREATOR: u32 = 724482153;
/// cHitManCOMDirector: AddCls(-1546807601, `CreatecHitTrackPlayer`) (0xa3cd96cf,
/// also the resource type of track players)
pub const CLSID_HITTRACKPLAYER: u32 = (-1546807601i32).cast_unsigned();
/// cHitManCOMDirector: AddCls(991864254, `CreatecHitChannel`)
pub const CLSID_HITCHANNEL: u32 = 991864254;
/// cHitManCOMDirector: AddCls(1031810407, `cHitIniFile::Create`)
pub const CLSID_HITINIFILE: u32 = 1031810407;
/// cHitManCOMDirector: AddCls(-1415549196, `cPropertySetUint32XmlReader::Create`)
pub const CLSID_PROPERTYSETUINT32XMLREADER: u32 = (-1415549196i32).cast_unsigned();
/// cHitManCOMDirector: AddCls(2065354701, `CreatecHitList`) (0x7b1acfcd, also
/// the resource type of hit lists)
pub const CLSID_HITLIST: u32 = 2065354701;

/// cFreshnessCOMDirector: AddCls(1008530846, `cFreshPlayer::Create`)
pub const CLSID_FRESHPLAYER: u32 = 1008530846;
/// cFreshnessCOMDirector: AddCls(1545401763, `cFreshScore::Create`)
pub const CLSID_FRESHSCORE: u32 = 1545401763;
/// cFreshnessCOMDirector: AddCls(-1109757219, `cFreshDimensionPlayer::Create`)
pub const CLSID_FRESHDIMENSIONPLAYER: u32 = (-1109757219i32).cast_unsigned();
/// cFreshnessCOMDirector: AddCls(2111425010, `cFreshCell::Create`)
pub const CLSID_FRESHCELL: u32 = 2111425010;
/// cFreshnessCOMDirector: AddCls(-1109796955, `cFreshCellPlayer::Create`)
pub const CLSID_FRESHCELLPLAYER: u32 = (-1109796955i32).cast_unsigned();

// ---------------------------------------------------------------------------
// Interface IDs (the interface lookup switch cases)
// ---------------------------------------------------------------------------

/// Object, accepted by most objects.
pub const IID_IGZUNKNOWN: u32 = 1;
/// SystemServiceInterface (what the directors ask for before handing an object
/// to the framework).
pub const IID_IGZSYSTEMSERVICE: u32 = 679458455;
/// SndSysInterface (SysServPtr<SndSysInterface, 274757586, 600755104>)
pub const IID_IGZSNDSYS: u32 = 274757586;
/// SndMgrInterface (SysServPtr<SndMgrInterface, 989354935, 452484091>)
pub const IID_IGZSNDMGR: u32 = 989354935;
/// Interface ID of the base sound interface.
pub const IID_IGZSND: u32 = 543193042;
/// Interface ID of the 3D sound interface.
pub const IID_IGZSND3D: u32 = 811628498;
/// Interface ID of the data source holder interface.
pub const IID_IGZSNDDATASOURCEHOLDER: u32 = 164627154;
/// Interface ID of the completion notification interface.
pub const IID_IGZSNDCOMPLETIONNOTIFICATION: u32 = 3922725530;
/// Interface ID of the data source interface.
pub const IID_IGZSNDDATASOURCE: u32 = 989692511;
/// SndUpdateTarget: `cFreshCellPlayer::Start` QI 1530196143 before
/// `RegisterTarget`(…, 250)
pub const IID_IGZSNDUPDATETARGET: u32 = 1530196143;
/// SndRegisterSet: `cFreshCellPlayer::Start` QI -44546969
pub const IID_IGZSNDREGISTERSET: u32 = (-44546969i32).cast_unsigned();
/// Interface ID of the sound creator interface, queried when a sound creator is registered with the manager.
pub const IID_IGZSOUNDCREATOR: u32 = 989431407;
/// SndDataSourceCreator: SndSegmentDataSourceCreator QI -1686802274
pub const IID_IGZSNDDATASOURCECREATOR: u32 = (-1686802274i32).cast_unsigned();
/// Interface ID of the event handler interface; the sound director uses this IID when it creates the default handler on start.
pub const IID_IGZSNDEVENTHANDLER: u32 = (-1152238670i32).cast_unsigned();
/// Interface ID of the standard event interface.
/// The sound system asks queued messages for it when handling them.
pub const IID_IGZSNDEVENTSTD: u32 = 1532115876;
/// Interface ID of the standard message interface, answered by the standard message implementation.
/// The default event handler asks events for it.
pub const IID_IGZMESSAGE2STANDARD: u32 = 1697216886;
/// Message2 (0xA52294B4): answered by StandardMessage.
pub const IID_IGZMESSAGE2: u32 = 0xA52294B4;
/// Interface ID of the renderer interface.
pub const IID_IGZSNDRENDERER: u32 = 3386007337;
/// Interface ID of the 3D listener interface.
pub const IID_IGZSND3DLISTENER: u32 = 1080063954;
/// Interface ID of the extended 3D listener interface.
pub const IID_IGZSND3DLISTENEREX: u32 = 1529931699;
/// Interface ID of the renderer effects interface.
pub const IID_IGZSNDEARENDEREREFFECTS: u32 = 2876891932;
/// Interface ID of the message target interface (version 2).
pub const IID_IGZMESSAGETARGET2: u32 = 1159894186;
/// Interface ID of the property cache interface.
pub const IID_IGZSNDPROPERTYCACHE: u32 = 1565289360;
/// Interface ID of the instance cache interface; the sound system requests this IID when it creates the cache during init.
pub const IID_IGZSNDINSTANCECACHE: u32 = 1039537057;
/// PropertySetT<u32> (cKeyStandardTraitsT<u32, 3954248925, 1806839612>):
/// `cHitSegmentTrackCreator::Create` asks the resource manager for -340718371
pub const IID_IGZPROPERTYSET_U32: u32 = (-340718371i32).cast_unsigned();
/// Interface ID of the input stream interface, queried on the record opened by a segment data source.
pub const IID_IGZISTREAM: u32 = (-982806776i32).cast_unsigned();
/// cIHitTrackPlayer: `cHitMan::CreateTrackPlayer(-1155800217`, …)
pub const IID_IHITTRACKPLAYER: u32 = (-1155800217i32).cast_unsigned();
/// cIHitMan (SysServPtr<cIHitMan, 3139164584, 455927409>)
pub const IID_IHITMAN: u32 = 3139164584;
/// cIHitDebugInfo (SysServPtr<cIHitDebugInfo, 2075790525, 4224306436>)
pub const IID_IHITDEBUGINFO: u32 = 2075790525;
/// cIHitList: `cHitTrackPlayer::DoCommand` (opcode 68) asks `HitMan` for -618999886
pub const IID_IHITLIST: u32 = (-618999886i32).cast_unsigned();
/// Interface ID of the radio interface.
pub const IID_IGZRADIO: u32 = (-531561888i32).cast_unsigned();
/// PersistResourceManagerInterface (SysServPtr<…, 1701547772, 90935406>)
pub const IID_IGZPERSISTRESOURCEMANAGER: u32 = 1701547772;

// ---------------------------------------------------------------------------
// System services (service ID, priority)
// ---------------------------------------------------------------------------

/// SndSys: SysServPtr<SndSysInterface, 274757586, 600755104>
pub const SERVICE_GZSNDSYS: u32 = 600755104;
pub const PRIORITY_GZSNDSYS: i32 = 500000;
/// SndMgrImpl: SysServPtr<SndMgrInterface, 989354935, 452484091>
pub const SERVICE_GZSNDMGR: u32 = 452484091;
pub const PRIORITY_GZSNDMGR: i32 = 499998;
/// cHitMan: SysServPtr<cIHitMan, 3139164584, 455927409>
pub const SERVICE_HITMAN: u32 = 455927409;
/// Service priority returned by the hit manager's override, 499999.
/// The constructor passes 499990 to the system-service base, but the framework calls the override, so 499999 is the effective value.
pub const PRIORITY_HITMAN: i32 = 499999;
/// cHitDebugInfo: SysServPtr<cIHitDebugInfo, 2075790525, 4224306436>
pub const SERVICE_HITDEBUGINFO: u32 = 4224306436;
/// Radio
pub const SERVICE_RADIO: u32 = 487043999;
pub const PRIORITY_RADIO: i32 = 499990;
/// Service ID of the Mac sound system service.
pub const SERVICE_GZSNDSYSMAC: u32 = (-372082923i32).cast_unsigned();
/// Service priority reported by the Mac sound system service.
pub const PRIORITY_GZSNDSYSMAC: i32 = 500000;
/// PersistResourceManagerInterface service ID
pub const SERVICE_PERSISTRESOURCEMANAGER: u32 = 90935406;
/// MessageServer2Interface service ID (SysServPtr<MessageServer2Interface, 1696765127, 83526747>)
pub const SERVICE_MESSAGESERVER2: u32 = 83526747;
/// FileSystem service ID
pub const SERVICE_FILESYSTEM: u32 = 544416093;
/// LanguageManagerInterface service ID
pub const SERVICE_LANGUAGEMANAGER: u32 = 1142837360;

// ---------------------------------------------------------------------------
// Resource types and keys
// ---------------------------------------------------------------------------

/// Sound sample records (XA / `UTalk` / WAV), also the `.hit` record and the
/// Freshness scores: SndSegmentDataSourceCreator probes {539399691, group, id}.
pub const TYPE_SOUND: u32 = 0x2026960B;
/// Track definitions (`cHitSegmentTrackCreator::Create` first key, 193823258).
pub const TYPE_TRACKDEF: u32 = 0x0B8D821A;
/// Track definitions, second key tried by `cHitSegmentTrackCreator::Create` (194951294).
pub const TYPE_TRACKDEF_2: u32 = 0x0B9EB87E;
/// Hit property sets (register sets): `cHitManCOMDirector::PreAppInit` -335617211.
pub const TYPE_HITPROPERTYSET: u32 = 0xEBFEE345;
/// `cHitManCOMDirector::PreAppInit` registers cHitResourceFactory for this
/// type too (-610644093), but `cHitResourceFactory::CreateInstance` has no
/// case for it (the second property-set type it creates is 0xEBFEE349), and
/// no shipped .dat holds a record of this type.
pub const TYPE_HITPROPERTYSET_2: u32 = 0xDB9A4F83;
/// Track player resource (`cHitManCOMDirector::PreAppInit` -1546807601).
pub const TYPE_HITTRACKPLAYER: u32 = 0xA3CD96CF;
/// Hit list resource (`cHitManCOMDirector::PreAppInit` 2065354701).
pub const TYPE_HITLIST: u32 = 0x7B1ACFCD;
/// Group of the `HitMan` default register sets (`cHitMan::Init`).
pub const GROUP_HITMAN_DEFAULTS: u32 = 0xFC45CAF7;
/// Global register set instance (`cHitMan::Init`).
pub const INSTANCE_HIT_GLOBAL_REGISTERS: u32 = 0x0BFD8404;
/// Track default property set instance (`cHitMan::Init`).
pub const INSTANCE_HIT_TRACK_DEFAULTS: u32 = 0xAB903A1B;
/// Channel default property set instance (`cHitMan::Init`; also written by
/// `cHitSegmentDataSourceChannelCreator::Create` as property -11757634).
pub const INSTANCE_HIT_CHANNEL_DEFAULTS: u32 = 0xCB954E2C;
/// Global instance of SndPropertyCache (`GetGlobalProperty` forwards to
/// GetInstanceProperty(-869264146, …)).
pub const INSTANCE_PROPERTYCACHE_GLOBAL: u32 = (-869264146i32).cast_unsigned();

/// Resource key of the sound configuration INI (cHitIniFile) in
/// `SimCity_1.dat`: {0x00000000, 0x8A5971C5, 0xEA8A1115}.
pub const KEY_SOUND_INI: (u32, u32, u32) = (0x0000_0000, 0x8A59_71C5, 0xEA8A_1115);

// ---------------------------------------------------------------------------
// Messages and sound events
// ---------------------------------------------------------------------------

/// Message type used to queue sound events on the sound system.
/// It is registered as a message target at init, and message handling accepts only this type.
pub const MSG_SNDSYS_EVENT: u32 = (-615303109i32).cast_unsigned();

/// Event code for play, one of the cases dispatched by the default event handler.
pub const EVENT_PLAY: u32 = 1;
pub const EVENT_STOP: u32 = 2;
pub const EVENT_NOP: u32 = 3;
pub const EVENT_KILL: u32 = 4;
