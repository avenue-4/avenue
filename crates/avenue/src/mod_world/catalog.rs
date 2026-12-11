//! Lots, occupants, exemplars, resources and building styles for the typed queries.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::{Rc, Weak};

use av_iface::prelude::ctx;
use av_iface::{
    BuildingDevelopmentSimulator_DeveloperType as DeveloperType, CityInterface, GridRect, LotInterface,
    OccupantInterface, PropertyHolderInterface, PropertyInterface, ResExemplarInterface,
};
use avenue_mod_api::query::{
    BuildingStyle, BuildingStyles, ExemplarData, LotInfo, MAX_ITEMS, MAX_LOTS, MAX_PROPERTY_BYTES, OccupantInfo,
    Property, ResourcePage,
};
use avenue_mod_api::{
    CellRect, CellXZ, Edge, LotConfigId, ObjRef, OccupantKind, OccupantKinds, PropertyValue, QueryReply, Tgi, ZoneKind,
};
use framework::cast::ToFloat;
use framework::object::RoleLookup;
use framework::variant::VariantInterface;
use persist::iface::PersistResourceKey;

/// The side of a city cell, in metres.
pub(super) const CELL_METRES: f32 = 16.0;
/// The most occupant handles remembered before the dead ones are swept out.
const REGISTRY_SWEEP: usize = 4 * MAX_ITEMS;
/// Set on the handles made here for occupants that carry no creation serial.
const LOCAL_ID: u64 = 1 << 63;
/// The residential developers; the others count jobs.
const RESIDENTIAL: [DeveloperType; 3] = [DeveloperType::P1_W1, DeveloperType::P1_W2, DeveloperType::P1_W3];
const EMPLOYERS: [DeveloperType; 9] = [
    DeveloperType::P2_W1,
    DeveloperType::P2_W2,
    DeveloperType::P2_W3,
    DeveloperType::P3_W2,
    DeveloperType::P3_W3,
    DeveloperType::P5,
    DeveloperType::P6,
    DeveloperType::P7,
    DeveloperType::P8,
];
/// The building styles the game ships with.
const GAME_STYLES: [(u32, &str); 4] =
    [(0x2000, "Chicago 1890"), (0x2001, "New York 1940"), (0x2002, "Houston 1990"), (0x2003, "Euro-Contemporary")];

/// The occupants handed to mods, so a later query or command can find the same one again.
#[derive(Default)]
struct Registry {
    /// The city the handles belong to.
    city: i32,
    next_local: u64,
    held: HashMap<u64, Weak<dyn OccupantInterface>>,
}

thread_local! {
    static REGISTRY: RefCell<Registry> = RefCell::new(Registry::default());
}

/// The handle of an occupant.
pub(super) fn occupant_ref(city: i32, occupant: &Rc<dyn OccupantInterface>) -> ObjRef {
    REGISTRY.with_borrow_mut(|registry| {
        if registry.city != city {
            registry.held.clear();
            registry.city = city;
        }
        if registry.held.len() >= REGISTRY_SWEEP {
            registry.held.retain(|_, held| held.strong_count() > 0);
        }
        let mut id = occupant.creation_serial();
        if id == 0 {
            let known = registry
                .held
                .iter()
                .find(|(_, held)| held.upgrade().is_some_and(|o| Rc::ptr_eq(&o, occupant)))
                .map(|(id, _)| *id);
            id = known.unwrap_or_else(|| {
                registry.next_local += 1;
                LOCAL_ID | registry.next_local
            });
        }
        registry.held.insert(id, Rc::downgrade(occupant));
        ObjRef::from_raw(id)
    })
}

/// The occupant of a handle [`occupant_ref`] gave for this city, while it is still alive.
pub(super) fn occupant_of(city: i32, object: ObjRef) -> Option<Rc<dyn OccupantInterface>> {
    REGISTRY.with_borrow(|registry| {
        (registry.city == city).then(|| registry.held.get(&object.raw()).and_then(Weak::upgrade)).flatten()
    })
}

/// The cells of `rect` inside a city of `cells`, or `None` when it misses the city.
pub(super) fn clip(rect: CellRect, cells: (i32, i32)) -> Option<CellRect> {
    let clipped =
        CellRect { x0: rect.x0.max(0), z0: rect.z0.max(0), x1: rect.x1.min(cells.0 - 1), z1: rect.z1.min(cells.1 - 1) };
    (clipped.x0 <= clipped.x1 && clipped.z0 <= clipped.z1).then_some(clipped)
}

/// The game's edge numbering: 0 west, 1 north, 2 east, 3 south.
pub(super) fn edge(number: i32) -> Option<Edge> {
    match number {
        0 => Some(Edge::West),
        1 => Some(Edge::North),
        2 => Some(Edge::East),
        3 => Some(Edge::South),
        _ => None,
    }
}

pub(super) fn tgi(key: &PersistResourceKey) -> Tgi {
    Tgi { type_id: key.type_id, group_id: key.group_id, instance_id: key.instance_id }
}

pub(super) fn key(tgi: Tgi) -> PersistResourceKey {
    PersistResourceKey { type_id: tgi.type_id, group_id: tgi.group_id, instance_id: tgi.instance_id }
}

fn zero_key() -> PersistResourceKey {
    PersistResourceKey { type_id: 0, group_id: 0, instance_id: 0 }
}

fn building_exemplar(city: &Rc<dyn CityInterface>, building_type: u32) -> Option<Tgi> {
    let mut found = zero_key();
    city.get_building_development_simulator()?
        .get_building_key_from_type(building_type, &mut found)
        .then(|| tgi(&found))
}

fn lot_info(city: &Rc<dyn CityInterface>, lot: &Rc<dyn LotInterface>) -> LotInfo {
    let mut bounds = GridRect::<i32>::default();
    lot.get_bounding_rect(&mut bounds);
    let rect = CellRect { x0: bounds.x1, z0: bounds.y1, x1: bounds.x2, z1: bounds.y2 };
    let people = |kinds: &[DeveloperType]| {
        kinds.iter().map(|k| u32::try_from(lot.get_population(*k)).unwrap_or(0)).fold(0, u32::saturating_add)
    };
    let land_value = city
        .get_land_value_simulator()
        .and_then(|s| s.get_total_land_value_map())
        .map_or(0, |map| map.get_cell_value(rect.x0, rect.z0));
    let watered = city
        .get_plumbing_simulator()
        .and_then(|s| s.get_watered_grid())
        .is_some_and(|map| map.get_cell_value(rect.x0, rect.z0) != 0);
    LotInfo {
        lot: ObjRef::from_raw(lot.creation_serial()),
        rect,
        zone: u8::try_from(lot.get_zone_type()).ok().and_then(ZoneKind::from_index).unwrap_or_default(),
        wealth: u8::try_from(lot.get_occupant_wealth().0).unwrap_or(0),
        state: u8::try_from(lot.get_state().0).unwrap_or(0),
        historical: lot.is_historical(),
        facing: edge(lot.get_facing()).unwrap_or(Edge::South),
        land_value,
        building: lot.get_building().and_then(|b| building_exemplar(city, b.get_building_type().cast_unsigned())),
        lot_config: LotConfigId(lot.get_lot_configuration().map_or(0, |c| c.get_id().cast_unsigned())),
        population: people(&RESIDENTIAL),
        jobs: people(&EMPLOYERS),
        powered: lot.get_has_power(),
        watered,
        road_access: lot.has_road_access(),
    }
}

/// `Query::LotAt`.
pub(super) fn lot_at(cell: CellXZ) -> QueryReply {
    let Some(city) = ctx().try_city() else { return QueryReply::Unsupported };
    let inside = (0..city.cell_count_x()).contains(&cell.x) && (0..city.cell_count_z()).contains(&cell.z);
    let lot = inside.then(|| city.get_lot_manager()?.get_lot(cell.x, cell.z, false)).flatten();
    QueryReply::Lot(lot.map(|lot| lot_info(&city, &lot)))
}

/// `Query::LotsInRect`: every lot with a cell in the rectangle.
pub(super) fn lots_in_rect(rect: CellRect) -> QueryReply {
    let Some(city) = ctx().try_city() else { return QueryReply::Unsupported };
    let Some(manager) = city.get_lot_manager() else { return QueryReply::Unsupported };
    let Some(rect) = clip(rect, (city.cell_count_x(), city.cell_count_z())) else {
        return QueryReply::Lots(Vec::new());
    };
    let mut lots = Vec::new();
    manager.get_lots_in_cell_rect(&mut lots, rect.x0, rect.z0, rect.x1, rect.z1, false);
    if lots.len() > MAX_LOTS {
        return QueryReply::TooLarge;
    }
    QueryReply::Lots(lots.iter().map(|lot| lot_info(&city, lot)).collect())
}

/// What an occupant is, to a mod.
pub(super) fn kind_of(occupant: &dyn OccupantInterface) -> OccupantKind {
    if occupant.as_building_occupant().is_some() {
        OccupantKind::Building
    } else if occupant.as_prop_occupant().is_some() {
        OccupantKind::Prop
    } else if occupant.as_flora_occupant().is_some() {
        OccupantKind::Flora
    } else if occupant.as_network_occupant().is_some() {
        OccupantKind::Network
    } else if occupant.as_automaton().is_some() {
        OccupantKind::Vehicle
    } else {
        OccupantKind::Other
    }
}

/// The exemplar an occupant was made from; the zero key when it has none.
fn exemplar_of(city: &Rc<dyn CityInterface>, occupant: &Rc<dyn OccupantInterface>) -> Tgi {
    let own = occupant
        .as_property_holder()
        .and_then(|h| h.as_exemplar_property_holder())
        .and_then(|h| h.get_default_exemplar())
        .and_then(|exemplar| {
            let mut found = zero_key();
            exemplar.get_key(&mut found).then(|| tgi(&found))
        });
    own.or_else(|| {
        let building = occupant.as_building_occupant()?;
        building_exemplar(city, building.get_building_type().cast_unsigned())
    })
    .or_else(|| {
        let prop = occupant.as_prop_occupant()?;
        let mut found = zero_key();
        city.get_prop_manager()?.get_prop_key_from_type(prop.get_prop_type(), &mut found).then(|| tgi(&found))
    })
    .unwrap_or(Tgi { type_id: 0, group_id: 0, instance_id: 0 })
}

fn rotation_of(occupant: &dyn OccupantInterface) -> u8 {
    let turns = if let Some(building) = occupant.as_building_occupant() {
        building.get_orientation().cast_unsigned()
    } else if let Some(prop) = occupant.as_prop_occupant() {
        prop.get_orientation()
    } else if let Some(flora) = occupant.as_flora_occupant() {
        flora.get_orientation().cast_unsigned()
    } else if let Some(network) = occupant.as_network_occupant() {
        network.get_rotation().cast_unsigned()
    } else {
        0
    };
    u8::try_from(turns & 3).unwrap_or(0)
}

/// The occupants of the wanted kinds whose boxes reach into the cells of `rect` (already clipped to the city).
pub(super) fn occupants(
    city: &Rc<dyn CityInterface>,
    rect: CellRect,
    kinds: OccupantKinds,
) -> Option<Vec<Rc<dyn OccupantInterface>>> {
    let manager = city.get_occupant_manager()?;
    let metres = |cell: i32| cell.to_f32_lossy() * CELL_METRES;
    let min = [metres(rect.x0), -f32::MAX, metres(rect.z0)];
    let max = [metres(rect.x1 + 1), f32::MAX, metres(rect.z1 + 1)];
    let mut found = Vec::new();
    manager.get_occupants_by_b_box(&mut found, Some(&min), Some(&max), 0, u32::MAX);
    found.retain(|occupant| kinds.contains(kind_of(&**occupant)));
    Some(found)
}

/// `Query::OccupantsInRect`, oldest first.
pub(super) fn occupants_in_rect(rect: CellRect, kinds: OccupantKinds) -> QueryReply {
    let Some(city) = ctx().try_city() else { return QueryReply::Unsupported };
    let Some(rect) = clip(rect, (city.cell_count_x(), city.cell_count_z())) else {
        return QueryReply::Occupants(Vec::new());
    };
    let Some(mut found) = occupants(&city, rect, kinds) else { return QueryReply::Unsupported };
    if found.len() > MAX_ITEMS {
        return QueryReply::TooLarge;
    }
    found.sort_by_key(|o| o.creation_serial());
    let serial = city.get_city_serial_number();
    let list = found
        .iter()
        .map(|occupant| {
            let mut position = [0.0; 3];
            occupant.get_position(&mut position);
            let (mut min, mut max) = ([0.0; 3], [0.0; 3]);
            occupant.get_bounding_box(&mut min, &mut max);
            OccupantInfo {
                id: occupant_ref(serial, occupant),
                kind: kind_of(&**occupant),
                exemplar: exemplar_of(&city, occupant),
                position,
                rotation: rotation_of(&**occupant),
                bounds: [min, max],
            }
        })
        .collect();
    QueryReply::Occupants(list)
}

/// The value of one property as the API carries it; `None` for a type it has no form for.
pub(super) fn property_value(variant: &dyn VariantInterface) -> Option<PropertyValue> {
    const ARRAY: u32 = 0x8000;
    const STRING: u32 = 0x800E;
    let kind = variant.get_type();
    if kind == STRING {
        let mut text = framework::EngineString::new();
        variant.get_val_string(&mut text);
        return Some(PropertyValue::Text(text.as_str().to_owned()));
    }
    let array = kind & ARRAY != 0;
    Some(match kind & !ARRAY {
        1 if array => PropertyValue::Bool(variant.bool_values()),
        1 => PropertyValue::Bool(vec![variant.get_val_bool_2()]),
        2 if array => PropertyValue::U8(variant.uint8_values()),
        2 => PropertyValue::U8(vec![variant.get_val_uint8_2()]),
        4 if array => PropertyValue::U16(variant.uint16_values()),
        4 => PropertyValue::U16(vec![variant.get_val_uint16_2()]),
        6 if array => PropertyValue::U32(variant.uint32_values()),
        6 => PropertyValue::U32(vec![variant.get_val_uint32_2()]),
        7 if array => PropertyValue::I32(variant.sint32_values()),
        7 => PropertyValue::I32(vec![variant.get_val_sint32_2()]),
        9 if array => PropertyValue::I64(variant.sint64_values()),
        9 => PropertyValue::I64(vec![variant.get_val_sint64_2()]),
        10 if array => PropertyValue::F32(variant.float32_values()),
        10 => PropertyValue::F32(vec![variant.get_val_float32_2()]),
        _ => return None,
    })
}

fn load_exemplar(tgi: Tgi) -> Option<Rc<dyn ResExemplarInterface>> {
    /// The interface the resource manager is asked for.
    const EXEMPLAR_INTERFACE: u32 = 0xa521_60f5;
    let manager = ::av_res::exemplar_cache::sp_rm_slots()?;
    manager.get_resource(&key(tgi), EXEMPLAR_INTERFACE)?.role::<dyn ResExemplarInterface>()
}

/// The exemplar's own properties (not those it inherits), by id.
fn properties_of(holder: &dyn PropertyHolderInterface) -> Vec<Property> {
    let Some(list) = holder.get_property_list() else { return Vec::new() };
    let mut properties: Vec<Property> = (0..list.size())
        .filter_map(|index| {
            let property = list.get_element(index, av_iface::IID_ISC_PROPERTY)?.role::<dyn PropertyInterface>()?;
            let value = property_value(&*property.get_property_value())?;
            Some(Property { id: property.get_property_id(), value })
        })
        .collect();
    properties.sort_by_key(|p| p.id);
    properties
}

/// `Query::Exemplar`: `Exemplar(None)` when there is no such exemplar.
pub(super) fn exemplar(tgi: Tgi) -> QueryReply {
    let holder = load_exemplar(tgi).and_then(|e| e.as_isc_property_holder());
    QueryReply::Exemplar(holder.map(|h| ExemplarData { tgi, properties: properties_of(&*h) }))
}

/// `Query::OccupantProperty`: the occupant's property, also one its exemplar inherits.
pub(super) fn occupant_property(object: ObjRef, property: u32) -> QueryReply {
    let Some(city) = ctx().try_city() else { return QueryReply::Unsupported };
    let value = occupant_of(city.get_city_serial_number(), object)
        .and_then(|o| o.as_property_holder())
        .and_then(|h| h.get_property(property))
        .and_then(|p| property_value(&*p.get_property_value()));
    match value {
        Some(value) if value.byte_len() > MAX_PROPERTY_BYTES => QueryReply::TooLarge,
        value => QueryReply::OccupantProperty(value),
    }
}

/// One page of `keys`: those of the group (all groups for `None`), in (group, instance, type) order, `size` from the
/// `cursor`-th on.
pub(super) fn page(mut keys: Vec<Tgi>, group_id: Option<u32>, cursor: u32, size: usize) -> ResourcePage {
    keys.retain(|k| group_id.is_none_or(|group| k.group_id == group));
    keys.sort_by_key(|k| (k.group_id, k.instance_id, k.type_id));
    keys.dedup();
    let start = (cursor as usize).min(keys.len());
    let end = keys.len().min(start.saturating_add(size));
    let next = (end < keys.len()).then(|| u32::try_from(end).ok()).flatten();
    keys.truncate(end);
    keys.drain(..start);
    ResourcePage { items: keys, next }
}

/// `Query::ResourceList`, [`MAX_ITEMS`] keys per page.
pub(super) fn resource_list(type_id: u32, group_id: Option<u32>, cursor: u32) -> QueryReply {
    let Some(manager) = crate::sl::rm() else { return QueryReply::Unsupported };
    let keys = manager
        .get_resource_key_list(Some(type_id))
        .iter()
        .map(|k| Tgi { type_id: k.type_id, group_id: k.group_id, instance_id: k.instance_id })
        .collect();
    QueryReply::Resources(page(keys, group_id, cursor, MAX_ITEMS))
}

/// The game's styles, plus any other style the city has active (added by plugins).
pub(super) fn style_catalogue(active: &[u32]) -> Vec<BuildingStyle> {
    let mut styles: Vec<BuildingStyle> =
        GAME_STYLES.iter().map(|(id, name)| BuildingStyle { id: *id, name: (*name).to_owned() }).collect();
    for id in active {
        if !styles.iter().any(|s| s.id == *id) {
            styles.push(BuildingStyle { id: *id, name: format!("Style {id:#06x}") });
        }
    }
    styles
}

/// `Query::BuildingStyles`.
pub(super) fn building_styles() -> QueryReply {
    let Some(developer) = ctx().try_city().and_then(|c| c.get_tract_developer()) else {
        return QueryReply::Unsupported;
    };
    let active = developer.get_active_styles();
    QueryReply::BuildingStyles(BuildingStyles {
        catalogue: style_catalogue(&active),
        one_at_a_time: !developer.is_using_all_styles_at_once(),
        years_between: u32::try_from(developer.get_years_between_style_changes()).unwrap_or(0),
        active,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn resource(group_id: u32, instance_id: u32) -> Tgi {
        Tgi { type_id: 1, group_id, instance_id }
    }

    #[test]
    fn resource_pages_are_ordered_filtered_and_chained() {
        let keys = vec![resource(2, 1), resource(1, 9), resource(1, 3), resource(1, 3), resource(1, 5)];
        let first = page(keys.clone(), Some(1), 0, 2);
        assert_eq!(first.items, [resource(1, 3), resource(1, 5)]);
        assert_eq!(first.next, Some(2));
        let last = page(keys.clone(), Some(1), 2, 2);
        assert_eq!(last.items, [resource(1, 9)]);
        assert_eq!(last.next, None);
        assert_eq!(page(keys.clone(), None, 0, 10).items.len(), 4);
        assert_eq!(page(keys, None, 99, 10), ResourcePage { items: Vec::new(), next: None });
    }

    #[test]
    fn a_rectangle_is_cut_to_the_city() {
        let rect = |x0, z0, x1, z1| CellRect { x0, z0, x1, z1 };
        assert_eq!(clip(rect(-4, 2, 200, 3), (64, 64)), Some(rect(0, 2, 63, 3)));
        assert_eq!(clip(rect(64, 0, 70, 1), (64, 64)), None);
        assert_eq!(clip(rect(5, 5, 4, 5), (64, 64)), None);
    }

    #[test]
    fn active_plugin_styles_join_the_catalogue_once() {
        let styles = style_catalogue(&[0x2001, 0x2004, 0x2004]);
        assert_eq!(styles.len(), 5);
        assert_eq!(styles[4], BuildingStyle { id: 0x2004, name: "Style 0x2004".to_owned() });
    }

    #[test]
    fn edges_follow_the_games_numbers() {
        assert_eq!([edge(0), edge(3), edge(4), edge(-1)], [Some(Edge::West), Some(Edge::South), None, None]);
    }

    #[test]
    fn variant_values_convert_to_api_properties() {
        use av_lib::property::VariantCom;
        use framework::EngineString;
        let variant = |set: fn(&VariantCom)| {
            let v = VariantCom::new();
            set(&v);
            v
        };
        assert_eq!(property_value(&VariantCom::from_bool(true)), Some(PropertyValue::Bool(vec![true])));
        assert_eq!(
            property_value(&variant(|v| v.set_bool_values(&[false, true]))),
            Some(PropertyValue::Bool(vec![false, true]))
        );
        assert_eq!(property_value(&VariantCom::from_uint8(7)), Some(PropertyValue::U8(vec![7])));
        assert_eq!(property_value(&variant(|v| v.set_uint8_values(&[1, 2]))), Some(PropertyValue::U8(vec![1, 2])));
        assert_eq!(
            property_value(&variant(|v| {
                v.set_val_uint16(300);
            })),
            Some(PropertyValue::U16(vec![300]))
        );
        assert_eq!(property_value(&variant(|v| v.set_uint16_values(&[3, 4]))), Some(PropertyValue::U16(vec![3, 4])));
        assert_eq!(property_value(&VariantCom::from_uint32(42)), Some(PropertyValue::U32(vec![42])));
        assert_eq!(property_value(&variant(|v| v.set_uint32_values(&[5, 6]))), Some(PropertyValue::U32(vec![5, 6])));
        assert_eq!(property_value(&VariantCom::from_sint32(-9)), Some(PropertyValue::I32(vec![-9])));
        assert_eq!(property_value(&variant(|v| v.set_sint32_values(&[-1, 1]))), Some(PropertyValue::I32(vec![-1, 1])));
        assert_eq!(
            property_value(&variant(|v| {
                v.set_val_sint64(-100);
            })),
            Some(PropertyValue::I64(vec![-100]))
        );
        assert_eq!(
            property_value(&variant(|v| v.set_sint64_values(&[10, 20]))),
            Some(PropertyValue::I64(vec![10, 20]))
        );
        assert_eq!(property_value(&VariantCom::from_float32(1.5)), Some(PropertyValue::F32(vec![1.5])));
        assert_eq!(
            property_value(&variant(|v| v.set_float32_values(&[0.5, 2.5]))),
            Some(PropertyValue::F32(vec![0.5, 2.5]))
        );
        assert_eq!(
            property_value(&variant(|v| v.set_val_string(&EngineString::from_str("Avenue")))),
            Some(PropertyValue::Text("Avenue".to_owned()))
        );
        assert_eq!(property_value(&VariantCom::new()), None);
        assert_eq!(property_value(&variant(|v| v.set_val_float64(1.0))), None);
    }

    #[test]
    fn with_no_city_the_catalog_reads_are_unsupported() {
        let rect = CellRect { x0: 0, z0: 0, x1: 1, z1: 1 };
        assert_eq!(lot_at(CellXZ { x: 0, z: 0 }), QueryReply::Unsupported);
        assert_eq!(lots_in_rect(rect), QueryReply::Unsupported);
        assert_eq!(occupants_in_rect(rect, OccupantKinds::ALL), QueryReply::Unsupported);
        assert_eq!(occupant_property(ObjRef::from_raw(1), 1), QueryReply::Unsupported);
        assert_eq!(building_styles(), QueryReply::Unsupported);
    }
}
