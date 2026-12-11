//! The library's data globals at their fixed addresses, so `&sndgs.f2c8` and friends are the same numbers used in the field offsets the code uses.
//! Mapping: the initialized tables come from [`crate::tables`]; the zero-filled globals live in two regions covering the whole common and bss data sections.
//! Whole sections (not one region per symbol) because the code writes across symbol boundaries (e.g. `SNDVOICEI_alloc` memsets `2*n` bytes of `_sndvoicereserved`, an 8-byte symbol); those bytes must land at the same addresses they otherwise would.
//! Field offsets are listed below.

use crate::mem::{IMAGE_BASE, Mem, SndPtr};
use crate::tables;
use framework::cast::*;

// `_snddefaultenvelope` (8 bytes: u32 0x7fffffff, u32 0x7f; the envelope that `SNDI_parsetimbre` defaults tag 25 to), placed right before `_sndsintbl`; mapped by S08.
pub const SNDDEFAULTENVELOPE: SndPtr = IMAGE_BASE + 0xb1_ffb8;
/// `_sndsintbl` (u16[264]).
pub const SNDSINTBL: SndPtr = IMAGE_BASE + 0xb1_ffc0;
/// `_sndcents` (u8[256]).
pub const SNDCENTS: SndPtr = IMAGE_BASE + 0xb2_01d0;
/// `_SNDIrandseedorig` (u32[6] + 8 bytes of padding).
pub const SNDIRANDSEEDORIG: SndPtr = IMAGE_BASE + 0xb2_02d0;
/// `_sndpantoazimuthtab` (u16[128]).
pub const SNDPANTOAZIMUTHTAB: SndPtr = IMAGE_BASE + 0xb2_02f0;
/// End of the tables S01 maps (`_SNDAEMS_addmodulebank`, the SNDAEMS pointer table, starts here).
pub const S01_DATA_END: SndPtr = IMAGE_BASE + 0xb2_03f0;
/// `_SNDAEMS_addmodulebank` .. `_SNDAEMS_setglobal`: the SNDAEMS pointer table with the library's version string and `_aemscompinfo` between its entries, mapped by S09 as one region from [`tables::AEMS_DATA`] (function pointers keep their addresses; [`crate::dispatch`] maps them).
pub const AEMS_DATA: SndPtr = IMAGE_BASE + 0xb2_03f0;
/// The component info table: 33 entries of 16 bytes {update function, u8 x3 sizes, u16 value kind
/// (0 the static's value, 1 the component's slots, 2 the array), indexed by type.
pub const AEMSCOMPINFO: SndPtr = IMAGE_BASE + 0xb2_0440;
/// The SNDAEMS pointer table, the entry points of the AEMS system API (initial values are the `_SNDAEMSI_*` targets noted in the comments, read from the initialized data in [`tables::AEMS_DATA`]).
/// The unnamed 8-byte slot between `_SNDAEMS_beginevent` and `_SNDAEMS_endevent` holds 0.
/// `_SNDAEMS_addmodulebank` (-> `SNDAEMSI_addmodulebank`).
pub const SNDAEMS_ADDMODULEBANK: SndPtr = IMAGE_BASE + 0xb2_03f0;
/// `_SNDAEMS_removesystem` (-> `_SNDAEMSI_removesystem`).
pub const SNDAEMS_REMOVESYSTEM: SndPtr = IMAGE_BASE + 0xb2_0650;
/// `_SNDAEMS_addsystem` (-> `_SNDAEMSI_addsystem`).
pub const SNDAEMS_ADDSYSTEM: SndPtr = IMAGE_BASE + 0xb2_0658;
/// `_SNDAEMS_removemodulebank` (-> `_SNDAEMSI_removemodulebank`).
pub const SNDAEMS_REMOVEMODULEBANK: SndPtr = IMAGE_BASE + 0xb2_0660;
/// `_SNDAEMS_beginevent` (a pointer to `_SNDAEMSI_beginevent`).
pub const SNDAEMS_BEGINEVENT: SndPtr = IMAGE_BASE + 0xb2_0668;
/// `_SNDAEMS_endevent` (-> `_SNDAEMSI_endevent`).
pub const SNDAEMS_ENDEVENT: SndPtr = IMAGE_BASE + 0xb2_0678;
/// `_SNDAEMS_setglobal` (-> `_SNDAEMSI_setglobal`).
pub const SNDAEMS_SETGLOBAL: SndPtr = IMAGE_BASE + 0xb2_0680;
/// `_sndlibauthor` (char[64]): the version string inside [`AEMS_DATA`] (mapped with that region); `_SNDSYSI_init` writes its first byte (S11).
pub const SNDLIBAUTHOR: SndPtr = IMAGE_BASE + 0xb2_0400;
/// `_fxdefault` (24 bytes: the driver's reverb preset, used by `SNDDRV_setfx`) and `_dsvoltab` (i16[128]: `DirectSound` volume in hundredths of dB by volume 0..127, used by `SNDPLATFORM_setvol`), mapped by S07 as one region (contiguous, ending at `_filtersizetable`).
pub const FXDEFAULT: SndPtr = IMAGE_BASE + 0xb2_0688;
pub const DSVOLTAB: SndPtr = IMAGE_BASE + 0xb2_06a0;
/// `_filtersizetable` (i32[12]); S04 maps it with `_mapchannel`, `_tablecopyto` and
/// `_filtermodsizetable` as one region (the four are contiguous and end at `SND::xafilterf`).
pub const FILTERSIZETABLE: SndPtr = IMAGE_BASE + 0xb2_07a0;
/// `_mapchannel` (u8[6][6][6] + 8 bytes of padding).
pub const MAPCHANNEL: SndPtr = IMAGE_BASE + 0xb2_07d0;
/// `_tablecopyto` (s8[6][6][6][6]).
pub const TABLECOPYTO: SndPtr = IMAGE_BASE + 0xb2_08b0;
/// `_filtermodsizetable` (i32[12]).
pub const FILTERMODSIZETABLE: SndPtr = IMAGE_BASE + 0xb2_0dc0;
/// `SND::xafilterf` (f32[8]: the XA predictor pairs), mapped by S03 with `SND::xatablef`
/// right after it in one region: `decodexac` indexes past `xafilterf` into `xatablef` for filter
/// nibbles 4..15, so the two must be contiguous as in the binary.
pub const XAFILTERF: SndPtr = IMAGE_BASE + 0xb2_0df0;
/// `SND::xatablef` (f32[16][16]); ends where `__DATA,__common` starts.
pub const XATABLEF: SndPtr = IMAGE_BASE + 0xb2_0e10;

// ---- __DATA,__common ----
pub const COMMON: SndPtr = IMAGE_BASE + 0xb2_1210;
pub const COMMON_SIZE: usize = 0x56e48;
/// The stream table: n stream pointers, where n is the stream count in the sound globals (read through the stream pointer getter;
/// fields in [`sndstream`]).
pub const SNDSS: SndPtr = IMAGE_BASE + 0xb7_3908;
/// `_sVARegionMap` (`std::map`<void*,int>, 0x18 bytes; the tree itself is `Snd::va_region_map`).
pub const SVAREGIONMAP: SndPtr = IMAGE_BASE + 0xb7_3a08;
/// `_sndgs`, the library's global state (0x300 bytes).
pub const SNDGS: SndPtr = IMAGE_BASE + 0xb7_3a20;
/// `_SNDIrandseed` (u32[6]).
pub const SNDIRANDSEED: SndPtr = IMAGE_BASE + 0xb7_3d20;
/// `_sndpps`, the packet players (0x708 bytes).
pub const SNDPPS: SndPtr = IMAGE_BASE + 0xb7_3d38;
/// `_sndaztospkr`: 256 azimuths x 4 speaker volumes (i8).
pub const SNDAZTOSPKR: SndPtr = IMAGE_BASE + 0xb7_4440;
/// `_sndvoicereserved` (i16[4]).
pub const SNDVOICERESERVED: SndPtr = IMAGE_BASE + 0xb7_4840;
/// `_sndaems`, the AEMS runtime state (offsets in [`sndaems`]).
pub const SNDAEMS: SndPtr = IMAGE_BASE + 0xb7_4848;
/// `_sndmutex` (`pthread_mutex_t`*).
pub const SNDMUTEX: SndPtr = IMAGE_BASE + 0xb7_4940;
/// `_sndfb`: the 11 reverb comb/all-pass blocks of `_MIX_initreverb` (0x30 bytes each; offsets in
/// [`sndfb`]).
pub const SNDFB: SndPtr = IMAGE_BASE + 0xb7_6a20;
/// `_sndfxnummodules` (i32[3]): reverb blocks per stage.
pub const SNDFXNUMMODULES: SndPtr = IMAGE_BASE + 0xb7_6c30;
/// `_filehead` (MIXFXFILTHEADER, 0x38 bytes: the copy `SNDMIXI_initfx2` takes of the header).
pub const FILEHEAD: SndPtr = IMAGE_BASE + 0xb7_6c3c;
/// `_modlist` (u8*): the module records of the selected structure.
pub const MODLIST: SndPtr = IMAGE_BASE + 0xb7_6c78;
/// `_conlist` (u8*): its connection records (12 bytes each).
pub const CONLIST: SndPtr = IMAGE_BASE + 0xb7_6c80;
/// `_SNDMIXfxv2inited` (int).
pub const SNDMIXFXV2INITED: SndPtr = IMAGE_BASE + 0xb7_6c88;
/// The fx bus, float[3][256] (stages 0, 1 and 2 in order), followed by the int idle counter
/// (the fx add step runs while it is <= 2998).
pub const SNDFX: SndPtr = IMAGE_BASE + 0xb7_7090;
/// `_pheaderinfo` (MIXFXFILTHEADER*, = `&_filehead`).
pub const PHEADERINFO: SndPtr = IMAGE_BASE + 0xb7_7c98;
/// `_pfilterlist` (SFILTER**): the fx graph's nodes.
pub const PFILTERLIST: SndPtr = IMAGE_BASE + 0xb7_7ca0;
/// `_phead` (SFILTER** [7]): the graph output of each mixer channel, indexed from 1.
pub const PHEAD: SndPtr = IMAGE_BASE + 0xb7_7ca8;
/// `_plisthead` (u8*), `_pconhead` (u8*): cursors over `_modlist` / `_conlist`.
pub const PLISTHEAD: SndPtr = IMAGE_BASE + 0xb7_7cb0;
pub const PCONHEAD: SndPtr = IMAGE_BASE + 0xb7_7cb8;
/// `_lastoutputchannels`, `_validstructoutputs` (int): the structure picked by `SNDMIXI_initfx2`.
pub const LASTOUTPUTCHANNELS: SndPtr = IMAGE_BASE + 0xb7_7cc0;
pub const VALIDSTRUCTOUTPUTS: SndPtr = IMAGE_BASE + 0xb7_7cc4;
/// `_s8toftable` (f32[256]: signed 8-bit sample -> float, filled by `_inits8toftable`).
pub const S8TOFTABLE: SndPtr = IMAGE_BASE + 0xb7_6c90;
/// `_sndmix`, the software mixer's globals (0x370 bytes; offsets in [`sndmix`]).
pub const SNDMIX: SndPtr = IMAGE_BASE + 0xb7_7cc8;
/// `SND::CODANew` (void* (*)(unsigned long)): the allocator hook of the coda decoders.
pub const CODANEW: SndPtr = IMAGE_BASE + 0xb7_8038;
/// `SND::CODADelete` (void (*)(void*)).
pub const CODADELETE: SndPtr = IMAGE_BASE + 0xb7_8040;

// ---- __DATA,__bss ----
pub const BSS: SndPtr = IMAGE_BASE + 0xb7_8060;
pub const BSS_SIZE: usize = 0x214b0;
/// `SNDVOICEI_alloc::lasthandle` (int).
pub const LASTHANDLE: SndPtr = IMAGE_BASE + 0xb9_94b4;
/// `SNDBANKI_findfreekey()::freekey` (stagpat.c, static u8): the last patch key handed out.
pub const FREEKEY: SndPtr = IMAGE_BASE + 0xb9_94a8;
/// `SNDSYS_getopts::gotcaps` (ssysinit.c, static u8): the output caps were read once.
pub const GETOPTS_GOTCAPS: SndPtr = IMAGE_BASE + 0xb9_94ac;
/// `SNDSYS_getopts::ret` (ssysinit.c, static int): the cached `SNDPLATFORM_outputcaps` result.
pub const GETOPTS_RET: SndPtr = IMAGE_BASE + 0xb9_94b0;
/// `FXfilterindex` (smixfx.c, static int): the index of the fx graph's SOURCE node.
pub const FXFILTERINDEX: SndPtr = IMAGE_BASE + 0xb9_94c0;

/// `_sfdss` (8 bytes): u16 "caps read", i16 min and i32 max secondary buffer sample rate (used by `SFILTERI_dsrvgetcaps`).
pub const SFDSS: SndPtr = IMAGE_BASE + 0xb7_48f0;
/// `_snddrv` (0x48 bytes): the `DirectSound` driver's state (offsets in [`snddrv`]).
pub const SNDDRV: SndPtr = IMAGE_BASE + 0xb7_48f8;
/// `_sndds` (0x20d8 bytes): the `DirectSound` objects and the output buffer bookkeeping (offsets in [`sndds`]).
pub const SNDDS: SndPtr = IMAGE_BASE + 0xb7_4948;
/// `SNDDRV_staticserve()::skip` (static u32).
pub const STATICSERVE_SKIP: SndPtr = IMAGE_BASE + 0xb9_94b8;
/// `SNDDX_serve()::timeout` (static i32).
pub const SERVE_TIMEOUT: SndPtr = IMAGE_BASE + 0xb9_94bc;

/// Offsets in `_snddrv` (from the machine code of sdirectx.c).
pub mod snddrv {
    /// u8: the timer thread is running (cleared by the thread when it ends).
    pub const RUNNING: u64 = 0x0;
    /// u8: the timer thread should keep running (`SNDDRV_createwintimer` stores 0x0101 at +0).
    pub const RUN: u64 = 0x1;
    /// u8: `SNDREAL_exithandler` is registered with atexit.
    pub const ATEXIT: u64 = 0x2;
    /// u8: use the EAX 3D buffer (`SNDDX_start`).
    pub const HW3D: u64 = 0x3;
    /// u8: there are dynamic (streamed) driver voices: scratch blocks, `SNDDRV_dynamicserve`.
    pub const DYNAMIC: u64 = 0x4;
    /// u8: there are static driver voices: `SNDDRV_staticserve` from `SNDDRV_mixaudio`.
    pub const STATIC: u64 = 0x5;
    /// u64[2]: the two scratch blocks (SNDMEMI, 0x2020 bytes); u64[2]: them aligned to 32.
    pub const SCRATCHRAW: u64 = 0x8;
    pub const SCRATCH: u64 = 0x18;
    /// `void (*)(int)`: the fx hook (`SNDDRV_setfx`, [`crate::dispatch::DRV_SETFX`]).
    pub const SETFX: u64 = 0x28;
    /// The per-voice driver state (`nvoices * 0x1c0`, offsets in [`super::drvvoice`]).
    pub const VOICES: u64 = 0x30;
    /// u16: the timbre table's capacity; the timbre table (16 bytes per entry, key at +0).
    pub const NTIMBRES: u64 = 0x38;
    pub const TIMBRES: u64 = 0x40;
}

pub mod drvvoice {
    pub const SIZE: u64 = 0x1c0;
    /// The dynamic voice's unpack node, FT16 node and time stretch node, set up together; two
    /// further fields are cleared with them.
    pub const UNPACK: u64 = 0x08;
    pub const FT16: u64 = 0x10;
    pub const STRETCH: u64 = 0x18;
    /// The voice's driver node (passed to the stop and "over" functions).
    pub const NODE: u64 = 0x30;
    /// The dynamic reverb voice node (`SFILTER_dynrv*`: +2 i16 voice, +8 the unpack getframe).
    pub const DYNRV: u64 = 0xa0;
    /// The arguments of the getframe functions, the static one and the dynamic one.
    pub const GETFRAMEARG: u64 = 0x148;
    pub const DYNGETFRAMEARG: u64 = 0x150;
    /// SFILTER*: the dynamic voice's filter chain.
    pub const CHAIN: u64 = 0x160;
    /// `void (*)(void*)`: stop ([`crate::dispatch::DRV_STOP`]).
    pub const STOP: u64 = 0x168;
    /// The arguments of the setters below (the play call points them all at the shared argument
    /// block; a dynamic voice's time multiplier, filters and frame query take their own block): 3D
    /// position, volume (the dsrv node whose buffer the platform volume setter drives), fx level,
    /// pitch, time multiplier, low pass (also the high pass's), high pass, latency.
    pub const SET3DPOSARG: u64 = 0x110;
    pub const VOLARG: u64 = 0x118;
    pub const SETFXARG: u64 = 0x120;
    pub const SETPITCHARG: u64 = 0x128;
    pub const SETTIMEMULTARG: u64 = 0x130;
    pub const LOWPASSARG: u64 = 0x138;
    pub const HIGHPASSARG: u64 = 0x140;
    pub const SETLATENCYARG: u64 = 0x158;
    /// `void (*)(void*, int)` setters ([`crate::dispatch::DRV_SET_INT`]); 0 = none for the
    /// optional ones (time multiplier, filters, latency).
    pub const SETPITCH: u64 = 0x170;
    pub const SETTIMEMULT: u64 = 0x178;
    pub const SETFX: u64 = 0x180;
    /// `void (*)(void*, int, int)` ([`crate::dispatch::DRV_SET3DPOS`]).
    pub const SET3DPOS: u64 = 0x188;
    pub const LOWPASS: u64 = 0x190;
    pub const HIGHPASS: u64 = 0x198;
    pub const SETLATENCY: u64 = 0x1a0;
    /// `int (*)(void*)`: frames that can be buffered (dynamic serve) / frame played
    /// ([`crate::dispatch::DRV_GETFRAME`]).
    pub const DYNGETFRAME: u64 = 0x1a8;
    pub const GETFRAME: u64 = 0x1b0;
    /// `int (*)(void*)`: the static voice is over ([`crate::dispatch::DRV_OVER`]).
    pub const OVER: u64 = 0x1b8;
}

/// Offsets in `_sndds`.
pub mod sndds {
    /// `IDirectSound`*; the primary buffer; the secondary buffers (one per speaker, at most 4).
    pub const DS: u64 = 0x00;
    pub const PRIMARY: u64 = 0x08;
    pub const BUFFERS: u64 = 0x10;
    /// u8: DSCAPS flags bit 5 (the device is certified: no latency tracking in `SNDDX_serve`).
    pub const CERTIFIED: u64 = 0x30;
    /// u8: the 3D buffer supports the EAX reverb properties.
    pub const EAX: u64 = 0x31;
    /// u32: frames written; frames played. Both counters wrap at 2^28 when the driver checks latency.
    pub const WRITTEN: u64 = 0x34;
    pub const PLAYED: u64 = 0x38;
    /// u32: the write cursor (frames, multiple of 16) and its previous value.
    pub const CURSOR: u64 = 0x3c;
    pub const LASTCURSOR: u64 = 0x40;
    /// u32: the frame the next write starts at; the latency (frames ahead of the cursor) and
    /// its maximum.
    pub const WRITEPOS: u64 = 0x44;
    pub const LATENCY: u64 = 0x48;
    pub const MAXLATENCY: u64 = 0x4c;
    pub const F50: u64 = 0x50;
    /// u32: the secondary buffer's bytes; the smallest margin seen; the serves in a row with a
    /// positive margin.
    pub const BUFBYTES: u64 = 0x54;
    pub const MINMARGIN: u64 = 0x58;
    pub const NGOOD: u64 = 0x5c;
    /// i32: frames left until the next 100 Hz tick; u32: ticks; u32: frames those ticks cover.
    pub const TO100HZ: u64 = 0x60;
    pub const TICKS: u64 = 0x64;
    pub const TICKFRAMES: u64 = 0x68;
    /// u32: the buffer's length in frames.
    pub const BUFFRAMES: u64 = 0x6c;
    /// The hardware sample slots (0x20 bytes each; slot k at `SLOTS + 0x20*k`, k >= 1).
    pub const SLOTS: u64 = 0x70;
    pub const SLOT_SIZE: u64 = 0x20;
    /// `IKsPropertySet`* of the 3D buffer; the 3D buffer (`IDirectSoundBuffer`*).
    pub const KSPROP: u64 = 0x20a0;
    pub const BUF3D: u64 = 0x20a8;
    /// The last `SNDDX_fxinit` arguments.
    pub const FXTYPE: u64 = 0x20b0;
    pub const FXA: u64 = 0x20b4;
    pub const FXB: u64 = 0x20b8;
    /// `pthread_t` of the timer thread; the int its `pthread_self()` writes.
    pub const THREAD: u64 = 0x20c0;
    pub const THREADID: u64 = 0x20c8;
}

pub mod dsslot {
    /// void*: the sample data; `IDirectSoundBuffer`*.
    pub const DATA: u64 = 0x00;
    pub const BUF: u64 = 0x08;
    /// i32: frames; i32: loop start; i32: loop end.
    pub const FRAMES: u64 = 0x10;
    pub const START: u64 = 0x14;
    pub const END: u64 = 0x18;
    /// u16: rate; i8: sample type; i8: bits (8 = 16-bit output).
    pub const RATE: u64 = 0x1c;
    pub const TYPE: u64 = 0x1e;
    pub const BITS: u64 = 0x1f;
}

/// Offsets in `_sndgs` (from the machine code of the functions that use them).
pub mod sndgs {
    /// u8: a flag `SNDVOICEI_alloc` subtracts from the priority when 0 (`cmpb $1; sbb`).
    pub const F3C: u64 = 0x3c;
    /// u8: number of packet players (`SNDPKTPLAYI_voicetopackethandle`).
    pub const NPKTPLAYERS: u64 = 0x47;
    /// u8: number of output speakers (`SNDI_precalcaztospkrvol`, `SNDI_aztospkrvol`).
    pub const NSPEAKERS: u64 = 0x48;
    /// u8: number of render modes in [`RENDERMODES`].
    pub const NRENDERMODES: u64 = 0x4d;
    /// u16[]: render modes (`SNDI_validrendermode`).
    pub const RENDERMODES: u64 = 0x50;
    /// u16[n] at `0x88 + 8*n`: speaker azimuths for an `n`-speaker layout.
    pub const SPEAKERAZ: u64 = 0x88;
    /// u8: the library is initialized.
    pub const INITED: u64 = 0x1b0;
    /// i8: master volume (`iSNDcalcvol`).
    pub const MASTERVOL: u64 = 0x1b1;
    /// u8: `SNDSYSI_100hzserver` nesting depth (incremented around each tick).
    pub const SERVERDEPTH: u64 = 0x1b2;
    /// u8: `SNDSYS_entercritical` depth.
    pub const CRITDEPTH: u64 = 0x1b3;
    /// i8: number of 100 Hz clients.
    pub const NCLIENTS: u64 = 0x1b4;
    /// i16: number of voices.
    pub const NVOICES: u64 = 0x1b8;
    /// u32: the voice allocation clock (stored in each voice's age).
    pub const CLOCK: u64 = 0x1bc;
    /// u64[]: the 100 Hz clients (function addresses).
    pub const CLIENTS: u64 = 0x1c0;
    /// SNDVOICE*: the voice table.
    pub const VOICES: u64 = 0x278;
    /// SNDMEMHEADER*: the heap header (`SNDMEMI_init`).
    pub const MEMHDR: u64 = 0x2c8;
    /// u8: set to 2 when `SNDDX_start` falls back from per-speaker 3D buffers to one buffer.
    pub const F05: u64 = 0x05;
    /// u16: the output rate (used by `SNDDX_start` and `SNDDRV_mixaudio`).
    pub const RATE: u64 = 0x2a;
    /// u8: the number of mixer voices (the first `DirectSound` voice; `SNDDRV_staticserve`).
    pub const NMIXVOICES: u64 = 0x2e;
    /// u8: half the driver timer period in ms (`SNDDRV_wintimer` waits `<< 1`).
    pub const TIMERMS: u64 = 0x34;
    /// u8: the `SNDDRV_3dcreate` argument `SNDDX_start` passes.
    pub const F3E: u64 = 0x3e;
    /// u8: one mono 3D `DirectSound` buffer per speaker instead of one interleaved buffer.
    pub const PERSPEAKER: u64 = 0x40;
    /// u16[n] at `0xa8 + 8*n`: the azimuth of each speaker's 3D buffer (`SNDDX_start`).
    pub const SPKPOS3D: u64 = 0xa8;
    /// u16: capacity of the bank table (set by `SNDBANKI_alloc`).
    pub const NBANKS: u64 = 0x28;
    /// i8: number of bank user-data callbacks; the array of n callbacks, each taking a void pointer,
    /// run by the bank user-data callback ([`crate::dispatch::BANK_USERDATA`]).
    pub const NUSERDATACB: u64 = 0x1b6;
    pub const USERDATACB: u64 = 0x220;
    /// `int (*)(int)`: `_SNDbankremove`, stored by `_SNDbankadd` ([`crate::dispatch::BANK_REMOVE`]).
    pub const BANKREMOVE: u64 = 0x258;
    /// The bank table: 16 bytes per bank, BANKVER5* at +0 and a u8 "being added" flag at +8.
    pub const BANKS: u64 = 0x280;
    /// The fx buses: 32 bytes each, bus `i` of type 4 at `0x288 + 32*i`, of type 16 at `0x2a8 + 32*i` (`SNDCTRLI_getfxbus`; offsets in [`super::fxbus`]).
    pub const FXBUS4: u64 = 0x288;
    pub const FXBUS16: u64 = 0x2a8;
    /// The SNDSYS options block (read by the get-options call and written by the set-options call):
    /// the start of the sound globals; the settable part starts after the leading fields and runs to the
    /// end of the block; the end keeps a copy of the settable part, minus its last fields, as last set.
    pub const OPTS_SIZE: u64 = 0x100;
    pub const OPTS_SET: u64 = 0x20;
    pub const OPTS_SET_SIZE: u64 = 0xb0;
    pub const OPTS_TAIL: u64 = 0xd0;
    pub const OPTS_SAVED: u64 = 0x100;
    /// u32: the random seed (`SNDI_randomseed` in `_SNDSYSI_init`).
    pub const SEED: u64 = 0x24;
    /// u8: set to 90 by the first `_SNDSYS_getopts`.
    pub const F4C: u64 = 0x4c;
    /// u32 and u16: copied into two later fields by the sound system init.
    pub const FA0: u64 = 0xa0;
    pub const FA4: u64 = 0xa4;
    /// The restore hooks, functions taking no arguments, that the restore call runs in order (the
    /// first is the AEMS restore function, stored by the AEMS init;
    /// [`crate::dispatch::RESTORE_HOOK`]).
    pub const RESTOREHOOKS: [u64; 6] = [0x240, 0x248, 0x250, 0x268, 0x270, 0x260];
    /// u16, u16, u16, u32, u64: the values the sound system init stores (by speaker count, from the
    /// two fields copied in above, and the constant 0x6000a0002000e000).
    pub const F2D8: u64 = 0x2d8;
    pub const F2DA: u64 = 0x2da;
    pub const F2E0: u64 = 0x2e0;
    pub const F2E2: u64 = 0x2e2;
    pub const F2E8: u64 = 0x2e8;
    /// u8: copied into the unpack init parameters (by the sample convert function).
    pub const F1B7: u64 = 0x1b7;
    /// `void (*)(void)`: called by the driver timer before / after each serve.
    pub const PREHOOK: u64 = 0x2f0;
    pub const POSTHOOK: u64 = 0x2f8;
}

pub mod fxbus {
    pub const SIZE: u64 = 0x20;
    /// u16: the fx type; i8: the master level; u64 and i32: the `_SNDfxinitbus` parameters.
    pub const TYPE: u64 = 0x00;
    pub const LEVEL: u64 = 0x02;
    pub const PARAM: u64 = 0x08;
    pub const PARAM2: u64 = 0x10;
}

/// Offsets in `_sndaems`.
pub mod sndaems {
    /// i32: the next event instance id (`_SNDAEMSI_beginevent`).
    pub const NEXTID: u64 = 0x0;
    /// i32: milliseconds per module update tick (envelope, delay, ramp and oscillator steps).
    pub const PERIOD: u64 = 0x4;
    /// The event layer header copied by the add-system function: u16 `F8`, u16 `FA` (the system's
    /// first two fields), i32 `FC` (the system's next field), i16 counts of the input parameters,
    /// triggers and events (the system's following three fields).
    pub const F8: u64 = 0x8;
    pub const FA: u64 = 0xa;
    pub const FC: u64 = 0xc;
    pub const NINPARAMS: u64 = 0x10;
    pub const NTRIGGERS: u64 = 0x12;
    pub const NEVENTS: u64 = 0x14;
    /// u16: number of globals (`_SNDAEMSI_beginevent`).
    pub const NGLOBALS: u64 = 0x16;
    /// INPARAM[] (24 bytes each) and TRIGGER[] (16 bytes each), copied from the system.
    pub const INPARAMS: u64 = 0x18;
    pub const TRIGGERS: u64 = 0x20;
    /// EVENT table (`_SNDAEMSI_beginevent`).
    pub const EVENTS: u64 = 0x28;
    /// ENUMLIST[] (16 bytes each, one per global): the input parameters each global feeds.
    pub const GLOBALLISTS: u64 = 0x30;
    /// MODULEBANK* (*)[16]: the module banks (`_SNDAEMSI_updatemodules`).
    pub const BANKS: u64 = 0x38;
    /// The stream table (updated by the stream status update: an i32 count, then the stream pointers).
    pub const STREAMS: u64 = 0x40;
    /// i32*: the globals' values (`_SNDAEMSI_beginevent`).
    pub const GLOBALS: u64 = 0x48;
    /// Player hooks, each a function taking a dynamic player: `PLAYER_8000` for patch numbers
    /// 0x8000..0xbfff, `STOP_8000` the stop of those, `PLAYER_BANK` banks (0x4000..0x7fff, linked
    /// by the bank link function), the streams hook for streams (>= 0xc000).
    pub const PLAYER_8000: u64 = 0x50;
    pub const STOP_8000: u64 = 0x58;
    pub const PLAYER_BANK: u64 = 0x60;
    pub const PLAYER_STREAM: u64 = 0x68;
    /// u8: number of send callbacks at [`SENDS`].
    pub const NSENDS: u64 = 0x73;
    /// `void (*)(int, EVENT*)[]`: the send callbacks (`_SNDAEMSI_updatesend`).
    pub const SENDS: u64 = 0x78;
}

/// Offsets in a stream (`_sndss[i]`).
pub mod sndstream {
    /// i32: the STREAM handle; i32: the packet player (-1 = none); i32: its channel.
    pub const STREAM: u64 = 0x00;
    pub const PLAYER: u64 = 0x04;
    pub const CHANNEL: u64 = 0x08;
    /// u8: cleared by the purge; u8: the stream is not owned (no `STREAM_kill`).
    pub const F10: u64 = 0x10;
    pub const NOKILL: u64 = 0x11;
    /// u16: the rate of the playing request; u16: the rate of the queued ones.
    pub const PLAYRATE: u64 = 0x24;
    pub const QUEUERATE: u64 = 0x28;
    /// u8: number of memory buffers, the list of which is at `BUFS`.
    pub const NBUFS: u64 = 0x2a;
    pub const BUFS: u64 = 0xc0;
    /// SNDLINKLIST: the requests (head = the playing one); the free request nodes.
    pub const REQUESTS: u64 = 0x160;
    pub const FREE: u64 = 0x178;
    pub const F190: u64 = 0x190;
}

/// Offsets in a stream request (a SNDLINKNODE).
pub mod sndrequest {
    /// SNDLINKNODE* next; i32 handle; u32 frames played, u32 frames total, u32 frames
    /// buffered; u8 active.
    pub const NEXT: u64 = 0x00;
    pub const HANDLE: u64 = 0x14;
    pub const PLAYED: u64 = 0x1c;
    pub const TOTAL: u64 = 0x20;
    pub const BUFFERED: u64 = 0x24;
    pub const ACTIVE: u64 = 0x2c;
}

/// Offsets in `_sndmix` (from the machine code of the functions that use them).
pub mod sndmix {
    /// u64[]: the unpack filter init functions by slot (`SNDI_unpackallinit`: slot = codec base (0 pcm, 3 16-bit pcm, 6 XA, 9 MUT, ...) + (data ? (arg4 > 0) : 2); slot +2 is the packet-streamed variant).
    pub const UNPACKINIT: u64 = 0x28;
    /// u32[]: the state size of each slot's unpack filter.
    pub const UNPACKSIZE: u64 = 0x130;
    /// u64: the 16-bit pcm -> float decoder (`_decode16x87`, set by the mixer init).
    pub const DECODE16: u64 = 0x368;
    // Remaining mixer fields, from the mixer creation code and the mixer functions (S04).
    // i32: output rate (the 16 bytes at +0 are the mixer creation parameters).
    pub const RATE: u64 = 0x00;
    /// u8: number of mixer voices; u8: output channels; u8: interleaved output.
    pub const NVOICES: u64 = 0x04;
    pub const NCHANNELS: u64 = 0x05;
    pub const INTERLEAVE: u64 = 0x06;
    /// u64: `void (*)(int voice)` called when a voice ends (`SNDVOICEI_free` from `SNDDX_start`).
    pub const STOPCB: u64 = 0x08;
    /// u16: bytes one slice advances a non-interleaved output pointer.
    pub const SLICEBYTES: u64 = 0x10;
    /// u8: resample quality; u8: reverb mode (0 off, 1 fx graph, 2 reverb blocks).
    pub const QUALITY: u64 = 0x12;
    pub const FXMODE: u64 = 0x13;
    /// u64: fx init fn (`_SNDMIXI_fxinit`); u64: fx add fn (`void (*)(int n)`).
    pub const FXINIT: u64 = 0x18;
    pub const FXADD: u64 = 0x20;
    /// u64[2]: the two raw scratch blocks (`SCRATCHRAW`); u64[2]: them aligned to 32 (`SCRATCHA`
    /// the "a" scratch buffer, `SCRATCHB` the "b" one every voice chain renders into).
    pub const SCRATCHRAW: u64 = 0x1b8;
    pub const SCRATCHA: u64 = 0x1c8;
    pub const SCRATCHB: u64 = 0x1d0;
    /// u64[4]: the channel mix buses (1088 bytes) and u64[4] them aligned to 32.
    pub const BUSRAW: u64 = 0x1d8;
    pub const BUS: u64 = 0x1f8;
    /// u64: the planar 16-bit buffer of the interleaved output (1024 bytes).
    pub const PLANAR: u64 = 0x218;
    /// f32[4]: per channel, what stopped voices leave to fade (`MIXI_interpolateto0`); f32: the same
    /// for the fx bus.
    pub const RESIDUE: u64 = 0x220;
    pub const FXRESIDUE: u64 = 0x230;
    /// u64[4]: per channel the output filter list (its head is the FT16 node); u64[4] the master
    /// low-pass node (or 0).
    pub const OUTLIST: u64 = 0x238;
    pub const MASTERLP: u64 = 0x258;
    /// FT16STATE[4] (0x38 bytes each).
    pub const FT16: u64 = 0x278;
    /// SNDMIXVOICE* (0x70 bytes each, offsets in [`super::mixvoice`]).
    pub const VOICES: u64 = 0x358;
    /// u64: `void (*)(int n, float* src, float* dst, float gain)` (`_mixc`).
    pub const MIXFN: u64 = 0x360;
}

/// Fields in a mixer voice, from the machine code of smixer.c.
pub mod mixvoice {
    pub const SIZE: u64 = 0x70;
    /// u8: 0 free, 1 initialized (`_MIX_playinit`), 2 playing (`_MIX_play`).
    pub const STATE: u64 = 0x00;
    /// u8: a gain changed: ramp on the next slice.
    pub const RAMP: u64 = 0x01;
    /// f32[4]: the dry gain each channel is at; f32[4]: the target dry gains.
    pub const DRY: u64 = 0x04;
    pub const DRYTARGET: u64 = 0x14;
    /// f32: the wet gain it is at; f32: the target wet gain.
    pub const WET: u64 = 0x24;
    pub const WETTARGET: u64 = 0x28;
    /// f32: the last sample rendered.
    pub const LAST: u64 = 0x2c;
    /// SFILTER*: the voice's filter chain head.
    pub const CHAIN: u64 = 0x30;
    /// `int (*)(void*)`: the unpacker's "frames played" query; the unpack node; the time stretch
    /// node.
    pub const GETFRAME: u64 = 0x38;
    pub const UNPACK: u64 = 0x40;
    pub const STRETCH: u64 = 0x48;
}

/// Offsets in a reverb block of `_sndfb` (0x30 bytes), used by `_MIX_initreverb`, `_MIXI_reverbblock` and `_SNDMIXI_fxadd`.
pub mod sndfb {
    pub const SIZE: u64 = 0x30;
    pub const COUNT: u64 = 11;
    /// i32 `WPOS`: frames left before the write cursor wraps (starts at 0); i32 `RPOS`: the same
    /// for the read cursor (starts at the length); i32 `LEN`: the delay length (a prime). The field
    /// after `LEN` is never written.
    pub const WPOS: u64 = 0x00;
    pub const RPOS: u64 = 0x04;
    pub const LEN: u64 = 0x08;
    /// float*: the delay line (SNDMEMI).
    pub const BUF: u64 = 0x10;
    /// f32: feedback g; f32: feed-forward -g; f32: the low-pass state; f32: its feedback; f32: its
    /// input gain.
    pub const G: u64 = 0x18;
    pub const NEGG: u64 = 0x1c;
    pub const LP: u64 = 0x20;
    pub const LPFB: u64 = 0x24;
    pub const LPIN: u64 = 0x28;
}

pub mod voice {
    pub const SIZE: u64 = 0x98;
    /// i32: the handle (negative in a slave voice).
    pub const HANDLE: u64 = 0x00;
    /// i16: own index (master voice).
    pub const INDEX: u64 = 0x04;
    /// i16[3]: the slave voices of a master (`SNDDRV_getsamplechan`).
    pub const CHANS: u64 = 0x06;
    /// u8: patch key.
    pub const KEY: u64 = 0x22;
    /// u8: key owner flag (`SNDVOICEI_free`).
    pub const F23: u64 = 0x23;
    /// i16: master voice of a slave, -1 for a master.
    pub const MASTER: u64 = 0x24;
    /// u8: priority.
    pub const PRIORITY: u64 = 0x26;
    /// u32: allocation time (sndgs clock).
    pub const AGE: u64 = 0x28;
    /// i32 `RAMPSTEP`: the per-tick step of the `VOL1` volume ramp (0 = no ramp) and i32 `RAMPTARGET`: its
    /// target (used by the 100 Hz server).
    pub const RAMPSTEP: u64 = 0x2c;
    pub const RAMPTARGET: u64 = 0x30;
    /// i32: volume (16.16) and i32: second volume (16.16) for `iSNDcalcvol`.
    pub const VOL1: u64 = 0x34;
    /// i32 `ENVSTEP`: the per-tick step of the `VOL2` envelope (16.16).
    pub const ENVSTEP: u64 = 0x38;
    pub const VOL2: u64 = 0x3c;
    /// u32: ticks left in the current envelope segment.
    pub const ENVTICKS: u64 = 0x40;
    /// i8: patch volume; i8: the computed volume.
    pub const PATCHVOL: u64 = 0x44;
    pub const CALCVOL: u64 = 0x45;
    /// i8: number of envelope segments; i8: the current segment (`SNDSYSI_100hzserver`).
    pub const ENVNSEG: u64 = 0x50;
    pub const ENVSEG: u64 = 0x51;
    /// i8 pitch modulation value / index (with the table pointer further on).
    pub const F58: u64 = 0x58;
    /// u8: length of the volume table; u8: length of the pitch table.
    pub const F59: u64 = 0x59;
    pub const F5A: u64 = 0x5a;
    /// u8: index into the volume table; u8: index into the pitch table.
    pub const F5B: u64 = 0x5b;
    pub const F5C: u64 = 0x5c;
    /// u8: state (0 free, 1 playing, 2 released).
    pub const STATE: u64 = 0x5d;
    /// The envelope segments: {u32 ticks, i32 level} per segment.
    pub const ENVSEGS: u64 = 0x60;
    /// i8*: volume curve (indexed by the signed volume).
    pub const VOLCURVE: u64 = 0x68;
    /// i8*: pitch modulation table (indexed by the i8 pitch modulation value).
    pub const F70: u64 = 0x70;
    /// i8*: volume modulation table.
    pub const F78: u64 = 0x78;
    /// i8*: pitch modulation table.
    pub const F80: u64 = 0x80;
    /// i16: depth of the pitch table modulation; i16: depth of the pitch modulation value; i16:
    /// detune.
    pub const F88: u64 = 0x88;
    pub const F8A: u64 = 0x8a;
    pub const DETUNE: u64 = 0x8c;
    /// u16: cached linear pitch (4.12); u16: base pitch; u16: the computed pitch.
    pub const LINPITCH: u64 = 0x8e;
    pub const BASEPITCH: u64 = 0x90;
    pub const PITCH: u64 = 0x92;
}

/// Maps every global region S01 owns, the tables initialized from [`crate::tables`].
pub fn map_globals(m: &mut Mem) {
    let mut data = Vec::with_capacity((S01_DATA_END - SNDSINTBL).wrap::<usize>());
    data.extend(tables::SNDSINTBL.iter().flat_map(|v| v.to_le_bytes()));
    data.extend(tables::SNDCENTS);
    data.extend(tables::SNDIRANDSEEDORIG.iter().flat_map(|v| v.to_le_bytes()));
    data.extend(tables::SNDPANTOAZIMUTHTAB.iter().flat_map(|v| v.to_le_bytes()));
    assert_eq!(data.len() as u64, S01_DATA_END - SNDSINTBL);
    m.map_bytes(SNDSINTBL, data, "__data:snd tables");
    let xa: Vec<u8> = tables::XAFILTERF.iter().chain(tables::XATABLEF.iter()).flat_map(|v| v.to_le_bytes()).collect();
    assert_eq!(XAFILTERF + xa.len() as u64, COMMON);
    m.map_bytes(XAFILTERF, xa, "__data:xafilterf+xatablef");
    let mut fx: Vec<u8> = tables::FILTERSIZETABLE.iter().flat_map(|v| v.to_le_bytes()).collect();
    fx.extend(tables::MAPCHANNEL);
    fx.extend(tables::TABLECOPYTO);
    fx.extend(tables::FILTERMODSIZETABLE.iter().flat_map(|v| v.to_le_bytes()));
    assert_eq!(FILTERSIZETABLE + fx.len() as u64, XAFILTERF);
    m.map_bytes(FILTERSIZETABLE, fx, "__data:fx tables");
    let mut dv: Vec<u8> = tables::FXDEFAULT.to_vec();
    dv.extend(tables::DSVOLTAB.iter().flat_map(|v| v.to_le_bytes()));
    assert_eq!(DSVOLTAB, FXDEFAULT + 24);
    assert_eq!(FXDEFAULT + dv.len() as u64, FILTERSIZETABLE);
    m.map_bytes(FXDEFAULT, dv, "__data:fxdefault+dsvoltab");
    m.map_bytes(SNDDEFAULTENVELOPE, tables::SNDDEFAULTENVELOPE.to_vec(), "__data:snddefaultenvelope");
    assert_eq!(AEMS_DATA + tables::AEMS_DATA.len() as u64, FXDEFAULT);
    m.map_bytes(AEMS_DATA, tables::AEMS_DATA.to_vec(), "__data:SNDAEMS table+aemscompinfo");
    m.map(COMMON, COMMON_SIZE, "__common");
    m.map(BSS, BSS_SIZE, "__bss");
    crate::mac::map_shim_globals(m);
    crate::win::sdirectx::map_guids(m);
}

/// Address of voice `i` (`sndgs.f278 + i*0x98`).
pub fn voice_ptr(m: &Mem, i: i64) -> SndPtr {
    m.r64(SNDGS + sndgs::VOICES).wrapping_add((i.cast_unsigned()).wrapping_mul(voice::SIZE))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn globals_at_original_addresses() {
        let mut m = Mem::new();
        map_globals(&mut m);
        assert_eq!(m.r16(SNDSINTBL + 2), tables::SNDSINTBL[1]);
        assert_eq!(m.r8(SNDCENTS + 255), tables::SNDCENTS[255]);
        assert_eq!(m.r32(SNDIRANDSEEDORIG + 20), tables::SNDIRANDSEEDORIG[5]);
        assert_eq!(m.r16(SNDPANTOAZIMUTHTAB + 254), tables::SNDPANTOAZIMUTHTAB[127]);
        for a in
            [SVAREGIONMAP, SNDGS + 0x2ff, SNDIRANDSEED, SNDPPS + 0x707, SNDAZTOSPKR, SNDVOICERESERVED, SNDMUTEX + 7]
        {
            assert!(m.is_mapped(a, 1) && m.r8(a) == 0, "{a:#x}");
        }
        assert!(m.is_mapped(LASTHANDLE, 4));
        m.wi32(LASTHANDLE, -5);
        assert_eq!(m.ri32(LASTHANDLE), -5);
        m.w64(SNDGS + sndgs::VOICES, 0x5000);
        assert_eq!(voice_ptr(&m, 2), 0x5000 + 2 * 0x98);
        assert_eq!(voice_ptr(&m, -1), 0x5000 - 0x98);
    }
}
