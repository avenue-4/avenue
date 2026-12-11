//! Tests the traffic volume grids for View 76 of the map view update, using fake traffic simulator and city implementations and a recording marked-cell view.
use super::*;
use ::av_networks::fakes::Val;
use ::av_networks::fakes::{FakeCityInterface, FakeTrafficSimulatorInterface};
use av_iface::prelude::ctx;
use av_iface::{CityInterface, TrafficEdgeDensity, TrafficSimulator_FerryRouteInfo, TrafficSimulatorInterface};

/// The edge density every test hands out: irregular, so a wrong lane index changes the sums.
const P: [u16; 16] = [5, 200, 7, 31, 90, 3, 64, 12, 250, 1, 44, 18, 9, 120, 77, 300];
/// Σi p[i] - p[4i] - p[8+i] + p[4i+2] of `P`: (-243) + 173 + (-243) + 81.
const FX: i32 = -232;
/// Σi p[4+i] - p[4i+1] - p[12+i] + p[4i+3] of `P`: (-88) + (-108) + 4 + (-108).
const FZ: i32 = -300;

fn density(total: u16) -> Rc<TrafficEdgeDensity> {
    let mut f0 = [[0u16; 4]; 4];
    for (k, v) in P.iter().enumerate() {
        f0[k >> 2][k & 3] = *v;
    }
    Rc::new(TrafficEdgeDensity { grid: f0, total, grid_22: [[0; 4]; 4] })
}

/// The three grids a traffic volume test fills: the volumes and the two edge grids.
type Grids = (Vec<Vec<Cell<u16>>>, Vec<Vec<Cell<i16>>>, Vec<Vec<Cell<i16>>>);

fn grids(rows: usize, cols: usize) -> Grids {
    fn g<T: Copy + Default>(rows: usize, cols: usize) -> Vec<Vec<Cell<T>>> {
        vec![vec![Cell::new(T::default()); cols]; rows]
    }
    (g(rows, cols), g(rows, cols), g(rows, cols))
}

/// The values of a grid of cells, row by row.
fn vals<T: Copy>(g: &[Vec<Cell<T>>]) -> Vec<Vec<T>> {
    g.iter().map(|row| row.iter().map(Cell::get).collect()).collect()
}

#[test]
fn clamp_short_and_cvttsd2si() {
    assert_eq!(clamp_short(0x7ffe), 0x7ffe);
    assert_eq!(clamp_short(0x7fff), 0x7fff);
    assert_eq!(clamp_short(0x12345), 0x7fff);
    assert_eq!(clamp_short(-0x7fff), -0x7fff);
    assert_eq!(clamp_short(-0x8000), -0x8000);
    assert_eq!(clamp_short(-0x9_0000), -0x8000);
    assert_eq!(cvttsd2si(254.9), 254);
    assert_eq!(cvttsd2si(-1.5), -1);
    assert_eq!(cvttsd2si(f64::INFINITY), i32::MIN);
    assert_eq!(cvttsd2si(f64::NAN), i32::MIN);
    assert_eq!(cvttsd2si(3e9), i32::MIN);
}

#[test]
fn ferry_cell_adds_volume_and_signed_flow_by_direction() {
    let (d0, d1, d2) = grids(3, 3);
    let cell = |x: i16, z: i16, f8: u8| UncompressedData { x, z, next_direction: f8, ..Default::default() };
    traffic_volume_add_ferry_cell(&d0, &d1, &d2, &cell(1, 2, 0), 10);
    traffic_volume_add_ferry_cell(&d0, &d1, &d2, &cell(1, 2, 2), 3);
    traffic_volume_add_ferry_cell(&d0, &d1, &d2, &cell(2, 0, 1), 4);
    traffic_volume_add_ferry_cell(&d0, &d1, &d2, &cell(2, 0, 3), 9);
    traffic_volume_add_ferry_cell(&d0, &d1, &d2, &cell(0, 1, 255), 6);
    assert_eq!(vals(&d0), vec![vec![0, 6, 0], vec![0, 0, 13], vec![13, 0, 0]]);
    assert_eq!(vals(&d1), vec![vec![0, 0, 0], vec![0, 0, -7], vec![0, 0, 0]]);
    assert_eq!(vals(&d2), vec![vec![0, 0, 0], vec![0, 0, 0], vec![5, 0, 0]]);
    // The volume wraps (`addw`); the flows saturate at the short limits.
    d0[0][0].set(0xfff0);
    d1[0][0].set(0x7ff0);
    d2[0][0].set(-0x7ff0);
    traffic_volume_add_ferry_cell(&d0, &d1, &d2, &cell(0, 0, 2), 0x20);
    traffic_volume_add_ferry_cell(&d0, &d1, &d2, &cell(0, 0, 1), 0x20);
    assert_eq!(d0[0][0].get(), 0x0030);
    assert_eq!(d1[0][0].get(), 0x7fff);
    assert_eq!(d2[0][0].get(), -0x8000);
}

#[test]
fn arrows_mark_the_cells_on_the_phase() {
    let (d0, d1, d2) = grids(17, 17);
    // x flow dominant, positive: the cell is marked when x & 15 == phase (5).
    d0[5][0].set(100);
    d1[5][0].set(95); // 0.95
    d0[6][0].set(100);
    d1[6][0].set(95); // wrong x
    d0[5][1].set(100);
    d1[5][1].set(90); // 0.9 is not > 0.9
    // x flow dominant, negative: (x & 15) ^ 15 == phase, i.e. x = 10.
    d0[10][0].set(100);
    d1[10][0].set(-95);
    d0[10][1].set(100);
    d1[10][1].set(-90); // -0.9 is not < -0.9
    // z flow dominant (also on ties): z & 15 == phase, or ~z & 15 == phase (z = 10).
    d0[0][5].set(50);
    d2[0][5].set(49);
    d0[1][10].set(50);
    d2[1][10].set(-49);
    d0[2][5].set(50);
    d1[2][5].set(49);
    d2[2][5].set(-49); // |a| == |b|: the z branch, negative, z = 5 does not match
    d0[3][10].set(50);
    d1[3][10].set(49);
    d2[3][10].set(-49); // tie, z branch, ~10 & 15 == 5
    // Below 11 nothing happens, even on the phase with a ratio of 1.
    d0[5][2].set(10);
    d1[5][2].set(10);
    let before = vals(&d0);
    traffic_volume_arrows(&d0, &d1, &d2, 17, 17, 5, 0x1_0123);
    let mut want = before;
    for (x, z) in [(5, 0), (10, 0), (0, 5), (1, 10), (3, 10)] {
        want[x][z] = 0x0123;
    }
    assert_eq!(vals(&d0), want);
    // Only the first `rows` x `cols` cells are visited.
    let (e0, e1, e2) = grids(2, 2);
    e0[1][1].set(100);
    e1[1][1].set(100);
    traffic_volume_arrows(&e0, &e1, &e2, 1, 1, 1, 7);
    assert_eq!(e0[1][1].get(), 100);
    traffic_volume_arrows(&e0, &e1, &e2, 2, 2, 1, 7);
    assert_eq!(e0[1][1].get(), 7);
}

/// The densities branch: travel bytes 3 and 0xff (networks 2 and 1), capacities and edge
/// densities from the fake; the log carries the arguments of every call.
#[test]
fn densities_sum_the_lanes_and_cap_the_volume() {
    let ts = FakeTrafficSimulatorInterface::new("ts");
    ts.on("GetCapacity", |c| {
        let (net, x, z) = (c.int(0).trunc::<i32>(), c.int(1).trunc::<i32>(), c.int(2).trunc::<i32>());
        let on = net == 2 || (net == 1 && x == 1 && z == 2);
        c.ret = Val::F32(if on { 0.5 } else { 0.0 });
    });
    ts.on("GetTrafficEdgeDensity", |c| {
        let total = if c.int(2) == 3 { 30 } else { 300 };
        c.ret = Val::obj(density(total));
    });
    let view = WinMapView::new();
    view.put_travel_type_count(2);
    view.put_travel_types([3, 0xff, 0, 0, 0, 0, 0, 0]);
    let (d0, d1, d2) = grids(2, 3);
    ::av_networks::fakes::log_take();
    view.traffic_volume_from_densities(&*ts, &d0, &d1, &d2, 2, 3, 256, 1);
    let log = ::av_networks::fakes::log_take();
    assert!(log.starts_with(
        "ts.GetCapacity(0x2,0x0,0x0)\nts.GetTrafficEdgeDensity(0x0,0x0,0x3,0x1)\nts.GetCapacity(0x1,0x0,0x0)\n"
    ));
    assert!(log.contains("ts.GetCapacity(0x1,0x1,0x2)\nts.GetTrafficEdgeDensity(0x1,0x2,0xff,0x1)\n"));
    assert_eq!(ts.count("GetCapacity"), 12);
    assert_eq!(ts.count("GetTrafficEdgeDensity"), 7);
    // Start (256 + 0x17f) >> 8 = 2, + 30; at (1, 2) also + 300, capped at (256 * 255) >> 8.
    assert_eq!(vals(&d0), vec![vec![32, 32, 32], vec![32, 32, 255]]);
    assert_eq!(
        vals(&d1),
        vec![vec![FX.trunc::<i16>(); 3], vec![FX.trunc::<i16>(), FX.trunc::<i16>(), (2 * FX).trunc::<i16>()]]
    );
    assert_eq!(
        vals(&d2),
        vec![vec![FZ.trunc::<i16>(); 3], vec![FZ.trunc::<i16>(), FZ.trunc::<i16>(), (2 * FZ).trunc::<i16>()]]
    );

    // No travel types: zeros and no calls.
    view.put_travel_type_count(0);
    let (d0, d1, d2) = grids(1, 1);
    d0[0][0].set(9);
    d1[0][0].set(9);
    view.traffic_volume_from_densities(&*ts, &d0, &d1, &d2, 1, 1, 256, 0);
    assert_eq!((d0[0][0].get(), d1[0][0].get(), d2[0][0].get()), (0, 0, 0));
    assert_eq!(ts.count("GetCapacity"), 12);
}

fn city(cx: i32, cz: i32) -> Rc<FakeCityInterface> {
    let city = FakeCityInterface::new("city");
    city.ret("CellCountX", cx).ret("CellCountZ", cz).ret("CellWidthX", 16.0f32).ret("CellWidthZ", 16.0f32);
    city.quiet("CellCountX").quiet("CellCountZ").quiet("CellWidthX").quiet("CellWidthZ");
    city
}

fn buffer() -> Rc<dyn BufferInterface> {
    buffer_sized(16, 12)
}

/// `DisplayStandardUint8Grid` halves the buffer area until it fits the grid, so the blit is
/// `grid * scale` pixels and writes past a buffer that is not a power-of-two multiple of the
/// grid (16x12 for a 2x2 grid would draw 16 rows): the original does not clip either.
fn buffer_sized(w: u32, h: u32) -> Rc<dyn BufferInterface> {
    let b = graphic::buffer::PixelBuffer::new();
    assert!(b.init(w, h, graphic::color_type::BufferColorType::new(9, 32)));
    b
}

/// The whole view with ferries (`ferry_mode` is 84): two compressed routes per `FerryRouteInfo`,
/// the counts from the halves of `route_count` / `cell_count`, then the marked cells (a damaged
/// road first), the last colours of both tables and `marked_cells_enabled` restored.
#[test]
fn ferry_view_marks_the_route_cells() {
    let c = city(4, 3);
    ctx().set_city(Some(c.clone() as Rc<dyn CityInterface>));
    let ts = FakeTrafficSimulatorInterface::new("ts");
    ts.on("GetFerryRoutesInUse", |c| {
        let v = c.any_mut::<Vec<TrafficSimulator_FerryRouteInfo>>(0).expect("list");
        v.push(TrafficSimulator_FerryRouteInfo {
            // (1, 0) towards +x, then (3, 0); back route (2, 2).
            route: vec![0x05, 1, 0, 0x05, 3, 0],
            bytes_40: vec![0x01, 2, 2],
            int_14: (9 << 16) | 7,
            int_18: (40 << 16) | 0x14,
            ..Default::default()
        });
    });
    // DrawTransportationPotholeDecals asks the 12 cells first; the marked cells loop then
    // sees (0, 1) damaged.
    let calls = Rc::new(Cell::new(0));
    let k = calls.clone();
    ts.on("IsRoadDamaged", move |c| {
        k.set(k.get() + 1);
        c.ret = Val::Int(u64::from(k.get() == 12 + 2));
    });
    ts.quiet("IsRoadDamaged");
    ctx().set_traffic_sim(Some(ts.clone() as Rc<dyn TrafficSimulatorInterface>));
    let view = WinMapView::new();
    let mcv = Rc::new(crate::marked_cell_view::MarkedCellView::new());
    *view.marked_cells.borrow_mut() = Some(mcv.clone());
    {
        let mut cc = view.cell_colors.borrow_mut();
        for (i, v) in cc.iter_mut().enumerate() {
            *v = 0x0100_0000 + i.trunc::<u32>();
        }
    }
    view.put_traffic_view(84);
    view.put_scale_divisor(256);
    view.put_marked_cells_in_renderer(1);
    let phase = UPDATE_ARROW_PHASE.with(std::cell::Cell::get);
    view.update_traffic_volume_view(&buffer());
    assert_eq!(UPDATE_ARROW_PHASE.with(std::cell::Cell::get), if phase >= 15 { 0 } else { phase + 1 });
    assert_eq!(ts.count("GetFerryRoutesInUse"), 1);
    assert_eq!(calls.get(), 24);
    // Clears the marked cells, then adds four. The cells are exactly the four added after the clear, since the default view starts empty, so an add before the clear would leave none.
    let pts: Vec<(i32, i32)> = mcv.st.borrow().cells.iter().map(|p| (p.x, p.y)).collect();
    assert_eq!(pts, vec![(0, 1), (1, 0), (2, 2), (3, 0)]);
    // SetCellColors: 7 * 255 / 256 = 6.97 -> 6; 9 * 255 / 256 -> 8.
    assert_eq!(mcv.st.borrow().cell_colors, vec![0, 0x0100_0006, 0x0100_0008, 0x0100_0006]);
    // SetCellSize(16, 16).
    assert_eq!(mcv.st.borrow().cell_size, [16.0, 16.0]);
    assert_eq!(view.cell_colors.borrow()[255], 0xcfff_ffff);
    assert_eq!(view.map_colors.borrow()[255], 0xffff_ffff);
    assert_eq!(view.marked_cells_in_renderer(), 1);

    // The traffic mode of 1 takes the counts of `cell_count`: 20 and 40.
    calls.set(0);
    view.put_traffic_mode(1);
    view.update_traffic_volume_view(&buffer());
    // 20 * 255 / 256 -> 19; 40 * 255 / 256 -> 39.
    assert_eq!(mcv.st.borrow().cell_colors, vec![0, 0x0100_0013, 0x0100_0027, 0x0100_0013]);
    ctx().set_traffic_sim(None);
    ctx().set_city(None);
}

/// The densities view end to end without the marked cells (`marked_cells_enabled` off): no
/// `IsRoadDamaged`
/// beyond the decals, no marked cell view, and the colours above 255 read the map table.
#[test]
fn density_view_without_marked_cells() {
    let c = city(2, 2);
    ctx().set_city(Some(c.clone() as Rc<dyn CityInterface>));
    let ts = FakeTrafficSimulatorInterface::new("ts");
    ts.ret("GetCapacity", Val::F32(1.0));
    ts.on("GetTrafficEdgeDensity", |c| c.ret = Val::obj(density(5)));
    ts.quiet("IsRoadDamaged");
    ctx().set_traffic_sim(Some(ts.clone() as Rc<dyn TrafficSimulatorInterface>));
    let view = WinMapView::new();
    view.put_travel_type_count(1);
    view.put_travel_types([7, 0, 0, 0, 0, 0, 0, 0]);
    view.put_scale_divisor(256);
    view.put_marked_cells_in_renderer(0);
    ::av_networks::fakes::log_take();
    view.update_traffic_volume_view(&buffer_sized(16, 16));
    let log = ::av_networks::fakes::log_take();
    // Network 4 for travel type 7, every cell in x-major order.
    assert!(log.starts_with(
        "ts.GetCapacity(0x4,0x0,0x0)\nts.GetTrafficEdgeDensity(0x0,0x0,0x7,0x0)\nts.GetCapacity(0x4,0x0,0x1)\n"
    ));
    assert_eq!(ts.count("GetCapacity"), 4);
    assert_eq!(ts.count("IsRoadDamaged"), 4);
    assert_eq!(view.cell_colors.borrow()[255], 0xcfff_ffff);
    view.map_colors.borrow_mut()[3] = 0x77;
    assert_eq!(view.marked_cell_color(259), 0x77);
    assert_eq!(view.marked_cell_color(512), 0);
    ctx().set_traffic_sim(None);
    ctx().set_city(None);
}
