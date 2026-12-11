//! Pipe connection of a building: an underground connection occupant that only supplies the pipe type.
//! The shared slots live in the base in `underground_connection_occupant.rs`.

use std::rc::Rc;

use av_iface::*;

use crate::underground_connection_occupant::UndergroundConnectionOccupant;

/// Reports the class and interface IDs through the type accessors, along with the sort value.
pub const CLSID_PIPE_CONNECTION_OCCUPANT: u32 = 0xea0a_5acf;
/// Returns the network occupant interface ID for pipes.
pub const IID_PIPE_NETWORK_OCCUPANT: u32 = 0x49c0_5b9f;
/// O IID que `QueryOccupantInterface` pede ao ocupante de rede (UndergroundOccupant).
pub const IID_UNDERGROUND_OCCUPANT: u32 = 0x4a10_afc2;

/// PipeConnectionOccupant.
pub struct PipeConnectionOccupant {
    pub base: UndergroundConnectionOccupant,
}

/// Init stores the occupant type, which is the pipe type constant below.
pub const PIPE_CONNECTION_OCCUPANT_TYPE: u32 = 0x2a18_3167;
/// Custom geometry info block for the pipe, passed to the base init; its layout is defined there.
pub const CUSTOM_GEOMETRY_INFO: u64 = 0x1_00b0_7cf0;

/// Teardown is handled by the base's drop; the pipe type has no Drop of its own.
impl PipeConnectionOccupant {
    /// Sets the occupant type to the pipe type constant and initialises the base with the pipe class ID and the custom geometry info.
    pub fn init(&self) -> bool {
        self.base.occupant_type_set(PIPE_CONNECTION_OCCUPANT_TYPE);
        self.base.occ.set_type(PIPE_CONNECTION_OCCUPANT_TYPE);
        self.base.init_with(
            CLSID_PIPE_CONNECTION_OCCUPANT,
            Rc::new(crate::underground_connection_occupant::pipe_custom_geometry_info()),
            IID_PIPE_NETWORK_OCCUPANT,
            self.get_network_type(),
        )
    }

    /// Shutdown is delegated to the base.
    pub fn shutdown(&self) -> bool {
        self.base.shutdown()
    }

    pub fn get_gzclsid(&self) -> u32 {
        CLSID_PIPE_CONNECTION_OCCUPANT
    }

    pub fn get_gziid(&self) -> u32 {
        CLSID_PIPE_CONNECTION_OCCUPANT
    }

    pub fn get_network_occupant_gziid(&self) -> u32 {
        IID_PIPE_NETWORK_OCCUPANT
    }

    /// Returns 4, the network type code for pipes.
    pub fn get_network_type(&self) -> u32 {
        4
    }

    /// The sort value is the pipe class ID `0xea0a5acf`.
    pub fn get_sort_value(&self, v: &mut u32) {
        *v = CLSID_PIPE_CONNECTION_OCCUPANT;
    }

    /// The occupant as an underground piece when it is a run of pipe; `None` for anything else.
    pub fn query_occupant_interface(
        &self,
        occ: &dyn OccupantInterface,
    ) -> Option<Rc<dyn crate::underground_connection_occupant::UndergroundOccupantVirtuals>> {
        query_occupant_interface_by(occ, av_iface::UndergroundPieceKind::Pipe)
    }
}

/// Shared body of the pipe and subway queries: the occupant as an underground piece when it is a piece of `kind` (a run of pipe or of subway tunnel), None for anything else.
pub fn query_occupant_interface_by(
    occ: &dyn OccupantInterface,
    kind: av_iface::UndergroundPieceKind,
) -> Option<Rc<dyn crate::underground_connection_occupant::UndergroundOccupantVirtuals>> {
    if occ.underground_piece_kind() != Some(kind) {
        return None;
    }
    occ.as_underground_occupant()
}

/// The pipe connection keeps everything in the underground connection base.
impl av_iface::world_translate::WorldTranslate for PipeConnectionOccupant {
    fn translate_world(&self, dx_cells: i32, dz_cells: i32) {
        self.base.translate_world(dx_cells, dz_cells);
    }
}
