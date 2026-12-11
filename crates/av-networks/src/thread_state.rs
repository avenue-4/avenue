//! This crate's thread-confined globals, gathered in one struct. Each thread that touches one of
//! them gets its own `ThreadState`, the same scope the separate `thread_local!` statics had; every
//! field keeps the `Cell`/`RefCell` and the initial value its static had.

use crate::network_tool::NetworkTypeIds;
use av_scene3d::packed_render_state::PackedRenderStateBits;
use std::cell::Cell;
use std::cell::RefCell;
use std::collections::BTreeSet;

pub(crate) struct ThreadState {
    // fakes (built only with the test fakes, like the module)
    /// The call log of the recording fakes.
    #[cfg(any(test, feature = "fakes"))]
    pub(crate) fakes_log: RefCell<String>,
    /// The names the fakes gave to pointers, by address.
    #[cfg(any(test, feature = "fakes"))]
    pub(crate) names: RefCell<Vec<(usize, String)>>,
    // lot_configuration
    /// `ConvertPropertiesToObjectArray(...)::nPreviousGuid` (static local).
    pub(crate) previous_guid: Cell<u32>,
    // network_occupant
    /// Set of avenue intersection piece ids, starting empty.
    pub(crate) s_avenue_intersection_piece_ids: RefCell<BTreeSet<u32>>,
    // network_tool
    /// The intersection rules, keyed by their u32 id.
    pub(crate) s_intersection_rules:
        RefCell<framework::libcxx::UnorderedMap<u32, crate::network_intersections::IntRule>>,
    /// The per-type identifier block (bytes 8 to 0x24) of each network type info, filled in by reload. Kept beside `with_s_network_type_info` because the struct has no fields for these yet.
    pub(crate) s_network_type_ids: RefCell<[NetworkTypeIds; 13]>,
    /// The override mask of each network type info, copied from the matrix when the rules reload.
    /// Unlike the original game, this is kept beside [`with_s_network_type_info`] because the
    /// struct has no field for it yet.
    pub(crate) s_override_matrix: RefCell<[u32; 13]>,
    // power_line_occupant
    /// Minimum number of Bezier points, treated as unsigned.
    pub(crate) s_min_num_bezier_points: Cell<u32>,
    /// Whether the render state object has been initialised; starts false.
    pub(crate) sb_render_state_object_inited: Cell<bool>,
    /// Demolition cost (64-bit), starts at zero.
    pub(crate) sn_cost_of_demolition: Cell<u64>,
    // power_line_tool
    /// Pole exemplar for each direction mask (bit `1 << Get0To3Direction`), filled by `add_power_pole_info`. 16 entries: one per combination of the four direction bits.
    pub(crate) s_power_pole_for_directions_flag: RefCell<[u32; 16]>,
    // subway_occupant
    /// Set once the subway static tables have been initialised.
    pub(crate) sb_subways_inited: Cell<bool>,
    // underground_connection_occupant
    /// Packed render state for the piece; starts at zero.
    pub(crate) underground_connection_occupant_m_piece_packed_render_state: Cell<u64>,
    /// Whether the piece connections have been initialized.
    pub(crate) sb_piece_connections_inited: Cell<bool>,
    // underground_occupant
    /// Piece depth: 3.0.
    pub(crate) k_piece_depth: Cell<f32>,
    /// Whether the piece depth is used: true.
    pub(crate) k_use_piece_depth: Cell<bool>,
    /// Piece intersection height: 10.0.
    pub(crate) k_piece_intersection_height: Cell<f32>,
    /// Static flag: whether the pieces have been initialised.
    pub(crate) sb_pieces_inited: Cell<bool>,
    /// Packed render state for the piece.
    pub(crate) underground_occupant_m_piece_packed_render_state: Cell<PackedRenderStateBits>,
}

thread_local! {
    pub(crate) static THREAD_STATE: ThreadState = {
        ThreadState {
            #[cfg(any(test, feature = "fakes"))]
            fakes_log: RefCell::new(String::new()),
            #[cfg(any(test, feature = "fakes"))]
            names: RefCell::new(Vec::new()),
            previous_guid: Cell::new(0),
            s_avenue_intersection_piece_ids: RefCell::new(BTreeSet::new()),
            s_intersection_rules: RefCell::new(framework::libcxx::UnorderedMap::new()),
            s_network_type_ids: RefCell::new([NetworkTypeIds::ZERO; 13]),
            s_override_matrix: RefCell::new([0; 13]),
            s_min_num_bezier_points: Cell::new(0),
            sb_render_state_object_inited: Cell::new(false),
            sn_cost_of_demolition: Cell::new(0),
            s_power_pole_for_directions_flag: RefCell::new([0; 16]),
            sb_subways_inited: Cell::new(false),
            underground_connection_occupant_m_piece_packed_render_state: Cell::new(0),
            sb_piece_connections_inited: Cell::new(false),
            k_piece_depth: Cell::new(3.0),
            k_use_piece_depth: Cell::new(true),
            k_piece_intersection_height: Cell::new(10.0),
            sb_pieces_inited: Cell::new(false),
            underground_occupant_m_piece_packed_render_state: Cell::new(PackedRenderStateBits::default()),
        }
    };
}
