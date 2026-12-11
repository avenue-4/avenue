//! The city's terrain and models render darker and bluer when these maps are missing.
//! The lighting setup loads four colour maps through the colour-map loader: the environment map `0x0917660c`, its colour map `0x0917660d`, the light map `0x0917660e` and the scatter map `0x0917660f`. They are PNG images in the group `0xa9179251`, which the loader requests. With the wrong group none of them load, so the light, the scatter colour and the environment-mapped terrain and model colours fall back to the exemplar curves.

use av_testkit::api::*;
use av_testkit::original;

/// Image type used for buffer keys of type 0: PNG images.
const PNG: u32 = 0x856d_dbac;

/// The four lighting colour maps are shipped PNG images under the group `0xa9179251`, and each decodes to a non-empty picture.
/// The four loads supply the light (sampled by time-dependent lighting at `(time / 24, month)`), the scatter colour and the environment colours. A missing map changes the whole city's colour.
#[test]
fn the_lighting_colour_maps_are_shipped_under_their_group() {
    let create = original!("CreateColorMap", "cSLBuffer(0, 0xa9179251, id, 9) and Load");
    if !Dat::Game.installed() {
        return;
    }
    let w = World::builder().resources(Dat::Game).build();
    for id in [0x0917_660cu32, 0x0917_660d, 0x0917_660e, 0x0917_660f] {
        let bytes = w.resource(PNG, avenue::lighting_manager::COLOR_MAP_GROUP, id).unwrap_or_else(|| {
            panic!("colour map {id:#x} not in group {:#x}: {create}", avenue::lighting_manager::COLOR_MAP_GROUP)
        });
        let img = av_image::decode(&bytes, 50, None, 0).expect("a PNG");
        assert!(!img.pixels.is_empty(), "{create}");
    }
}
