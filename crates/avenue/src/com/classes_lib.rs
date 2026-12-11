//! COMDirector factories for the classes of this group (card J1-F-lib). Same format as
//! `classes.rs`: `CLSID => com_factory!(<port's ctor>)`. Each ctor is the original's `COM_Create<Class>`
//! (`new` with count 0); the class's interface lookup is in `av_lib`.

use framework::class_registry::ClassObjectFactory;

use crate::com_factory;

pub fn factory(clsid: u32) -> Option<ClassObjectFactory> {
    Some(match clsid {
        // Factory for the demand COM object.
        0x8990c12d => com_factory!(::av_lib::demand::Demand::gzcom_create()),
        // Factory for the occupant COM object.
        0xa9bc9ab6 => com_factory!(::av_lib::occupant::OccupantObject::new()),
        // Factory for the prop occupant COM object.
        0x2977aa47 => com_factory!(::av_lib::prop_occupant::PropOccupantObject::new()),
        // Factory for the terrain decal prop occupant COM object.
        0x2977aa48 => com_factory!(::av_lib::prop_occupant::TerrainDecalObject::new()),
        // Factory for the visual effect prop occupant COM object.
        0x2977aa49 => com_factory!(::av_lib::prop_occupant::VisualEffectObject::new()),
        // Factory for the automata controller prop occupant COM object.
        0x2a4017a0 => com_factory!(::av_lib::prop_occupant::AutomataControllerObject::new()),
        // Factory for the burnt building prop occupant COM object.
        0xc9efb016 => com_factory!(::av_lib::prop_occupant::BurntBuildingObject::new()),
        // TextDecalOccupant: COM_CreateTextDecalOccupant.
        0x8b79c707 => com_factory!(::av_lib::text_decal_occupant::TextDecalOccupantObject::new()),
        0xab72fbb3 => com_factory!(::av_lib::signpost_occupant::SignpostOccupantObject::new()),
        // Each occupant filter class has its own create function.
        0xa9c74dc9 => com_factory!(::av_lib::occupant_filter::OccupantFilter::gzcom_create()),
        0xc9c75eae => com_factory!(::av_lib::occupant_filter::DefaultOccupantFilter::gzcom_create()),
        0xe9c75ed1 => com_factory!(::av_lib::occupant_filter::OccupantTypeFilter::gzcom_create()),
        0xe9c75ee8 => com_factory!(::av_lib::occupant_filter::OccupantTypesFilter::gzcom_create()),
        0xaa25cb90 => com_factory!(::av_lib::occupant_filter::OccupantTypesFilterHashed::gzcom_create()),
        0x8a7a1c2c => com_factory!(::av_lib::occupant_filter::RealisticOccupantFilter::gzcom_create()),
        0xeac3a3d2 => com_factory!(::av_lib::occupant_filter::NetworkOccupantFilter::gzcom_create()),
        0xaac3c01d => com_factory!(::av_lib::occupant_filter::ViewLevelOccupantFilter::gzcom_create()),
        0x0bceb6c2 => com_factory!(::av_lib::occupant_filter::StringSpecificationOccupantFilter::gzcom_create()),
        // Factory for the pylon occupant COM object.
        0x49b6d69b => com_factory!(::av_lib::pylon_occupant_com::PylonOccupantObject::new()),
        // No factory yet (card J1-F-lib, pending):
        // PropPlacementPropertiesFactory 0xa83479ea: registered in `classes_misc` (a
        //   PersistResourceFactory over its PersistFactory).
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use std::rc::Rc;

    use av_iface::{OccupantInterface, PylonOccupantInterface};

    /// The pylon occupant factory exposes the pylon and occupant interfaces through the interface lookup, and its object count is 0.
    #[test]
    fn pylon_occupant_factory_creates_the_ported_class() {
        let f = super::factory(0x49b6d69b).expect("cSC4PylonOccupant is registered");
        let obj: Rc<dyn framework::Object> = f().into();
        assert_eq!(framework::refcount::get(&*obj), 0); // Reference count of the pylon occupant object.
        let p = framework::object::RoleLookup::role::<dyn PylonOccupantInterface>(&obj).expect("cISC4PylonOccupant");
        let o = framework::object::role_by_id::<dyn OccupantInterface, _>(&obj, av_iface::IID_OCCUPANT)
            .expect("cISC4Occupant");
        assert_eq!(Rc::as_ptr(&p).cast::<()>(), Rc::as_ptr(&o).cast::<()>());
        assert_eq!(o.get_type(), av_lib::pylon_occupant::PYLON_OCCUPANT_TYPE);
        assert_eq!(p.get_ui_state().0, 1);
        // An IID the original refuses.
        assert!(Rc::clone(&obj).by_id(0x1234_5678).is_none());
    }

    /// Every typed `as_*` accessor of an occupant answers exactly what the class's interface table
    /// answers for that interface: the same object when the class is that kind of occupant, None
    /// otherwise. Checked on every occupant class the class tables create, so a class that gains
    /// an interface without the matching accessor (or the reverse) fails here.
    #[test]
    fn occupant_accessors_agree_with_the_interface_tables() {
        use av_iface::*;
        macro_rules! agree {
            ($clsid:expr, $obj:expr, $occ:expr, $($acc:ident: $i:ty),* $(,)?) => {$(
                let typed = $occ.$acc().map(|r| Rc::as_ptr(&r).cast::<()>());
                let table = framework::object::RoleLookup::role::<$i>(&$obj).map(|r| Rc::as_ptr(&r).cast::<()>());
                assert_eq!(typed, table, "{:#x} {}", $clsid, stringify!($acc));
            )*};
        }
        let occupant_classes = [
            0xa9bc9ab6u32, // plain occupant
            0x2977aa47,    // prop
            0x2977aa48,    // terrain decal
            0x2977aa49,    // visual effect prop
            0x2a4017a0,    // automata controller prop
            0xc9efb016,    // burnt building
            0x8b79c707,    // text label
            0xab72fbb3,    // signpost
            0x49b6d69b,    // pylon
            0xa9bd882d,    // building
            0x29d25f1d,    // fire
            0xc9c05c5d,    // power line
            0x09c05c6a,    // power pole
            0xa9c05c85,    // flora
            0xa97f909e,    // construction
            0x49c05c8f,    // foundation
            0xc97f987c,    // lot base texture
            0x49c05c9f,    // lot retaining wall
            0xc9c05c6e,    // network piece
            0x49c1a034,    // network piece with a pre-built model
            0x49cc1bcd,    // bridge
            0x8a4bd52b,    // tunnel
            0x49c05b9f,    // pipe
            0xca16374f,    // subway
            0xea0a5acf,    // pipe connection
            0xca15ed6b,    // subway connection
        ];
        let mut kinds = 0;
        for clsid in occupant_classes {
            let f = super::super::classes::factory(clsid).unwrap_or_else(|| panic!("{clsid:#x} is registered"));
            let obj: Rc<dyn framework::Object> = f().into();
            let occ = framework::object::role_by_id::<dyn OccupantInterface, _>(&obj, IID_OCCUPANT)
                .unwrap_or_else(|| panic!("{clsid:#x} cISC4Occupant"));
            agree!(clsid, obj, occ,
                as_network_occupant: dyn NetworkOccupantInterface,
                as_network_tunnel_occupant: dyn NetworkTunnelOccupantInterface,
                as_building_occupant: dyn BuildingOccupantInterface,
                as_automaton: dyn AutomatonInterface,
                as_power_pole_occupant: dyn PowerPoleOccupantInterface,
                as_power_line_occupant: dyn PowerLineOccupantInterface,
                as_fire_occupant: dyn FireOccupantInterface,
                as_pylon_occupant: dyn PylonOccupantInterface,
                as_prop_occupant: dyn PropOccupantInterface,
                as_flora_occupant: dyn FloraOccupantInterface,
                as_foundation_occupant: dyn FoundationOccupantInterface,
                as_lot_base_texture_occupant: dyn LotBaseTextureOccupantInterface,
                as_text_decal_occupant: dyn TextDecalOccupantInterface,
                as_signpost_occupant: dyn SignpostOccupantInterface,
                as_construction_occupant: dyn ConstructionOccupantInterface,
            );
            kinds += usize::from(occ.as_network_occupant().is_some() || occ.as_prop_occupant().is_some());
        }
        // seven props and six network pieces answer one of the two commonest accessors
        assert_eq!(kinds, 13);
    }
}
