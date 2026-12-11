//! source/snd/dev/win: the `DirectSound` driver (on Mac it runs over the shim in `mac/`).

pub mod sd3dpos;
pub mod sddynrv;
pub mod sdfxinit;
pub mod sdfxlev;
pub mod sdgetcf;
pub mod sdhipass;
pub mod sdirectx;
pub mod sdlowpas;
pub mod sdpitch;
pub mod sdpktply;
pub mod sdplay;
pub mod sdresolv;
pub mod sdriver;
pub mod sdsarv;
pub mod sdtimmul;
pub mod sdvol;
pub mod sfdsrv;
pub mod sgcpuid;
pub mod smutex;

use std::sync::Once;

/// Registers the driver functions the library reaches through stored pointers (once).
pub fn register() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        use crate::dispatch::{
            DRV_GETFRAME, DRV_INIT, DRV_OVER, DRV_SET_INT, DRV_SET3DPOS, DRV_SETFX, DRV_STOP, FILTER,
        };
        DRV_SET_INT.register(sddynrv::ADDR_DYNRVSETTIMEMULT, sddynrv::sfilter_dynrvsettimemult);
        DRV_GETFRAME.register(sddynrv::ADDR_DYNRVGETFRAME, |s, n| sddynrv::sfilter_dynrvgetframe(s, n));
        DRV_INIT.register(sddynrv::ADDR_DYNRVINIT, sddynrv::sfilter_dynrvinit);
        DRV_STOP.register(sddynrv::ADDR_DYNRVSTOP, sddynrv::sfilter_dynrvstop);
        DRV_SET_INT.register(sddynrv::ADDR_DYNRVSETLOWPASS, sddynrv::sfilter_dynrvsetlowpass);
        DRV_SET_INT.register(sddynrv::ADDR_DYNRVSETHIGHPASS, sddynrv::sfilter_dynrvsethighpass);
        // sdsarv.c
        DRV_SET_INT.register(sdsarv::ADDR_SARVSETPITCH, sdsarv::sfilter_sarvsetpitch);
        DRV_SET_INT.register(sdsarv::ADDR_SARVSETTIMEMULT, sdsarv::sfilter_sarvsettimemult);
        DRV_SET_INT.register(sdsarv::ADDR_SARVSETLOWPASS, sdsarv::sfilter_sarvsetlowpass);
        DRV_SET_INT.register(sdsarv::ADDR_SARVSETHIGHPASS, sdsarv::sfilter_sarvsethighpass);
        DRV_SET3DPOS.register(sdsarv::ADDR_SARVSET3DPOS, sdsarv::sfilter_sarvset3dpos);
        DRV_SET_INT.register(sdsarv::ADDR_SARVSETFX, sdsarv::sfilter_sarvsetfx);
        DRV_GETFRAME.register(sdsarv::ADDR_SARVGETFRAME, sdsarv::sfilter_sarvgetframe);
        DRV_INIT.register(sdsarv::ADDR_SARVINIT, sdsarv::sfilter_sarvinit);
        DRV_STOP.register(sdsarv::ADDR_SARVSTOP, sdsarv::sfilter_sarvstop);
        // sfdsrv.c
        DRV_SET_INT.register(sfdsrv::ADDR_DSRVSETLATENCY, sfdsrv::sfilter_dsrvsetlatency);
        DRV_SET3DPOS.register(sfdsrv::ADDR_DSRVSET3DPOS, sfdsrv::sfilter_dsrvset3dpos);
        DRV_SET_INT.register(sfdsrv::ADDR_DSRVSETFX, sfdsrv::sfilter_dsrvsetfx);
        DRV_SET_INT.register(sfdsrv::ADDR_DSRVSETPITCH, sfdsrv::sfilter_dsrvsetpitch);
        DRV_GETFRAME.register(sfdsrv::ADDR_DSRVGETFRAME, sfdsrv::sfilter_dsrvgetframe);
        DRV_OVER.register(sfdsrv::ADDR_DSRVOVER, sfdsrv::sfilter_dsrvover);
        DRV_GETFRAME.register(sfdsrv::ADDR_DSRVBUFFERABLE, sfdsrv::sfilter_dsrvbufferable);
        FILTER.register(sfdsrv::ADDR_DSRV, sfdsrv::sfilter_dsrv);
        DRV_INIT.register(sfdsrv::ADDR_DSRVINIT, sfdsrv::sfilter_dsrvinit);
        DRV_STOP.register(sfdsrv::ADDR_DSRVSTOP, sfdsrv::sfilter_dsrvstop);
        // sdfxinit.c
        DRV_SETFX.register(sdfxinit::ADDR_SNDDRV_SETFX, sdfxinit::snddrv_setfx);
    });
}
