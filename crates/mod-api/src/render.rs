//! Render hints: typed, bounded requests a mod makes about how the game draws and paces the city.
//!
//! This layer exists only in Avenue; the original game has no mod API. A hint never reaches the
//! renderer as the mod wrote it. The host first runs [`RenderHint::clamped`], which refuses a value that is not a
//! number and pulls every other value into the safe range below, so no mod can ask for NaN, a negative size or a
//! pool that would run the game out of memory. The ranges are host safety bounds, not constants of the original.

use std::ops::RangeInclusive;

/// The distance at which vehicles fade, in world metres.
pub const VEHICLE_FADE_DISTANCE: RangeInclusive<f32> = 100.0..=4000.0;
/// The most automata vehicles the traffic simulation may keep at once.
pub const MAX_AUTOMATA_VEHICLES: RangeInclusive<u32> = 50..=4000;
/// The texture pool, in MiB.
pub const TEXTURE_POOL_MB: RangeInclusive<u32> = 256..=4096;
/// The label (text) cache, in MiB.
pub const LABEL_CACHE_MB: RangeInclusive<u32> = 1..=256;
/// The bias added to the level of detail picked for a zoom level.
pub const ZOOM_LOD_BIAS: RangeInclusive<i8> = -2..=2;
/// The strength of the contrast-adaptive sharpening pass, in percent; 0 turns it off.
pub const CAS_STRENGTH: RangeInclusive<u8> = 0..=100;
/// The anisotropic filtering level of the city's textures; only the powers of two in it are used.
pub const ANISOTROPY: RangeInclusive<u8> = 1..=16;

/// One hint. A later hint of the same kind replaces the earlier one.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum RenderHint {
    /// The distance at which vehicles fade, in world metres ([`VEHICLE_FADE_DISTANCE`]).
    VehicleFadeDistance(f32),
    /// The most automata vehicles at once ([`MAX_AUTOMATA_VEHICLES`]).
    MaxAutomataVehicles(u32),
    /// The texture pool, in MiB ([`TEXTURE_POOL_MB`]).
    TexturePoolMb(u32),
    /// The label cache, in MiB ([`LABEL_CACHE_MB`]).
    LabelCacheMb(u32),
    /// Pause the simulation while the view scrolls.
    PauseSimOnScroll(bool),
    /// The bias added to the zoom's level of detail ([`ZOOM_LOD_BIAS`]).
    ZoomLodBias(i8),
    /// API 1.1: the strength of the sharpening pass, in percent ([`CAS_STRENGTH`]; 0 is off).
    CasStrength(u8),
    /// API 1.1: the anisotropic filtering level ([`ANISOTROPY`]), snapped down to a power of two.
    Anisotropy(u8),
}

/// The kinds of hint, one per variant of [`RenderHint`].
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
pub enum RenderHintKind {
    VehicleFadeDistance,
    MaxAutomataVehicles,
    TexturePoolMb,
    LabelCacheMb,
    PauseSimOnScroll,
    ZoomLodBias,
    CasStrength,
    Anisotropy,
}

impl RenderHintKind {
    /// Every kind once, in the order of [`RenderHint`]'s variants.
    pub const ALL: [RenderHintKind; 8] = [
        RenderHintKind::VehicleFadeDistance,
        RenderHintKind::MaxAutomataVehicles,
        RenderHintKind::TexturePoolMb,
        RenderHintKind::LabelCacheMb,
        RenderHintKind::PauseSimOnScroll,
        RenderHintKind::ZoomLodBias,
        RenderHintKind::CasStrength,
        RenderHintKind::Anisotropy,
    ];
}

fn clamp<T: PartialOrd + Copy>(value: T, range: &RangeInclusive<T>) -> T {
    if value < *range.start() {
        *range.start()
    } else if value > *range.end() {
        *range.end()
    } else {
        value
    }
}

impl RenderHint {
    /// The hint the host applies: `None` when the value is not a number (NaN or infinite), otherwise the value
    /// pulled into its kind's safe range.
    #[must_use]
    pub fn clamped(self) -> Option<RenderHint> {
        Some(match self {
            RenderHint::VehicleFadeDistance(metres) => {
                if !metres.is_finite() {
                    return None;
                }
                RenderHint::VehicleFadeDistance(clamp(metres, &VEHICLE_FADE_DISTANCE))
            }
            RenderHint::MaxAutomataVehicles(count) => {
                RenderHint::MaxAutomataVehicles(clamp(count, &MAX_AUTOMATA_VEHICLES))
            }
            RenderHint::TexturePoolMb(mib) => RenderHint::TexturePoolMb(clamp(mib, &TEXTURE_POOL_MB)),
            RenderHint::LabelCacheMb(mib) => RenderHint::LabelCacheMb(clamp(mib, &LABEL_CACHE_MB)),
            RenderHint::PauseSimOnScroll(on) => RenderHint::PauseSimOnScroll(on),
            RenderHint::ZoomLodBias(bias) => RenderHint::ZoomLodBias(clamp(bias, &ZOOM_LOD_BIAS)),
            RenderHint::CasStrength(percent) => RenderHint::CasStrength(clamp(percent, &CAS_STRENGTH)),
            RenderHint::Anisotropy(level) => {
                // The highest power of two that is not above the level.
                let level = clamp(level, &ANISOTROPY);
                RenderHint::Anisotropy(1 << level.ilog2())
            }
        })
    }

    #[must_use]
    pub const fn kind(self) -> RenderHintKind {
        match self {
            RenderHint::VehicleFadeDistance(_) => RenderHintKind::VehicleFadeDistance,
            RenderHint::MaxAutomataVehicles(_) => RenderHintKind::MaxAutomataVehicles,
            RenderHint::TexturePoolMb(_) => RenderHintKind::TexturePoolMb,
            RenderHint::LabelCacheMb(_) => RenderHintKind::LabelCacheMb,
            RenderHint::PauseSimOnScroll(_) => RenderHintKind::PauseSimOnScroll,
            RenderHint::ZoomLodBias(_) => RenderHintKind::ZoomLodBias,
            RenderHint::CasStrength(_) => RenderHintKind::CasStrength,
            RenderHint::Anisotropy(_) => RenderHintKind::Anisotropy,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_value_that_is_not_a_number_is_refused() {
        assert_eq!(RenderHint::VehicleFadeDistance(f32::NAN).clamped(), None);
        assert_eq!(RenderHint::VehicleFadeDistance(f32::INFINITY).clamped(), None);
        assert_eq!(RenderHint::VehicleFadeDistance(f32::NEG_INFINITY).clamped(), None);
    }

    #[test]
    fn every_value_is_pulled_into_its_safe_range() {
        let cases = [
            (RenderHint::VehicleFadeDistance(-5.0), RenderHint::VehicleFadeDistance(100.0)),
            (RenderHint::VehicleFadeDistance(1e9), RenderHint::VehicleFadeDistance(4000.0)),
            (RenderHint::VehicleFadeDistance(250.0), RenderHint::VehicleFadeDistance(250.0)),
            (RenderHint::MaxAutomataVehicles(0), RenderHint::MaxAutomataVehicles(50)),
            (RenderHint::MaxAutomataVehicles(u32::MAX), RenderHint::MaxAutomataVehicles(4000)),
            (RenderHint::TexturePoolMb(0), RenderHint::TexturePoolMb(256)),
            (RenderHint::TexturePoolMb(1 << 20), RenderHint::TexturePoolMb(4096)),
            (RenderHint::TexturePoolMb(1024), RenderHint::TexturePoolMb(1024)),
            (RenderHint::LabelCacheMb(0), RenderHint::LabelCacheMb(1)),
            (RenderHint::LabelCacheMb(100_000), RenderHint::LabelCacheMb(256)),
            (RenderHint::PauseSimOnScroll(true), RenderHint::PauseSimOnScroll(true)),
            (RenderHint::ZoomLodBias(i8::MIN), RenderHint::ZoomLodBias(-2)),
            (RenderHint::ZoomLodBias(i8::MAX), RenderHint::ZoomLodBias(2)),
            (RenderHint::ZoomLodBias(1), RenderHint::ZoomLodBias(1)),
        ];
        for (asked, applied) in cases {
            assert_eq!(asked.clamped(), Some(applied), "{asked:?}");
            assert_eq!(asked.kind(), applied.kind());
        }
    }

    /// Behaviour: an anisotropy level is snapped down to a power of two within 1..=16; 0 becomes 1.
    /// Why: the sampler only takes 1, 2, 4, 8 or 16, and a mod must not be able to ask for more than the renderer
    /// supports.
    #[test]
    fn anisotropy_hint_is_snapped_to_power_of_two() {
        let cases = [(0, 1), (1, 1), (2, 2), (3, 2), (4, 4), (5, 4), (7, 4), (8, 8), (15, 8), (16, 16), (17, 16)];
        for (asked, applied) in cases {
            assert_eq!(RenderHint::Anisotropy(asked).clamped(), Some(RenderHint::Anisotropy(applied)), "{asked}");
        }
        assert_eq!(RenderHint::Anisotropy(u8::MAX).clamped(), Some(RenderHint::Anisotropy(16)));
        assert_eq!(RenderHint::Anisotropy(5).kind(), RenderHintKind::Anisotropy);
    }

    /// Behaviour: a sharpening strength is pulled into 0..=100 percent; 0 turns sharpening off.
    #[test]
    fn cas_strength_is_a_percentage() {
        assert_eq!(RenderHint::CasStrength(0).clamped(), Some(RenderHint::CasStrength(0)));
        assert_eq!(RenderHint::CasStrength(35).clamped(), Some(RenderHint::CasStrength(35)));
        assert_eq!(RenderHint::CasStrength(100).clamped(), Some(RenderHint::CasStrength(100)));
        assert_eq!(RenderHint::CasStrength(101).clamped(), Some(RenderHint::CasStrength(100)));
        assert_eq!(RenderHint::CasStrength(u8::MAX).clamped(), Some(RenderHint::CasStrength(100)));
        assert_eq!(RenderHint::CasStrength(9).kind(), RenderHintKind::CasStrength);
    }

    /// Behaviour: every hint has a kind of its own, in `RenderHintKind::ALL`.
    /// Why: a host keeps the latest hint per kind, so two variants that shared a kind would overwrite each other.
    #[test]
    fn every_hint_has_its_own_kind() {
        let one_of_each = [
            RenderHint::VehicleFadeDistance(250.0),
            RenderHint::MaxAutomataVehicles(900),
            RenderHint::TexturePoolMb(1024),
            RenderHint::LabelCacheMb(32),
            RenderHint::PauseSimOnScroll(true),
            RenderHint::ZoomLodBias(1),
            RenderHint::CasStrength(35),
            RenderHint::Anisotropy(8),
        ];
        let kinds: Vec<RenderHintKind> = one_of_each.iter().map(|hint| hint.kind()).collect();
        assert_eq!(kinds, RenderHintKind::ALL);
    }
}
