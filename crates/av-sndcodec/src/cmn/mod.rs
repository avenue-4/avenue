//! source/snd/dev/cmn: the platform-independent core of the library. Module names are the
//! original file names (lower case).

#[cfg(test)]
mod s08_controls_tests;
pub mod saems;
pub mod saemsamb;
pub mod saemsbnk;
pub mod saemsstr;
pub mod saetoxyz;
pub mod salloc;
pub mod satospkr;
pub mod sbadd;
pub mod sballoc;
pub mod sbhdrcpy;
pub mod sbhdrsze;
pub mod sbplay;
pub mod sbremove;
pub mod sbvalid;
pub mod scalcfx;
pub mod sclcptch;
pub mod sclnt100;
pub mod sctrldry;
pub mod seffect;
pub mod sexithndl;
pub mod sfxlevel;
pub mod sgetdata;
pub mod sgettag;
pub mod slib;
pub mod slinklst;
pub mod smasterv;
pub mod smath64;
pub mod smemhigh;
pub mod smemman;
pub mod sndi_cos;
pub mod sndi_findprime;
pub mod sndi_mult16;
pub mod sndi_root1x;
pub mod sndi_sin;
pub mod sover;
pub mod spantoaz;
pub mod spatkey;
pub mod spktctoh;
pub mod spktplay;
pub mod splysdef;
pub mod srandom;
pub mod srender;
pub mod srrange;
pub mod sserver;
pub mod ssine;
pub mod sst;
pub mod sstgetrp;
pub mod sstop;
pub mod sstopall;
pub mod sstrstat;
pub mod ssysinit;
pub mod stagpat;
pub mod stimerem;
pub mod stpparse;

/// Registers the functions of this directory that the library reaches through a stored pointer,
/// once.
pub fn register() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        crate::dispatch::BANK_REMOVE.register(sbremove::ADDR_BANKREMOVE, sbremove::snd_bankremove);
        saems::register();
        crate::dispatch::AEMS_PLAYER.register(saemsbnk::ADDR_UPDATEPLAYERBANK, saemsbnk::sndaemsi_updateplayerbank);
    });
}
