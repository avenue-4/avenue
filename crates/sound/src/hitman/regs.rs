//! Register (property) ids and the default tables of `HitMan`.
//! Registers are 32-bit property ids of the track/channel property sets.
//! Ids 0..79 are "legacy register" numbers mapped through the `LEGACY_REGISTER_IDS` table whenever the caller's id is `<= 255`, compared as unsigned so negative ids never qualify, and the table entry is not 0. Ids above 79 map to 0, so negative ids are never mapped.
//! The names are inferred from how each id is used; the values are fixed constants.

/// Legacy register id to property id lookup table, one entry per id in 0..=79.
pub const LEGACY_REGISTER_IDS: [i32; 80] = [
    -15459256, -7188301, -6371003, -15170114, -7865687, -9801802, -10029504, -2049349, -8403540, -423593, //
    -716639, -9216934, -11689356, 0, 0, 0, -11678451, -10545695, -5322491, -16446828, //
    -11281421, -7296312, -12662656, -16147022, -5020071, -5655259, -791054, -5333541, -3402385, -3497148, //
    -5589469, -5855724, -3388115, -11927082, -12150752, -2826307, -10289108, -9411050, -8496862, -13822222, //
    -12061051, -3028945, -16067182, 0, -14396416, 0, 0, -3742106, -5229763, -13616357, //
    0, -542497, -4967588, -2625971, -7483432, -9875189, -3392727, -7790934, -10879528, -13796143, //
    -16627970, -45447, -10919939, -12836512, -12301158, -4063135, -3237481, -3755155, -12517482, -11770272, //
    0, 0, 0, 0, -9223357, -2894949, -4345450, -6018735, -7930247, -16690958,
];

/// Default (property, value) pairs written into the track default property set {0x0B8D821A, 0xFC45CAF7, 0xAB903A1B} at initialisation.
/// All 54 entries are applied. Entries 45..53 are (0, 0), so property 0 is set to 0 nine times.
pub const TRACK_PROPERTY_DEFAULTS: [(i32, i32); 54] = [
    (-11757634, 0),
    (-14885014, -356090),
    (-10545695, 1226901227),
    (-5322491, 0),
    (-11678451, 0),
    (-16446828, 32),
    (-5229763, 0),
    (-9411050, 0),
    (-13616357, 0),
    (-3402385, 0),
    (-3392727, 4),
    (-7790934, 2110647597),
    (-5333541, 32),
    (-542497, 0),
    (-4967588, -1163022114),
    (-7296312, 1024),
    (-11281421, 1024),
    (-12836512, 0),
    (-2625971, 0),
    (-10879528, 0),
    (-13796143, 0),
    (-16627970, 0),
    (-7483432, 0),
    (-9875189, 0),
    (-12662656, 512),
    (-45447, 0),
    (-10919939, 0),
    (-12061051, -11281421),
    (-13822222, 0),
    (-3028945, 10),
    (-16067182, 0),
    (-3497148, 0),
    (-3402385, 0),
    (-5855724, 1000000),
    (-5589469, 1000000),
    (-3388115, 0),
    (-11927082, 0),
    (-12150752, 0),
    (-12301158, 0),
    (-4063135, 0),
    (-3237481, 0),
    (-3755155, 0),
    (-12517482, 0),
    (-11770272, 0),
    (-3742106, 0),
    (0, 0),
    (0, 0),
    (0, 0),
    (0, 0),
    (0, 0),
    (0, 0),
    (0, 0),
    (0, 0),
    (0, 0),
];

/// Default (property, value) pairs for the channel default property set {0xEBFEE345, 0xFC45CAF7, 0xCB954E2C}, applied after property -11757634 is set to 0.
/// Property -5589469 appears twice (100, then 10000); the second wins.
pub const CHANNEL_PROPERTY_DEFAULTS: [(i32, i32); 29] = [
    (-5589469, 100),
    (-5589469, 10000),
    (-16446828, 32),
    (-11281421, 1024),
    (-7296312, 1024),
    (-12662656, 512),
    (-5020071, 0),
    (-5333541, 0),
    (-3402385, 0),
    (-3497148, 0),
    (-3388115, 0),
    (-11927082, 0),
    (-12150752, 0),
    (-9411050, 0),
    (-13822222, 0),
    (-12061051, -11281421),
    (-3028945, 0),
    (-542497, 0),
    (-16067182, 0),
    (-45447, 0),
    (-10919939, 0),
    (-12836512, 0),
    (-12301158, 0),
    (-4063135, 0),
    (-3237481, 0),
    (-3755155, 0),
    (-12517482, 0),
    (-11770272, 0),
    (-5322491, 0),
];

/// `nsHitReg::GetPropertyIdFromLegacyRegisterId(unsigned)`: the table entry
/// for 0..79, 0 otherwise.
pub fn property_id_from_legacy_register_id(a: u32) -> i32 {
    if a <= 79 { LEGACY_REGISTER_IDS[a as usize] } else { 0 }
}

/// The id mapping every register accessor applies first: legacy numbers
/// (unsigned `id <= 255`) become their property id when the table has one.
pub fn map_legacy(id: i32) -> i32 {
    if (id.cast_unsigned()) <= 255 {
        let v = property_id_from_legacy_register_id(id.cast_unsigned());
        if v != 0 {
            return v;
        }
    }
    id
}

// ---------------------------------------------------------------------------
// Property ids used by the code (names inferred from use)
// ---------------------------------------------------------------------------

/// Play(a, b, c, d) arguments (legacy 0..3).
pub const PLAY_ARG1: i32 = -15459256;
pub const PLAY_ARG2: i32 = -7188301;
pub const PLAY_ARG3: i32 = -6371003;
pub const PLAY_ARG4: i32 = -15170114;
/// How Play's arguments are copied into registers (legacy 16).
pub const PLAY_ARGS_MODE: i32 = -11678451;
/// Entry point id of the track's bytecode (legacy 17).
pub const ENTRY_POINT: i32 = -10545695;
/// Sound id of the patch (the channel the track plays, legacy 18).
pub const PATCH: i32 = -5322491;
/// Sound priority (legacy 19).
pub const PRIORITY: i32 = -16446828;
/// Fade volume (legacy 20): the register fades act on by default.
pub const FADE_VOLUME: i32 = -11281421;
/// Volume (legacy 21).
pub const VOLUME: i32 = -7296312;
/// Pan (legacy 22).
pub const PAN: i32 = -12662656;
/// Frequency (legacy 23).
pub const FREQUENCY: i32 = -16147022;
/// Pause (legacy 24).
pub const PAUSE: i32 = -5020071;
/// Duck priority (legacy 27).
pub const DUCK_PRIORITY: i32 = -5333541;
/// 3D flag (legacy 28).
pub const IS_3D: i32 = -3402385;
/// Head relative (legacy 29).
pub const HEAD_RELATIVE: i32 = -3497148;
/// Minimum / maximum distance (legacy 30 / 31).
pub const MIN_DISTANCE: i32 = -5589469;
pub const MAX_DISTANCE: i32 = -5855724;
/// Position (legacy 32..34).
pub const POS_X: i32 = -3388115;
pub const POS_Y: i32 = -11927082;
pub const POS_Z: i32 = -12150752;
/// Fade target value (legacy 39).
pub const FADE_TARGET: i32 = -13822222;
/// Register the fade acts on (legacy 40).
pub const FADE_REGISTER: i32 = -12061051;
/// Fade rate per second (legacy 41).
pub const FADE_RATE: i32 = -3028945;
/// Fade active (legacy 42).
pub const FADE_ACTIVE: i32 = -16067182;
/// Set to 1 while the track plays, 0 when killed (legacy 44).
pub const PLAYING: i32 = -14396416;
/// Target object id (legacy 47).
pub const TARGET: i32 = -3742106;
/// Control group id (legacy 48).
pub const CONTROL_GROUP: i32 = -5229763;
/// Restart when Play is called while playing (legacy 49).
pub const RESTART: i32 = -13616357;
/// Loop flag handed to the channel's Play (legacy 51).
pub const LOOP: i32 = -542497;
/// Game object id for app data requests (legacy 52).
pub const GAME_OBJECT_ID: i32 = -4967588;
/// Random pitch range in semitones, low / high (legacy 54 / 55).
pub const PITCH_LOW: i32 = -7483432;
pub const PITCH_HIGH: i32 = -9875189;
/// 3D default minimum distance (legacy 56).
pub const DEFAULT_MIN_DISTANCE: i32 = -3392727;
/// Sem id (legacy 57).
pub const SEM: i32 = -7790934;
/// Dependent sound started with the track (legacy 58).
pub const DEPENDENT_SOUND: i32 = -10879528;
/// Initial wait in ms (legacy 60).
pub const START_DELAY: i32 = -16627970;
/// Fade-in / fade-out times in ms (legacy 61 / 62).
pub const FADE_IN_TIME: i32 = -45447;
pub const FADE_OUT_TIME: i32 = -10919939;
/// Hit list id (legacy 63).
pub const HIT_LIST: i32 = -12836512;
/// Velocity (legacy 64..66).
pub const VEL_X: i32 = -12301158;
pub const VEL_Y: i32 = -4063135;
pub const VEL_Z: i32 = -3237481;
/// Channel filter / effect parameters (legacy 74..79).
pub const INPUT_DRY_LEVEL: i32 = -9223357;
pub const INPUT_EFFECT_LEVEL: i32 = -2894949;
pub const LOW_PASS_CUTOFF: i32 = -4345450;
pub const HIGH_PASS_CUTOFF: i32 = -6018735;
pub const TIME_MULTIPLIER: i32 = -7930247;
pub const ROLLOFF_FACTOR: i32 = -16690958;
/// Pitch multiplier (float).
pub const PITCH_MULTIPLIER: i32 = -13602375;
/// Instance id of the parent property set.
pub const PARENT: i32 = -11757634;
/// Kind string of a track definition ("Track").
pub const KIND: i32 = -14885014;
/// The track definition's own id (`cHitPropertySetTrackResource::Read`).
pub const SELF_ID: i32 = -9464506;
