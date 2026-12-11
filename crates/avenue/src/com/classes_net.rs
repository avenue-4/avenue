//! COMDirector factories for the classes of this group (task J1-F-net). Same format as
//! `classes.rs`: `CLSID => com_factory!(<port's ctor>)`.

use framework::class_registry::ClassObjectFactory;

use crate::com_factory;

pub fn factory(clsid: u32) -> Option<ClassObjectFactory> {
    Some(match clsid {
        // Factory for the network manager COM object; constructing it reloads the network rules from the game's resource files.
        0xc990bd46 => com_factory!(::av_networks::network_manager::NetworkManager::new()),
        // Factory for the underground pipe custom view.
        0x6a19bdd8 => com_factory!(::av_networks::underground_network_tool::PipeCustomView::new_pipe()),
        // Factory for the underground subway custom view.
        0x4a19bde3 => com_factory!(::av_networks::underground_network_tool::SubwayCustomView::new_subway()),
        // Factory for the network occupant COM object.
        0xc9c05c6e => com_factory!(::av_networks::network_occupant_com::NetworkOccupantCom::new()),
        // Factory for the network occupant variant that uses a pre-built model.
        0x49c1a034 => com_factory!(
            ::av_networks::network_occupant_prebuilt_com::NetworkOccupantWithPreBuiltModelCom::new_pre_built()
        ),
        // Factory for the bridge network occupant.
        0x49cc1bcd => {
            com_factory!(::av_networks::network_occupant_prebuilt_com::NetworkOccupantWithPreBuiltModelCom::new_bridge())
        }
        // Factory for the tunnel network occupant.
        0x8a4bd52b => {
            com_factory!(::av_networks::network_occupant_prebuilt_com::NetworkOccupantWithPreBuiltModelCom::new_tunnel())
        }
        // Factory for the pipe occupant.
        0x49c05b9f => com_factory!(::av_networks::underground_occupant_com::UndergroundOccupantCom::new_pipe()),
        // Factory for the subway occupant.
        0xca16374f => com_factory!(::av_networks::underground_occupant_com::UndergroundOccupantCom::new_subway()),
        // Factory for the pipe connection occupant.
        0xea0a5acf => com_factory!(
            ::av_networks::underground_connection_occupant_com::UndergroundConnectionOccupantCom::new_pipe()
        ),
        // Factory for the subway connection occupant.
        0xca15ed6b => com_factory!(
            ::av_networks::underground_connection_occupant_com::UndergroundConnectionOccupantCom::new_subway()
        ),
        _ => return None,
    })
}
