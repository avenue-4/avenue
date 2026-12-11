//! The constant answers of this occupant are defined here; the struct has no members of its own yet.
//! `query_occupant_interface` and the remaining methods come from the underground occupant base.

/// The class/interface id the occupant answers with (`0xca15ed6b`, -904532629).
pub const SUBWAY_CONNECTION_OCCUPANT_ID: u32 = 0xca15_ed6b;
/// `GetNetworkOccupantIID`'s answer (`0xca16374f`, -904513713).
pub const SUBWAY_CONNECTION_NETWORK_OCCUPANT_IID: u32 = 0xca16_374f;
/// Init writes the occupant type at offset 0x48 (`-1978429046`).
pub const SUBWAY_CONNECTION_OCCUPANT_TYPE: u32 = 0x8a13_918a;
/// The custom geometry info block passed to the base init; its layout is described there.
pub const CUSTOM_GEOMETRY_INFO: u64 = 0x1_00b0_7ea0;

/// The subway connection occupant is an underground connection occupant with nothing of its own (same size as the base, 0x300 bytes).
/// The destructor only drops `base`.
#[derive(Default)]
pub struct SubwayConnectionOccupant {
    pub base: crate::underground_connection_occupant::UndergroundConnectionOccupant,
}

impl SubwayConnectionOccupant {
    /// Builds the underground connection occupant base, then sets the class's six vtable pointers.
    pub fn new() -> Self {
        Self { base: crate::underground_connection_occupant::UndergroundConnectionOccupant::new() }
    }

    /// Sets the occupant type at offset 0x48 to 0x8a13918a, then calls the base init with class id 0xca15ed6b and the custom geometry info.
    pub fn init(&self) -> bool {
        self.base.occupant_type_set(SUBWAY_CONNECTION_OCCUPANT_TYPE);
        self.base.occ.set_type(SUBWAY_CONNECTION_OCCUPANT_TYPE);
        self.base.init_with(
            SUBWAY_CONNECTION_OCCUPANT_ID,
            std::rc::Rc::new(crate::underground_connection_occupant::subway_custom_geometry_info()),
            SUBWAY_CONNECTION_NETWORK_OCCUPANT_IID,
            self.get_network_type(),
        )
    }

    /// Shuts down by delegating to the base's shutdown.
    pub fn shutdown(&self) -> bool {
        self.base.shutdown()
    }

    /// Returns the class id 0xca15ed6b.
    pub fn get_gzclsid(&self) -> u32 {
        SUBWAY_CONNECTION_OCCUPANT_ID
    }

    /// Returns the interface id 0xca15ed6b.
    pub fn get_gziid(&self) -> u32 {
        SUBWAY_CONNECTION_OCCUPANT_ID
    }

    /// Returns the network occupant interface id 0xca16374f.
    pub fn get_network_occupant_gziid(&self) -> u32 {
        SUBWAY_CONNECTION_NETWORK_OCCUPANT_IID
    }

    /// Returns network type 7, subway.
    pub fn get_network_type(&self) -> u32 {
        7
    }

    /// Always writes 0xca15ed6b as the sort value.
    pub fn get_sort_value(&self, out: &mut u32) {
        *out = SUBWAY_CONNECTION_OCCUPANT_ID;
    }

    /// The occupant as an underground piece when it is a run of subway tunnel; `None` for anything else.
    pub fn query_occupant_interface(
        &self,
        occ: &dyn av_iface::OccupantInterface,
    ) -> Option<std::rc::Rc<dyn crate::underground_connection_occupant::UndergroundOccupantVirtuals>> {
        crate::pipe_connection_occupant::query_occupant_interface_by(occ, av_iface::UndergroundPieceKind::Subway)
    }
}

/// The subway connection keeps everything in the underground connection base.
impl av_iface::world_translate::WorldTranslate for SubwayConnectionOccupant {
    fn translate_world(&self, dx_cells: i32, dz_cells: i32) {
        self.base.translate_world(dx_cells, dz_cells);
    }
}
