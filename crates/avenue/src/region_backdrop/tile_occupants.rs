//! This exists only in Avenue: reads a neighbouring city's saved occupants with the game's own classes, for the
//! region scene ([`av_render::region_scene::TileOccupants`]).
//!
//! A class stream of a save holds one record per object: its size, its checksum and its object id (32 bits up to
//! save version 65, 64 bits after), then the object's own data. Each record is read exactly as the city load reads
//! it, by the class's `read` through a segment input stream that carries the save version, but over the stream's
//! bytes in memory: no city, no occupant manager and no other object of the save is involved. An occupant comes out
//! marked as in no occupant manager and in no renderer.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::rc::Rc;

use av_iface::{OccupantInterface, PersistResourceKey, Serializable, VariantInterface};
use av_lib::db_segment_packed_file::{DBSegmentIStream, SerialRecord};
use av_region::region_tiles::source::{
    CLASS_BUILDING, CLASS_FLORA, CLASS_LOT_BASE_TEXTURE, CLASS_NETWORK, CLASS_NETWORK_PREBUILT, CLASS_PROP,
};

use crate::db_segment::ReadRecord;

/// The newest save version whose object ids are 32 bits wide.
const LAST_32_BIT_ID_VERSION: u32 = 65;

/// The occupant flags of an occupant held by the occupant manager (1) and drawn by the renderer (2).
const IN_MANAGER_AND_RENDERER: u32 = 3;

/// The bytes ahead of an object's data in a record of a save of version `save_version`: size, checksum, object id.
#[must_use]
pub fn record_header_len(save_version: u32) -> usize {
    if save_version <= LAST_32_BIT_ID_VERSION { 12 } else { 16 }
}

/// The ranges of every record of a class stream, header included, in stream order; a record whose size runs past
/// the stream's end, or is too short for its header, ends the list.
#[must_use]
pub fn record_spans(bytes: &[u8], save_version: u32) -> Vec<std::ops::Range<usize>> {
    let header = record_header_len(save_version);
    let mut spans = Vec::new();
    let mut at = 0usize;
    while bytes.len().saturating_sub(at) >= header {
        let Some(size) = bytes.get(at..at + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as usize) else {
            break;
        };
        if size < header || size > bytes.len() - at {
            break;
        }
        spans.push(at..at + size);
        at += size;
    }
    spans
}

/// A fresh occupant of one of the visual classes, as the object that reads itself and as the occupant; `None` for
/// any other class.
fn new_occupant(class_id: u32) -> Option<(Rc<dyn Serializable>, Rc<dyn OccupantInterface>)> {
    fn faces<T: Serializable + OccupantInterface + 'static>(
        object: Rc<T>,
    ) -> Option<(Rc<dyn Serializable>, Rc<dyn OccupantInterface>)> {
        Some((Rc::clone(&object) as Rc<dyn Serializable>, object as Rc<dyn OccupantInterface>))
    }
    match class_id {
        CLASS_BUILDING => faces(crate::building_occupant::BuildingOccupant::new()),
        CLASS_PROP => faces(::av_lib::prop_occupant::PropOccupantObject::new()),
        CLASS_FLORA => faces(::av_sim::flora_occupant::FloraOccupant::new()),
        CLASS_NETWORK => faces(::av_networks::network_occupant_com::NetworkOccupantCom::new()),
        CLASS_NETWORK_PREBUILT => {
            faces(::av_networks::network_occupant_prebuilt_com::NetworkOccupantWithPreBuiltModelCom::new_pre_built())
        }
        CLASS_LOT_BASE_TEXTURE => faces(::av_lib::lot_base_texture_occupant::LotBaseTextureOccupant::new()),
        _ => None,
    }
}

/// Reads every record of the class stream `bytes` of class `class_id`, from a save of version `save_version`, with
/// the class's own `read`, and answers the occupants that read back whole, in stream order. A record that fails to
/// read, or whose class is not a visual occupant class, is left out; the records after it are still read.
#[must_use]
pub fn read_class_stream(class_id: u32, bytes: &[u8], save_version: u32) -> Vec<Rc<dyn OccupantInterface>> {
    let spans = record_spans(bytes, save_version);
    if spans.is_empty() || new_occupant(class_id).is_none() {
        return Vec::new();
    }
    let key = PersistResourceKey { type_id: class_id, group_id: 0, instance_id: 0 };
    let record = ReadRecord::detached(key, bytes.to_vec(), false);
    let stream = DBSegmentIStream::new();
    *stream.record.borrow_mut() = Some(Rc::clone(&record) as Rc<dyn SerialRecord>);
    let version = ::av_lib::property::VariantCom::new();
    version.set_val_uint32(save_version);
    let version: Rc<dyn VariantInterface> = Rc::new(version);
    stream.set_user_data(Some(&version));
    let header = record_header_len(save_version);
    let mut occupants = Vec::with_capacity(spans.len());
    for span in spans {
        let Some((object, occupant)) = new_occupant(class_id) else { continue };
        let body = u32::try_from(span.start + header).unwrap_or(u32::MAX);
        if !record.seek_absolute(body) {
            continue;
        }
        stream.ok.set(true);
        let read = catch_unwind(AssertUnwindSafe(|| object.read(&*stream)));
        if matches!(read, Ok(true)) {
            occupant.set_all_flags(occupant.get_flags() & !IN_MANAGER_AND_RENDERER);
            occupants.push(occupant);
        }
    }
    occupants
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};

    use av_iface::prelude::ctx;
    use av_region::region_tiles::read_tile_source;
    use av_region::region_tiles::source::VISUAL_CLASSES;
    use av_render::model_maker::{KIND_BUILDING, KIND_FLORA, KIND_LOT_BASE_TEXTURE, KIND_NETWORK, KIND_PROP};
    use av_render::region_scene::TileOccupants;

    use super::*;

    /// The 64-bit save the scenarios use, and the 32-bit tutorial city when the game's own region is installed.
    fn saves() -> Vec<PathBuf> {
        // cargo test runs from the package directory.
        let mut saves = vec![Path::new("../../scenarios/fixtures/E2E-Big-City-10y.sc4").to_path_buf()];
        if let Some(home) = std::env::var_os("HOME") {
            saves.push(Path::new(&home).join("Documents/SimCity 4/Regions/Timbuktu/City - Big City Tutorial.sc4"));
        }
        saves.into_iter().filter(|p| p.exists()).collect()
    }

    /// The occupant type each visual class reads back as.
    fn kind_of(class_id: u32) -> u32 {
        match class_id {
            CLASS_BUILDING => KIND_BUILDING,
            CLASS_PROP => KIND_PROP,
            CLASS_FLORA => KIND_FLORA,
            CLASS_NETWORK | CLASS_NETWORK_PREBUILT => KIND_NETWORK,
            CLASS_LOT_BASE_TEXTURE => KIND_LOT_BASE_TEXTURE,
            _ => unreachable!("not a visual class: {class_id:#x}"),
        }
    }

    /// Installs a resource manager that holds no exemplar and the default render properties for the lifetime of the
    /// guard, as `SL::spRM` and `SL::spRenderProperties` are set in the live app even with no city open, and
    /// restores none on drop.
    struct NoExemplars;

    impl NoExemplars {
        fn install() -> Self {
            av_lib::property::set_sp_rm_get_exemplar(Some(Rc::new(|_key, _iid| None)));
            ctx()
                .set_render_properties(Some(av_render::render_properties::RenderProperties::new()
                    as Rc<dyn av_iface::RenderPropertiesInterface>));
            NoExemplars
        }
    }

    impl Drop for NoExemplars {
        fn drop(&mut self) {
            av_lib::property::set_sp_rm_get_exemplar(None);
            ctx().set_render_properties(None);
        }
    }

    /// Behaviour (T4.1): with no city open, every record of every visual class stream of a real save (64-bit ids
    /// and, when installed, the 32-bit tutorial city) reads back through the class's own `read` as an occupant of
    /// the class's type, marked as in no occupant manager and no renderer; the tile holds buildings and roads.
    /// Why: a neighbouring city is drawn from its own saved occupants, read exactly as the city load reads them but
    /// without the city, so nothing of the open city is touched and no record is lost to a misread id width.
    #[test]
    fn occupants_read_without_city() {
        let _no_exemplars = NoExemplars::install();
        for path in saves() {
            assert!(ctx().try_city().is_none(), "no city is open");
            let source = read_tile_source(&path).expect("the save reads");
            for stream in source.class_streams.iter().filter(|s| VISUAL_CLASSES.contains(&s.class_id)) {
                let records = record_spans(&stream.bytes, source.save_version).len();
                let occupants = read_class_stream(stream.class_id, &stream.bytes, source.save_version);
                let what = format!("{} class {:#x}", path.display(), stream.class_id);
                assert!(records > 0, "{what}: the stream holds records");
                assert_eq!(occupants.len(), records, "{what}: every record reads back");
                for occupant in &occupants {
                    assert_eq!(occupant.get_type(), kind_of(stream.class_id), "{what}");
                    assert_eq!(occupant.get_flags() & IN_MANAGER_AND_RENDERER, 0, "{what}");
                }
            }
            let tile = TileOccupants::read(&source, &read_class_stream);
            assert!(tile.counts().buildings > 0, "{}: buildings", path.display());
            assert!(tile.counts().roads > 0, "{}: roads", path.display());
            assert!(ctx().try_city().is_none(), "reading opened no city");
        }
    }

    /// Behaviour: the record header is 12 bytes up to save version 65 and 16 bytes after, and a record whose size
    /// runs past the stream's end ends the list.
    /// Why: saves up to version 65 keep 32-bit object ids; reading one with the 64-bit width shifts every field.
    #[test]
    fn record_spans_follow_the_id_width() {
        let mut bytes = Vec::new();
        for size in [14u32, 12] {
            bytes.extend(size.to_le_bytes());
            bytes.extend(vec![0u8; size as usize - 4]);
        }
        assert_eq!(record_spans(&bytes, 65), [0..14, 14..26]);
        assert_eq!(record_spans(&bytes, 66), Vec::<std::ops::Range<usize>>::new(), "a 14-byte record is too short");
        bytes.extend(99u32.to_le_bytes());
        bytes.extend([0u8; 12]);
        assert_eq!(record_spans(&bytes, 65), [0..14, 14..26], "a record past the end stops the list");
    }
}
