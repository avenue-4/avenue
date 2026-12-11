//! This exists only in Avenue: the saved occupants of a neighbouring city of the region, read with the game's own
//! occupant classes and placed against that city's render-only terrain, so the region scene draws its buildings,
//! roads, props, trees and lot textures with the same model code as the open city's.
//!
//! The occupants are read once, when the tile's first scene is built, and kept by every scene built again for it,
//! together with the overlay managers they were placed into (a placeable object keeps the overlay manager it first
//! added an overlay to); their models are made once per view (zoom, rotation, day or night) the tile is captured for.
//! Nothing is simulated: the occupants join no city, no occupant manager and no renderer, and the save is only read.

use std::cell::RefCell;
use std::rc::Rc;

use av_iface::{ModelInstanceInterface, OccupantInterface};
use av_region::region_tiles::TileSourceData;
use av_region::region_tiles::source::{
    CLASS_BUILDING, CLASS_FLORA, CLASS_LOT_BASE_TEXTURE, CLASS_NETWORK, CLASS_NETWORK_PREBUILT, CLASS_PROP,
    VISUAL_CLASSES,
};

use super::FrameKey;

/// Reads the occupants of one saved class stream with the game's own classes. It is given the class id, the
/// stream's bytes and the save's version (saves up to version 65 keep 32-bit object ids, later ones 64-bit ids), and
/// answers every occupant it could read, in stream order, ready to be placed: in no city and no occupant manager.
pub type OccupantReader = Rc<dyn Fn(u32, &[u8], u32) -> Vec<Rc<dyn OccupantInterface>>>;

thread_local! {
    /// The reader the game installed; without one, tiles draw their terrain only.
    static READER: RefCell<Option<OccupantReader>> = const { RefCell::new(None) };
}

/// Installs the reader tiles read their occupants with (`None` removes it). The occupant classes live in crates
/// above the renderer, so the game hands them in.
pub fn set_occupant_reader(reader: Option<OccupantReader>) {
    READER.with(|r| *r.borrow_mut() = reader);
}

/// The installed occupant reader, if any.
#[must_use]
pub fn occupant_reader() -> Option<OccupantReader> {
    READER.with(|r| r.borrow().clone())
}

/// How many occupants of each kind a tile holds.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct OccupantCounts {
    pub buildings: usize,
    pub props: usize,
    pub flora: usize,
    /// Network pieces, plain and with a prebuilt model (bridges and other prebuilt pieces).
    pub roads: usize,
    pub lot_textures: usize,
}

impl OccupantCounts {
    /// Adds `n` occupants of class `class_id`.
    fn add(&mut self, class_id: u32, n: usize) {
        match class_id {
            CLASS_BUILDING => self.buildings += n,
            CLASS_PROP => self.props += n,
            CLASS_FLORA => self.flora += n,
            CLASS_NETWORK | CLASS_NETWORK_PREBUILT => self.roads += n,
            CLASS_LOT_BASE_TEXTURE => self.lot_textures += n,
            _ => {}
        }
    }

    /// The sum of two counts.
    #[must_use]
    pub fn plus(self, other: OccupantCounts) -> OccupantCounts {
        OccupantCounts {
            buildings: self.buildings + other.buildings,
            props: self.props + other.props,
            flora: self.flora + other.flora,
            roads: self.roads + other.roads,
            lot_textures: self.lot_textures + other.lot_textures,
        }
    }
}

/// The occupants of one tile and the models last made for them.
pub struct TileOccupants {
    occupants: Vec<Rc<dyn OccupantInterface>>,
    /// Per occupant, whether it was read from the prebuilt network piece stream.
    prebuilt: Vec<bool>,
    counts: OccupantCounts,
    /// The view the models were made for, and the models.
    placed: Option<(FrameKey, Vec<Rc<dyn ModelInstanceInterface>>)>,
}

impl TileOccupants {
    /// Reads every visual occupant class stream of `source` with `reader`, in the order the save lists them.
    #[must_use]
    pub fn read(source: &TileSourceData, reader: &dyn Fn(u32, &[u8], u32) -> Vec<Rc<dyn OccupantInterface>>) -> Self {
        let mut occupants = Vec::new();
        let mut prebuilt = Vec::new();
        let mut counts = OccupantCounts::default();
        for stream in source.class_streams.iter().filter(|s| VISUAL_CLASSES.contains(&s.class_id)) {
            let read = reader(stream.class_id, &stream.bytes, source.save_version);
            counts.add(stream.class_id, read.len());
            prebuilt.resize(prebuilt.len() + read.len(), stream.class_id == CLASS_NETWORK_PREBUILT);
            occupants.extend(read);
        }
        TileOccupants { occupants, prebuilt, counts, placed: None }
    }

    /// How many occupants of each kind were read.
    #[must_use]
    pub fn counts(&self) -> OccupantCounts {
        self.counts
    }

    /// The occupants read, in stream order.
    #[must_use]
    pub fn occupants(&self) -> &[Rc<dyn OccupantInterface>] {
        &self.occupants
    }

    /// The models of the view `key`. They are made by `place` the first time and whenever the view changed; the
    /// models of the earlier view are let go first, so every occupant starts from an empty placeable object.
    /// `place` gets the occupants and, for each, whether it is a prebuilt network piece.
    pub fn models_for(
        &mut self,
        key: FrameKey,
        place: impl FnOnce(&[Rc<dyn OccupantInterface>], &[bool]) -> Vec<Rc<dyn ModelInstanceInterface>>,
    ) -> &[Rc<dyn ModelInstanceInterface>] {
        if self.placed.as_ref().is_none_or(|(k, _)| *k != key) {
            self.release_models();
            let models = place(&self.occupants, &self.prebuilt);
            self.placed = Some((key, models));
        }
        self.placed.as_ref().map_or(&[], |(_, models)| models.as_slice())
    }

    /// Lets go of the models made for the last view, and of the shadows and decals they added to the tile, so the next
    /// view places every occupant afresh (on a terrain built again, too).
    pub(super) fn release_models(&mut self) {
        if self.placed.take().is_none() {
            return;
        }
        for occ in &self.occupants {
            if let Some(po) = occ.get_placeable_object() {
                po.remove_all();
            }
        }
    }
}

impl Drop for TileOccupants {
    fn drop(&mut self) {
        self.release_models();
    }
}
