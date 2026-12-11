//! `HitMan` with the game layer's sems, as the shipped game runs it.
//! Observed in the shipped game:
//! - Sem manager init asks `HitMan` for the two default sems, then registers the 3D-effects sem on `SEM_3D_EFFECTS`, removes `SEM_2D_DEFAULT`, registers the 2D emanation model on `SEM_2D_DEFAULT`, removes `SEM_3D_DEFAULT`, and registers the 3D emanation model on `SEM_3D_DEFAULT`. Lookups for those three ids then returned the game's objects.
//! - Autoplay of three sounds, tied to the 2D default, 3D default and 3D effects sems, called each game sem's volume/pan update exactly four times, all within the Play sequence (pause/play, register set, patch update, note on), and never again over roughly 190 seconds.
//! - The hit-test volume/pan updates, register get/set, pause, and ducking-map operations were never reached in the whole session, and the sem slot on `HitMan` stayed null throughout (never written).
//!   The game sems here only count: their math (the sound manager's master volume, the listener's zoom distances) belongs to the game layer.

// The helper module is shared with the other test files by path.
#[allow(clippy::duplicate_mod)]
#[path = "hitman_common.rs"]
mod common;

use framework::object::RoleLookup as _;

use std::cell::Cell;
use std::rc::Rc;

use common::*;
use sound::com::thin;
use sound::hitman::ini::HitIniFile;
use sound::hitman::sem::{HitSemInterface, SEM_2D_DEFAULT, SEM_3D_DEFAULT};
use sound::interfaces::*;
use sound::{ids, property_set, resources};

/// The 3D-effects sem id the game layer adds (AudioEmanationModel3DEffects).
const SEM_3D_EFFECTS: u32 = 0x0A63_A543;

/// A game-layer sem that counts its calls.
struct GameSem {
    id: u32,
    update_vol_pan: Cell<u32>,
    configure_channel: Cell<u32>,
}

impl GameSem {
    fn new(id: u32) -> Rc<Self> {
        Rc::new(GameSem { id, update_vol_pan: Cell::new(0), configure_channel: Cell::new(0) })
    }
}

impl HitSemInterface for GameSem {
    fn get_id(&self) -> u32 {
        self.id
    }
    fn get_name(&self) -> String {
        format!("game sem {:08x}", self.id)
    }
    fn update_vol_pan(&self, _src: &Rc<dyn SndRegisterSet>, _dst: &Rc<dyn SndRegisterSet>) -> bool {
        self.update_vol_pan.set(self.update_vol_pan.get() + 1);
        true
    }
    fn configure_channel(&self, _src: &Rc<dyn SndRegisterSet>, _dst: &Rc<dyn SndRegisterSet>) -> bool {
        self.configure_channel.set(self.configure_channel.get() + 1);
        true
    }
}

fn ini_bytes() -> Option<Vec<u8>> {
    let (t, g, i) = ids::KEY_SOUND_INI;
    resources::read_record(&resources::key(t, g, i))
}

/// setup + game data + the INI applied (`EnumDefaultEntries`).
fn boot_with_ini() -> Option<Env> {
    let env = setup();
    load_game_data()?;
    let ini = HitIniFile::new(&ini_bytes().expect("sound INI record"));
    assert!(ini.enum_default_entries());
    Some(env)
}

fn same(a: Option<&Rc<dyn HitSemInterface>>, b: &Rc<GameSem>) -> bool {
    a.is_some_and(|a| thin(a) == thin(b))
}

#[test]
fn game_layer_sems_replace_the_defaults_and_drive_the_tracks() {
    let Some(env) = boot_with_ini() else { return };
    if property_set::codec().is_none() {
        println!("NOTE: no property-set codec (hitres) installed: the track definitions cannot be read; skipped");
        return;
    }
    let hm = &env.hm;

    // Before the game layer: HitMan's own two sems, nothing under 0x0A63A543,
    // and no global register set behind the register lookup (it is NULL in the
    // original; the port answers 0).
    assert!(hm.get_sem(SEM_2D_DEFAULT).is_some_and(|s| s.get_name() == "2D default"));
    assert!(hm.get_sem(SEM_3D_DEFAULT).is_some_and(|s| s.get_name() == "3D default"));
    assert!(hm.get_sem(SEM_3D_EFFECTS).is_none());
    assert_eq!(hm.get_register_val(-5333541), 0);

    // Sem manager init, in the order the shipped game performed it.
    let (fx, s2, s3) = (GameSem::new(SEM_3D_EFFECTS), GameSem::new(SEM_2D_DEFAULT), GameSem::new(SEM_3D_DEFAULT));
    assert!(hm.register_sem(fx.clone()));
    assert!(hm.remove_sem(SEM_2D_DEFAULT));
    assert!(hm.register_sem(s2.clone()));
    assert!(hm.remove_sem(SEM_3D_DEFAULT));
    assert!(hm.register_sem(s3.clone()));
    assert!(same(hm.get_sem(SEM_2D_DEFAULT).as_ref(), &s2));
    assert!(same(hm.get_sem(SEM_3D_DEFAULT).as_ref(), &s3));
    assert!(same(hm.get_sem(SEM_3D_EFFECTS).as_ref(), &fx));

    for (track, sem) in [(0x4C08_D8C4u32, &s2), (0x2A5C_3FC7, &s3), (0xEA76_214F, &fx)] {
        // The sounds SndAutoPlay made here are tracks (cHitSegmentTrackCreator).
        let snd = env.mgr.get_sound(track, 0, None, ids::IID_IGZSND).and_then(|f| f.role::<dyn SndInterface>());
        assert!(snd.is_some_and(|s| s.clone().by_id(ids::IID_IHITTRACKPLAYER).is_some()), "{track:08x} is not a track");
        let before = sem.update_vol_pan.get();
        assert!(env.mgr.snd_auto_play(track), "SndAutoPlay({track:08x})");
        assert_eq!(sem.update_vol_pan.get() - before, 4, "UpdateVolPan calls inside Play of {track:08x}");
        run_ticks(&env, 100, 20);
        assert_eq!(sem.update_vol_pan.get() - before, 4, "UpdateVolPan calls after Play of {track:08x}");
        let errors = take_errors();
        assert!(errors.is_empty(), "{track:08x}: {errors:?}");
        let _ = take_log();
    }
    assert_eq!(hm.get_register_val(-5333541), 0);
}
