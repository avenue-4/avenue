//! The initializer only fills in constants: the shared header constants (percentage zero and one hundred, `k_zero`/`k_one`, luminance and colour values) live once in `av_audio::audio_listener`, the 22 tutorial strings match `av_advisors::tutorial_task::TASK_STRING_CONSTANTS`, and the local key `kPotholeDecalResKey` is set here.

use av_iface::msg::{self, Subscriptions, match_msg, subscriptions};
use av_iface::prelude::ctx;
use av_iface::{ColorARGB8, Percentage, PersistResourceKey, Vector3};

/// The pothole decal resource key, used for the decal drawn on the street.
pub const K_POTHOLE_DECAL_RES_KEY: PersistResourceKey =
    PersistResourceKey { type_id: 0x7ab50e44, group_id: 0x1abe787d, instance_id: 0x4bfc0554 };

/// The constants the initializer fills, in declaration order.
#[derive(Clone, Debug, PartialEq)]
pub struct MapViewTuConstants {
    /// Percentage zero and one-hundred constants.
    pub percentage_zero: Percentage,
    pub percentage_one_hundred: Percentage,
    /// Zero and one float constants.
    pub k_zero: f32,
    pub k_one: f32,
    /// The 22 tutorial strings, each a (name, text) pair.
    pub strings: [(&'static str, &'static str); 22],
    /// kColorToLuminance .. kColorPurple (12 B each)
    pub colors: [Vector3; 18],
    /// kColorARGB8 Black .. Purple
    pub argb8: [ColorARGB8; 10],
    /// The pothole decal resource key.
    pub pothole_decal: PersistResourceKey,
}

/// Gathers the module's constants in their fixed order, which the tests compare. Each value is a `const` in Rust, so nothing runs at startup.
pub fn global_init() -> MapViewTuConstants {
    let l = av_audio::audio_listener::global_init();
    MapViewTuConstants {
        percentage_zero: l.percentage_zero,
        percentage_one_hundred: l.percentage_one_hundred,
        k_zero: l.k_zero,
        k_one: l.k_one,
        strings: av_advisors::tutorial_task::TASK_STRING_CONSTANTS,
        colors: l.colors,
        argb8: l.argb8,
        pothole_decal: K_POTHOLE_DECAL_RES_KEY,
    }
}

// Map view window and the complex-view occupant filter.

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

use av_automata::compressed_route_reader::{CompressedRouteReader, UncompressedData};
use av_iface::{
    GridPoint, GridRect, GrowthDeveloperInterface, LotInterface, NetworkManager_eNetworkType, OStream, Object,
    OccupantFilterInterface, OccupantInterface, PropertyHolderInterface, Serializable, SimGridInterface, Transform,
    VisualEffectInterface, VisualEffectTransitionType, WinMiniMapInterface,
};
use av_lib::sim_grid::SimGrid;
use av_win::controls::btn::{WinBtnInterface, as_btn};
use av_win::controls::r#gen::{self as wgen, WinGen, WinGenInterface};
use av_win::controls::utils::set_window_visible;
use av_win::flags::{ENABLED, VISIBLE};
use av_win::message::Message;
use av_win::rz::Cursor;
use av_win::win::{self, WinInterface, WinRef};
use framework::time::Time;
use graphic::buffer::BufferInterface;

// ---------------------------------------------------------------------------------------------
// IDs

/// Class ID used to create the map view window from the scripted window director.
pub const CLSID_WIN_MAP_VIEW: u32 = 0x28c5a41f;
/// Interface ID of the message-target-2 interface.
pub const IID_IGZ_MESSAGE_TARGET2: u32 = 0x452294aa;
/// Interface ID of the view manager interface.
pub const IID_VIEW_MANAGER: u32 = 0x67c5bede;
/// Size in bytes of the map view object.
pub const SIZEOF_WIN_MAP_VIEW: usize = 0xaf0;
/// Interface ID of the window interface, used when enabling a child window sequence.
pub const IID_IGZ_WIN: u32 = 0x22ba0121;
/// Interface ID of the button window interface, used by button exclusion.
pub const IID_IGZ_WIN_BTN: u32 = 0x8810;
/// ID of the minimap window, looked up when the window is initialised.
pub const ID_MINI_MAP: u32 = 0x4203;
/// The width and height, in pixels, of the data panel's minimap; a windowless view draws its data views at this size.
const WINDOWLESS_MAP_SIZE: i32 = 256;
/// ID of the window whose visibility `is_visible` reports.
pub const ID_MAP_VIEW_PANEL: u32 = 0x8a2871b2;
/// Colours for zones 1 to 9, applied to the minimap when the window is initialised.
pub const MINI_MAP_ZONE_COLORS: [u32; 9] =
    [65280, 4508706, 2003230, 5997008, 4026040, 3949229, 13684784, 13023027, 12361527];

/// IDs of the windows shown or hidden by the large, desirable, traffic and small window display methods.
pub mod win_id {
    pub const LARGE: u32 = 2855451860; // 0xaa32bcd4
    pub const DESIRABLE: u32 = 2855451861; // 0xaa32bcd5
    pub const A: u32 = 2317906354; // 0x8a2871b2
    pub const B: u32 = 2317906371; // 0x8a2871c3
    pub const SMALL: u32 = 2317906353; // 0x8a2871b1
    pub const LEGEND: u32 = 2317906372; // 0x8a2871c4
    pub const TRAFFIC: u32 = 3413307975; // 0xcb72f247
    pub const TRAFFIC_A: u32 = 33024; // 0x8100
    pub const TRAFFIC_B: u32 = 33025; // 0x8101
}

/// The 82 button IDs that `show_window` connects to the view as its notification target.
pub const SHOW_WINDOW_BUTTON_IDS: [u32; 82] = [
    0x4a32ca92, 0xea8b80a6, 0xa32cac3, 0xea8b80a7, 0xea8b80a8, 0xa32cacd4, 0xca2871f1, 0xea2871e9, 0xea2871d9, 0x5111,
    0x5011, 0x5110, 0x5010, 0x510f, 0x500f, 0x510e, 0x500e, 0x510d, 0x500d, 0x510c, 0x500c, 0x510b, 0x500b, 0x510a,
    0x500a, 0x5109, 0x5009, 0x5108, 0x5008, 0x5107, 0x5007, 0x5106, 0x5006, 0x5105, 0x5005, 0x5104, 0x5004, 0x5103,
    0x5003, 0x5102, 0x5002, 0x5101, 0x5001, 0x8a2871d5, 0x6001, 0x6101, 0x6002, 0x6102, 0x6003, 0x6103, 0x6004, 0x6104,
    0x6005, 0x6105, 0x6006, 0x6106, 0x6007, 0x6107, 0x6008, 0x6108, 0x6009, 0x6109, 0x600a, 0x610a, 0x600b, 0x610b,
    0x600c, 0x610c, 0x8001, 0x8002, 0x8003, 0x8004, 0x8005, 0x8006, 0x8007, 0x8008, 0x8009, 0x800a, 0x800b, 0x800c,
    0x8100, 0x8101,
];
/// ID of the first window that `hide_window` hides.
pub const ID_HIDE_4200: u32 = 0x4200;

/// Class ID of the complex view occupant filter.
pub const CLSID_COMPLEX_VIEW_OCCUPANT_FILTER: u32 = 0xca0e3852;
/// Occupant type value identifying buildings.
pub const OCCUPANT_TYPE_BUILDING: u32 = 0x497f6d9d;
/// Network occupant type (`cmpl $0xc772bf98`).
pub const OCCUPANT_TYPE_NETWORK: u32 = 0xc772bf98;
/// Prop occupant type (`cmpl $0xa823821e`).
pub const OCCUPANT_TYPE_PROP: u32 = 0xa823821e;
/// The IID with which `IsOccupantIncluded` asks for the NetworkOccupantInterface (`movl $0xa821ef94`).
pub const IID_NETWORK_OCCUPANT_A821EF94: u32 = 0xa821ef94;
/// The two prop types that count when `include_empty_lots` is set.
pub const PROP_TYPES_FORCED: [u32; 2] = [0xab72fbb3, 0xcb79919b];

// ---------------------------------------------------------------------------------------------
// Free functions

/// Sets `a` to `a * 100 / b` as a percentage, computed in f32 and truncated towards zero to i16, or to 0 when `b` is zero.
pub fn divide(a: &mut i16, b: u16) {
    *a = if b == 0 { 0 } else { ((f32::from(*a) * 100.0f32 / f32::from(b)).trunc_sat::<i32>()).trunc::<i16>() };
}

use av_iface::get_property_value as prop_u32;

/// Fills `out` with the property's values (`GetCount` of them) and returns false if the holder lacks the property.
fn prop_u32s(h: &dyn PropertyHolderInterface, id: u32, out: &mut Vec<u32>) -> bool {
    let Some(p) = h.get_property(id) else { return false };
    let var = p.get_property_value();
    let n = var.get_count() as usize;
    out.clear();
    out.extend(var.uint32_values());
    // Without storage the values read as 0.
    out.resize(n, 0);
    true
}

/// Applies `f` to each destination cell, combining a u16 source grid at a different resolution. The shift, counts X and Z, and data are read from both grids. With the same shift, it works cell by cell over the destination's counts. A finer destination receives each source cell across a `1 << d` by `1 << d` block. A coarser destination gets the integer sum of the `1 << d` by `1 << d` source cells, shifted right by `d` twice and truncated to u16. The context pointer is what the closure captures.
pub fn process_two_grids_with_callback_i16_u16(
    dst: &dyn SimGridInterface<i16>,
    src: &dyn SimGridInterface<u16>,
    cb: &mut dyn FnMut(&mut i16, u16),
) {
    let dst_shift = dst.get_tract_shift();
    let dst_cx = dst.get_tract_count_x();
    let dst_cz = dst.get_tract_count_z();
    let dst_data = dst.get_grid_data();
    let src_shift = src.get_tract_shift();
    let src_cx = src.get_tract_count_x();
    let src_cz = src.get_tract_count_z();
    let src_data = src.get_grid_data();
    let (d_rows, s_rows) = (&dst_data, &src_data);
    let mut cb = |cell: &Cell<i16>, v: u16| {
        let mut t = cell.get();
        cb(&mut t, v);
        cell.set(t);
    };
    let d = dst_shift.wrapping_sub(src_shift);
    if d == 0 {
        for x in 0..dst_cx {
            for z in 0..dst_cz {
                let v = s_rows[x.wrap::<usize>()][z.wrap::<usize>()].get();
                cb(&d_rows[x.wrap::<usize>()][z.wrap::<usize>()], v);
            }
        }
        return;
    }
    if dst_shift <= src_shift {
        let s = src_shift.wrapping_sub(dst_shift).cast_unsigned();
        for x in 0..src_cx {
            let x0 = x.wrapping_shl(s);
            let x1 = (x + 1).wrapping_shl(s);
            for z in 0..src_cz {
                let z0 = z.wrapping_shl(s);
                let z1 = (z + 1).wrapping_shl(s);
                if x0 < x1 {
                    let v = s_rows[x.wrap::<usize>()][z.wrap::<usize>()].get();
                    let mut xx = x0;
                    loop {
                        for zz in z0..z1 {
                            cb(&d_rows[xx.wrap::<usize>()][zz.wrap::<usize>()], v);
                        }
                        xx += 1;
                        if xx == x1 {
                            break;
                        }
                    }
                }
            }
        }
        return;
    }
    let s = d.cast_unsigned();
    for x in 0..dst_cx {
        for z in 0..dst_cz {
            let (x0, x1) = (x.wrapping_shl(s), (x + 1).wrapping_shl(s));
            let (z0, z1) = (z.wrapping_shl(s), (z + 1).wrapping_shl(s));
            let mut sum = 0i32;
            for xx in x0..x1 {
                let row = &s_rows[xx.wrap::<usize>()];
                for zz in z0..z1 {
                    sum = sum.wrapping_add(i32::from(row[zz.wrap::<usize>()].get()));
                }
            }
            let v = sum.wrapping_shr(s).wrapping_shr(s).trunc::<u16>();
            cb(&d_rows[x.wrap::<usize>()][z.wrap::<usize>()], v);
        }
    }
}

/// For each ID in `first..first+count` that is a button (found recursively, IID `IID_IGZ_WIN_BTN`), toggles on the one with ID `on` and toggles off the rest.
pub fn do_button_exclusion(win: &dyn WinInterface, first: u32, count: u32, on: u32) {
    for i in 0..count {
        if let Some(w) = win.get_child_as_recursive(first.wrapping_add(i), IID_IGZ_WIN_BTN)
            && let Some(b) = as_btn(&*w)
        {
            if first.wrapping_sub(on).wrapping_add(i) == 0 {
                b.toggle_on();
            } else {
                b.toggle_off();
            }
        }
    }
}

/// The only call site is fixed, so its constants are built in: child windows with IDs `0x8003` to `0x8003 + 10` (found recursively, IID `IID_IGZ_WIN`) get flag 2 (enabled) set to `enable`.
pub fn enable_child_win_sequence(win: &dyn WinInterface, enable: bool) {
    for i in 0..10u32 {
        if let Some(w) = win.get_child_as_recursive(i + 0x8003, IID_IGZ_WIN) {
            w.set_flag(ENABLED, enable);
        }
    }
}

/// Blends a source pixel over a destination pixel using the source alpha. The output alpha is `da + sa - ((da*sa + 128) >> 8)`, saturated at 255.
#[inline]
fn alpha_blend(s: u32, d: u32) -> u32 {
    let a = s >> 24;
    let ia = 256u32.wrapping_sub(a);
    let rb = (s & 0xff00ff).wrapping_mul(a).wrapping_add((d & 0xff00ff).wrapping_mul(ia)).wrapping_add(0x800080);
    let g = (s & 0xff00).wrapping_mul(a).wrapping_add((d & 0xff00).wrapping_mul(ia)).wrapping_add(0x8000);
    let da = d >> 24;
    let out_a = da.wrapping_add(a).wrapping_sub(da.wrapping_mul(a).wrapping_add(128) >> 8);
    let out_a = if out_a >= 255 { 255 } else { out_a };
    ((g & 0xff0000) | (rb & 0xff00ff00)) >> 8 | out_a << 24
}

/// Draws `src` onto `dst` rotated by `rot & 3` quarter turns (bit 1 swaps width and height, bit 2 reverses direction), centred at (`cx`, `cy`) in `dst` and clipped to `dst`'s area. Blends pixel by pixel using the source alpha. Locks `src` then `dst` (flag 0x8040). Row and column steps come from the source stride and the rotation. Uses 32-bit arithmetic, with addresses computed in 64 bits (sign-extended).
pub fn map_view_rotated_alpha_blt(dst: &dyn BufferInterface, src: &dyn BufferInterface, cx: i32, cy: i32, rot: i32) {
    let sa = src.get_buffer_area();
    let (src_left, src_top, src_right, src_bottom) = (sa.left, sa.top, sa.right, sa.bottom);
    let quarter = rot & 1;
    let (span_h, span_w) = if quarter == 0 { (src_bottom, src_right) } else { (src_right, src_bottom) };
    let neg_flag = if quarter == 0 { 0 } else { -1 };
    let step_x = quarter ^ 1;
    let neg_step = step_x.wrapping_neg();
    let reverse = rot & 2;
    let (dx_a, dx_b) = if reverse == 0 { (neg_flag, quarter) } else { (quarter, neg_flag) };
    let step = if reverse == 0 { step_x } else { neg_step };
    let da = dst.get_buffer_area();
    let mut half_w = span_w.wrapping_sub(src_left);
    let origin_x = cx.wrapping_sub(half_w / 2);
    let half_h = span_h.wrapping_sub(src_top);
    let origin_y = cy.wrapping_sub(half_h / 2);
    let dst_x0 = src_left.wrapping_add(origin_x);
    let dst_x1 = origin_x.wrapping_add(span_w);
    let dst_y0 = src_top.wrapping_add(origin_y);
    let dst_y1 = origin_y.wrapping_add(span_h);
    let clip_x0 = if da.left < dst_x0 { dst_x0 } else { da.left };
    let mut clip_y0 = if da.top < dst_y0 { dst_y0 } else { da.top };
    let clip_x1 = if dst_x1 > da.right { da.right } else { dst_x1 };
    let clip_y1 = if dst_y1 > da.bottom { da.bottom } else { dst_y1 };
    if clip_x0 >= clip_x1 || clip_y0 >= clip_y1 {
        return;
    }
    let (row_off, col_off) = match rot & 3 {
        1 => {
            half_w -= 1;
            (0, half_w)
        }
        3 => (half_h.wrapping_sub(1), 0),
        2 => {
            half_w -= 1;
            (half_h.wrapping_sub(1), half_w)
        }
        _ => (0, 0),
    };
    let skip_x = clip_x0.wrapping_sub(dst_x0);
    if !src.lock(0x8040) {
        return;
    }
    let src_stride = src.get_color_surface_stride();
    let src_bits = src.get_color_surface_bits();
    if dst.lock(0x8040) {
        let skip_y = clip_y0.wrapping_sub(dst_y0);
        let src_row_step = src_stride.wrapping_mul(step).wrapping_add(dx_a.wrapping_mul(4));
        let src_col_step = src_stride.wrapping_mul(dx_b).wrapping_add(step.wrapping_mul(4));
        let dst_stride = dst.get_color_surface_stride();
        let dst_bits = dst.get_color_surface_bits();
        let mut dst_row_ptr = dst_bits
            .wrapping_offset(dst_stride.wrapping_mul(clip_y0) as isize)
            .wrapping_offset(clip_x0.wrapping_mul(4) as isize);
        let off_col =
            (skip_y.wrapping_mul(dx_a).wrapping_add(skip_x.wrapping_mul(step)).wrapping_add(col_off)).wrapping_shl(2);
        let off_row = skip_y
            .wrapping_mul(step)
            .wrapping_add(dx_b.wrapping_mul(skip_x))
            .wrapping_add(row_off)
            .wrapping_mul(src_stride);
        let mut src_row_ptr = src_bits.wrapping_offset(off_row as isize).wrapping_offset(off_col as isize);
        loop {
            let mut col = 0isize;
            let mut src_px = src_row_ptr;
            loop {
                // SAFETY: the pointers move within the locked surfaces, as in the original.
                let s = unsafe { (src_px as *const u32).read_unaligned() };
                #[allow(clippy::cast_ptr_alignment, reason = "pixels are accessed with unaligned reads and writes")]
                // SAFETY: as above, the destination pixel of the locked surface.
                let p = unsafe { dst_row_ptr.offset(col * 4) }.cast::<u32>();
                // SAFETY: `p` is inside the locked surface; unaligned access.
                let dst_px = unsafe { p.read_unaligned() };
                // SAFETY: as above.
                unsafe { p.write_unaligned(alpha_blend(s, dst_px)) };
                src_px = src_px.wrapping_offset(src_col_step as isize);
                col += 1;
                if (col.trunc::<i32>()).wrapping_add(clip_x0) >= clip_x1 {
                    break;
                }
            }
            src_row_ptr = src_row_ptr.wrapping_offset(src_row_step as isize);
            dst_row_ptr = dst_row_ptr.wrapping_offset(dst_stride as isize);
            clip_y0 += 1;
            if clip_y0 >= clip_y1 {
                break;
            }
        }
        dst.unlock(0x8040);
    }
    src.unlock(0x8040);
}

/// Blends `color` into pixel (`x`, `y`) with weight `w` (0..256) without locking the buffer,
/// using its bit and stride layout. RGB is `(c*w + p*(256-w) + 0x80) >> 8` per channel,
/// except red, which is shifted left 8 bits, adds 0x8000 and is masked to 0xff0000 without the + 0x80.
/// Alpha is `0xff - (((~pa & 0xff)*(256-w) + 0x80) >> 8)`.
pub fn put_antialiased_pixel(buf: &dyn BufferInterface, x: i32, y: i32, color: u32, w: u32) {
    let iw = 0x100u32.wrapping_sub(w);
    let bits = buf.get_color_surface_bits();
    let stride = buf.get_color_surface_stride();
    let row = bits.wrapping_offset(stride.wrapping_mul(y).cast_unsigned().wrap::<isize>());
    #[allow(clippy::cast_ptr_alignment, reason = "pixels are accessed with unaligned reads and writes")]
    let p = row.wrapping_offset(x as isize * 4).cast::<u32>();
    // SAFETY: the pixel is inside the surface (a precondition of the original, which does not check).
    let px = unsafe { p.read_unaligned() };
    let r = ((px >> 16) & 0xff).wrapping_mul(iw).wrapping_add(((color >> 16) & 0xff).wrapping_mul(w));
    let g = ((px >> 8) & 0xff).wrapping_mul(iw).wrapping_add(((color >> 8) & 0xff).wrapping_mul(w)).wrapping_add(0x80);
    let b = (px & 0xff).wrapping_mul(iw).wrapping_add((color & 0xff).wrapping_mul(w)).wrapping_add(0x80);
    let a = (((px >> 24) ^ 0xff).wrapping_mul(iw).wrapping_add(0x80)) >> 8;
    let a = 0xffu32.wrapping_sub(a) << 24;
    let out = ((r << 8).wrapping_add(0x8000) & 0xff0000) | (g & 0xff00) | ((b >> 8) & 0xff) | a;
    // SAFETY: `p` is the destination pixel inside the locked surface (the caller's contract); unaligned access.
    unsafe { p.write_unaligned(out) };
}

// ---------------------------------------------------------------------------------------------
// ComplexViewOccupantFilter

/// Occupant filter used by the complex view. It is built on the base occupant filter and is
/// serializable.
pub struct ComplexViewOccupantFilter {
    pub me: Weak<Self>,
    /// The occupant filter this struct builds on.
    pub base: ::av_lib::occupant_filter::OccupantFilter,
    /// The list of occupant types, as unsigned integers.
    pub occupant_types: RefCell<Vec<u32>>,
    /// Network type list, a `Vec` of `u32`.
    pub network_types: RefCell<Vec<u32>>,
    /// Filter that forces pipe occupants to be included.
    pub pipe_filter: RefCell<Option<Rc<dyn OccupantFilterInterface>>>,
    /// Filter that forces subway occupants to be included.
    pub subway_filter: RefCell<Option<Rc<dyn OccupantFilterInterface>>>,
    st: RefCell<OccupantFilterState>,
}

/// Plain-data members of `ComplexViewOccupantFilter`, kept in one `Send + Sync` struct behind `st`.
#[derive(Clone)]
struct OccupantFilterState {
    /// The type list includes (0) or excludes (1).
    invert_types: u8,
    /// Same for the networks.
    invert_networks: u8,
    /// Includes lots without a finished building, and the props 0xab72fbb3 and 0xcb79919b.
    include_empty_lots: u8,
}

const _: () = {
    const fn plain<T: Send + Sync>() {}
    plain::<OccupantFilterState>();
};

crate::plain_state::plain_state_accessors!(ComplexViewOccupantFilter, st, {
    invert_types / put_invert_types: u8,
    invert_networks / put_invert_networks: u8,
    include_empty_lots / put_include_empty_lots: u8,
});

impl ComplexViewOccupantFilter {
    /// When `on` is true, stores the water occupant filter from the global network manager, used without a null check. When false, releases the stored filter.
    pub fn set_force_include_pipe_occupants(&self, on: bool) {
        let f = if on {
            Some(av_lib::sl_accessor::network_manager().expect("SL::NetworkManager()").get_water_occupant_filter())
        } else {
            None
        };
        *self.pipe_filter.borrow_mut() = f;
    }

    /// When `on` is true, stores the subway occupant filter from the global network manager, used without a null check. When false, releases the stored filter.
    pub fn set_force_include_subway_occupants(&self, on: bool) {
        let f = if on {
            Some(av_lib::sl_accessor::network_manager().expect("SL::NetworkManager()").get_subway_occupant_filter())
        } else {
            None
        };
        *self.subway_filter.borrow_mut() = f;
    }

    pub fn new() -> Rc<Self> {
        Rc::new_cyclic(|me| Self {
            me: me.clone(),
            base: ::av_lib::occupant_filter::OccupantFilter::new(),
            occupant_types: RefCell::new(Vec::new()),
            network_types: RefCell::new(Vec::new()),
            pipe_filter: RefCell::new(None),
            subway_filter: RefCell::new(None),
            st: RefCell::new(OccupantFilterState { invert_types: 0, invert_networks: 0, include_empty_lots: 0 }),
        })
    }
}

/// Releases the subway and water filters and drops the remaining fields. In Rust this is just the field drop. The release order between the two independent filters is not observable.
impl Drop for ComplexViewOccupantFilter {
    fn drop(&mut self) {
        self.subway_filter.get_mut().take();
        self.pipe_filter.get_mut().take();
    }
}

impl Object for ComplexViewOccupantFilter {
    // Exposes the occupant filter, serializable and unknown interfaces, as the base type does. AddRef and Release use the base's reference count with no extra side effect, so the defaults apply.
    framework::interfaces! { ComplexViewOccupantFilter {
        dyn OccupantFilterInterface,
        dyn Serializable,
        dyn Object,
    } }
}

impl OccupantFilterInterface for ComplexViewOccupantFilter {
    /// Decides whether an occupant is included. Building occupants: look up the lot at the first bounding city cell; if there is no lot or its state is below 2, the result is the `0x5a` flag. Otherwise it is the `0x58` flag XOR whether the type is in the type list. Network occupants (IID `0xa821ef94`) use the `0x59` flag XOR 1 when their first matching network type is in the list, or the `0x59` flag alone when none matches. Occupants not included this way are tested against the pipe and subway filters. Props with the `0x5a` flag also have their prop type checked (IIDs `0xab72fbb3` / `0xcb79919b`).
    fn is_occupant_included(&self, candidate: Option<&Rc<dyn OccupantInterface>>) -> bool {
        // The original does not check the pointer (it reads the vtable).
        let occ = candidate.expect("cSC4ComplexViewOccupantFilter::IsOccupantIncluded(nullptr)");
        let ty = occ.get_type();
        if ty == OCCUPANT_TYPE_BUILDING {
            let mut r = GridRect::<i32>::default();
            occ.get_bounding_city_cells(&mut r);
            let lm = ctx().lot_manager();
            let ok = match lm.get_lot(r.x1, r.y1, false) {
                Some(lot) => (lot.get_state().0.cast_signed()) >= 2,
                None => false,
            };
            if !ok {
                return self.include_empty_lots() != 0;
            }
        }
        let found = self.occupant_types.borrow().contains(&ty);
        let mut inc = self.invert_types() ^ u8::from(found);
        if ty == OCCUPANT_TYPE_NETWORK
            && inc != 0
            && let Some(net) = occ.as_network_occupant()
        {
            inc = self.invert_networks();
            for &t in self.network_types.borrow().iter() {
                if net.is_of_type(NetworkManager_eNetworkType(t)) {
                    inc ^= 1;
                    break;
                }
            }
        }
        if inc != 0 {
            return true;
        }
        if let Some(f) = self.pipe_filter.borrow().as_ref()
            && f.is_occupant_included(Some(occ))
        {
            return true;
        }
        if let Some(f) = self.subway_filter.borrow().as_ref()
            && f.is_occupant_included(Some(occ))
        {
            return true;
        }
        if ty != OCCUPANT_TYPE_PROP || self.include_empty_lots() == 0 {
            return false;
        }
        match occ.as_prop_occupant() {
            Some(p) => PROP_TYPES_FORCED.contains(&p.get_prop_type()),
            None => false,
        }
    }
    /// Always includes every occupant type.
    fn is_occupant_type_included(&self, _a0: u32) -> bool {
        true
    }
    /// Always includes every property holder.
    fn is_property_holder_included(&self, _a0: Option<&Rc<dyn PropertyHolderInterface>>) -> bool {
        true
    }
}

impl Serializable for ComplexViewOccupantFilter {
    /// Writes the filter: the u16 value 2, the type list, the network list, the `0x58` and `0x59` flags, whether the pipe and subway filters are set, the `0x5a` flag, then the base filter's data. The write calls are not checked for errors.
    fn write(&self, s: &dyn OStream) -> bool {
        s.set_uint16(2);
        let t = self.occupant_types.borrow();
        s.set_sint32(t.len().trunc::<i32>());
        for &v in t.iter() {
            s.set_uint32(v);
        }
        let n = self.network_types.borrow();
        s.set_sint32(n.len().trunc::<i32>());
        for &v in n.iter() {
            s.set_uint32(v);
        }
        s.set_uint8(self.invert_types());
        s.set_uint8(self.invert_networks());
        s.set_uint8(u8::from(self.pipe_filter.borrow().is_some()));
        s.set_uint8(u8::from(self.subway_filter.borrow().is_some()));
        s.set_uint8(self.include_empty_lots());
        Serializable::write(&self.base, s)
    }
    /// Returns false unless the version read is 2. The count is read as a signed 32-bit value and resizes the networks vector. The same index drives both loops, so a count the stream does not supply resizes to the end of the first loop.
    /// Each type is read straight into its element, so entries that are not written keep their old value or the zero from the resize. Networks are read through a temporary that keeps the last value read.
    /// Five flag bytes are read through one variable and tested against 0: two flags, Pipe, Subway and one more. Then the base occupant filter is read.
    /// Locals that are left uninitialized elsewhere start at zero here.
    fn read(&self, s: &dyn av_iface::IStream) -> bool {
        let mut version = 0u16;
        s.get_uint16(&mut version);
        if version != 2 {
            return false;
        }
        let mut n = 0i32;
        s.get_sint32(&mut n);
        self.occupant_types.borrow_mut().resize(i64::from(n).wrap::<usize>(), 0);
        n = 0;
        if !self.occupant_types.borrow().is_empty() {
            loop {
                let mut v = self.occupant_types.borrow()[i64::from(n).wrap::<usize>()];
                s.get_uint32(&mut v);
                self.occupant_types.borrow_mut()[i64::from(n).wrap::<usize>()] = v;
                let next = i64::from(n) + 1;
                n = next.trunc::<i32>();
                if self.occupant_types.borrow().len() as u64 <= next.cast_unsigned() {
                    break;
                }
            }
        }
        s.get_sint32(&mut n);
        self.network_types.borrow_mut().resize(i64::from(n).wrap::<usize>(), 0);
        n = 0;
        let mut tmp = 0u32;
        if !self.network_types.borrow().is_empty() {
            loop {
                s.get_uint32(&mut tmp);
                self.network_types.borrow_mut()[i64::from(n).wrap::<usize>()] = tmp;
                let next = i64::from(n) + 1;
                n = next.trunc::<i32>();
                if self.network_types.borrow().len() as u64 <= next.cast_unsigned() {
                    break;
                }
            }
        }
        let mut b = 0u8;
        s.get_uint8(&mut b);
        self.put_invert_types(u8::from(b != 0));
        s.get_uint8(&mut b);
        self.put_invert_networks(u8::from(b != 0));
        s.get_uint8(&mut b);
        self.set_force_include_pipe_occupants(b != 0);
        s.get_uint8(&mut b);
        self.set_force_include_subway_occupants(b != 0);
        s.get_uint8(&mut b);
        self.put_include_empty_lots(u8::from(b != 0));
        Serializable::read(&self.base, s)
    }
    framework::gzclsid! {
        /// Returns the class ID, `0xca0e3852`.
        return CLSID_COMPLEX_VIEW_OCCUPANT_FILTER
    }
}

use framework::x86::cvttss2si;

/// Where a city's cells land in a data view overlay of `width` x `height` pixels.
///
/// An original city (square, a power of two cells on a side) is stretched over the whole overlay, as the game draws
/// it. Any other city (rectangular, or giant with a side that is not a power of two) keeps its proportions and sits
/// exactly where the minimap draws its terrain picture, centred on the minimap's square, so the overlay lines up
/// with the map under it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OverlayFrame {
    /// The overlay pixel column of the city's first cell.
    pub left: i32,
    /// The overlay pixel line of the city's first cell.
    pub top: i32,
    /// The city's width in overlay pixels.
    pub width: i32,
    /// The city's depth in overlay pixels.
    pub height: i32,
    /// Whether the city uses the original stretched layout.
    pub original: bool,
}

impl OverlayFrame {
    /// The frame of a city of `cells_x` x `cells_z` cells in an overlay of `width` x `height` pixels.
    pub fn new(cells_x: i32, cells_z: i32, width: i32, height: i32) -> OverlayFrame {
        if cells_x <= 0 || cells_z <= 0 || (cells_x == cells_z && cells_x.cast_unsigned().is_power_of_two()) {
            return OverlayFrame { left: 0, top: 0, width, height, original: true };
        }
        let side = crate::win_mini_map::mini_map_size(0, 0, width, height).max(0).cast_unsigned();
        let p = crate::win_mini_map::TzPicture::of(cells_x.cast_unsigned(), cells_z.cast_unsigned(), side);
        OverlayFrame {
            left: p.left.cast_signed(),
            top: p.top.cast_signed(),
            width: p.width.cast_signed(),
            height: p.height.cast_signed(),
            original: false,
        }
    }

    /// The overlay pixel of the point `x`, `z`, in cells (fractions allowed), of a city of `cells_x` x `cells_z` cells.
    /// The original layout scales both axes by the overlay's width over the city's width, as the game does.
    pub fn cell_pixel(&self, x: f32, z: f32, cells_x: i32, cells_z: i32) -> (i32, i32) {
        let scale_x = self.width.to_f32_lossy() / cells_x.to_f32_lossy();
        if self.original {
            return ((x * scale_x).trunc_sat::<i32>(), (z * scale_x).trunc_sat::<i32>());
        }
        let scale_z = self.height.to_f32_lossy() / cells_z.to_f32_lossy();
        (self.left + (x * scale_x).trunc_sat::<i32>(), self.top + (z * scale_z).trunc_sat::<i32>())
    }

    /// The frame of the current city in an overlay of `width` x `height` pixels; the original layout without a city.
    pub fn of_city(width: i32, height: i32) -> OverlayFrame {
        match ctx().try_city() {
            Some(city) => OverlayFrame::new(city.cell_count_x(), city.cell_count_z(), width, height),
            None => OverlayFrame::new(0, 0, width, height),
        }
    }
}

/// Bilinear 16.16 resample of a byte grid to `rows` rows of `cols` bytes.
/// The step is `(n << 16) / m` and the start is `step / 2 - 0x8000`. Rows before the start use the first row, and rows past the last sample use the last row, with no fraction.
/// Columns interpolate between four neighbours, unsigned, unless past the last sample, which uses the first or last column. Vertical interpolation rounds `(d * fy + 0x8000) >> 16` as unsigned.
/// When `signed` is set, source bytes are sign-extended.
pub fn resample_grid(src: &[Vec<u8>], signed: bool, rows: i32, cols: i32) -> Vec<Vec<u8>> {
    let mut out = vec![vec![0u8; cols.max(0).wrap::<usize>()]; rows.max(0).wrap::<usize>()];
    let rd = |b: u8| if signed { i32::from(b.cast_signed()) } else { i32::from(b) };
    let src_rows = src.len().trunc::<u32>();
    let src_cols = src[0].len().trunc::<i32>();
    let dst_rows = out.len().trunc::<i32>();
    let dst_cols = out[0].len().trunc::<i32>();
    let fy_step = ((src_rows << 16).cast_signed()) / dst_rows;
    let fx_step = (src_cols << 16) / dst_cols;
    if dst_rows <= 0 {
        return out;
    }
    let x0 = fx_step / 2 - 0x8000;
    let ymax = (src_rows.wrapping_sub(1) << 16).cast_signed();
    let xmax = ((src_cols - 1).cast_unsigned()) << 16;
    let last_col = i64::from(src_cols - 1).wrap::<usize>();
    let mut y = fy_step / 2 - 0x8000;
    #[allow(clippy::needless_range_loop, reason = "the bound is dst_rows, kept as the original's count")]
    for r in 0..dst_rows.wrap::<usize>() {
        let (r0, r1, fy) = if y < 0 {
            (0usize, 0usize, 0i32)
        } else if y < ymax {
            let i = (y.cast_unsigned() >> 16) as usize;
            (i, i + 1, y & 0xffff)
        } else {
            let l = src_rows.wrapping_sub(1) as usize;
            (l, l, 0)
        };
        let (row0, row1) = (&src[r0], &src[r1]);
        let mut x = x0;
        #[allow(clippy::needless_range_loop, reason = "the bound is dst_cols, kept as the original's count")]
        for c in 0..dst_cols.max(0).wrap::<usize>() {
            let ix = x >> 16;
            let (top, diff) = if (x.cast_unsigned()) < xmax {
                let fx = x & 0xffff;
                let i = ix.wrap::<usize>();
                let (a, b, cc, d) = (rd(row0[i]), rd(row0[i + 1]), rd(row1[i]), rd(row1[i + 1]));
                let top = (b.wrapping_sub(a).wrapping_mul(fx).wrapping_add(0x8000) >> 16).wrapping_add(a);
                let bot = d.wrapping_sub(cc).wrapping_mul(fx).wrapping_add(0x8000) >> 16;
                (top, cc.wrapping_sub(top).wrapping_add(bot))
            } else {
                let i = if ix < 0 { 0 } else { last_col };
                let top = rd(row0[i]);
                (top, rd(row1[i]).wrapping_sub(top))
            };
            let v = (diff.wrapping_mul(fy).wrapping_add(0x8000).cast_unsigned() >> 16).cast_signed();
            let b = top.wrapping_add(v).wrapping_add(if signed { 0x80 } else { 0 });
            out[r][c] = b.trunc::<u8>();
            x = x.wrapping_add(fx_step);
        }
        y = y.wrapping_add(fy_step);
    }
    out
}

// ---------------------------------------------------------------------------------------------
// WinMapView

/// Highlight record: the occupant (a reference-counted handle), the visual effect (reference-counted), the intensity and the position.
/// Ordering compares the occupant's pointer.
#[derive(Clone)]
pub struct HighlightInfo {
    pub occupant: Option<Rc<dyn OccupantInterface>>,
    pub effect: Option<Rc<dyn VisualEffectInterface>>,
    pub intensity: f32,
    pub position: [f32; 3],
}

impl HighlightInfo {
    /// The key of cHighlightInfoLess: the occupant's address.
    pub fn key(&self) -> usize {
        self.occupant.as_ref().map_or(0, |o| Rc::as_ptr(o).cast::<()>() as usize)
    }
}

/// The COM faces that WinMapView asks of other objects.
mod seams {
    use super::*;

    /// The window is already queried; this only returns the `Rc<dyn WinMiniMapInterface>` face of the minimap child.
    pub fn as_mini_map(w: &WinRef) -> Option<Rc<dyn WinMiniMapInterface>> {
        crate::win_mini_map::WinMiniMap::concrete(w).map(|m| m as Rc<dyn WinMiniMapInterface>)
    }
    /// Advances the lot iterator: returns None if there is no owner or the iterator is at its end; otherwise moves to the next node and returns its lot.
    pub fn next_lot(it: &av_iface::SafeListIterator_Lot) -> Option<Rc<dyn LotInterface>> {
        it.next_value().map(|l| l.0)
    }
    /// Releases the lot iterator.
    pub fn release_lot_iterator(it: &Rc<av_iface::SafeListIterator_Lot>) {
        it.release();
    }
}

/// The map view. It implements the view manager and message target interfaces, and holds a window
/// generator with its window interface.
/// The fields after the window generator are specific to the map view.
pub struct WinMapView {
    pub me: Weak<WinMapView>,
    /// The window generator.
    pub r#gen: WinGen,
    st: RefCell<MapViewState>,
    /// A pointer to the `MarkedCellView`, used without checking by the display routines for standard
    /// grids.
    /// It is kept outside of `ints_1dc` so that it can hold the object; the other four ints stay in
    /// `ints_1dc`.
    pub marked_cells: RefCell<Option<Rc<crate::marked_cell_view::MarkedCellView>>>,
    /// The message server. Init writes it; the message hook and the data view setter use it without
    /// checking.
    /// Kept outside `ints_1dc` as `marked_cells`.
    pub msg_server: RefCell<Option<Rc<dyn framework::message2::MessageServer2Interface>>>,
    /// The 256 colors of the marked cells, indexed by grid value (a color >= `0x100_0000` marks the cell).
    pub cell_colors: RefCell<[u32; 256]>,
    /// The 256 ARGB colors of the map, one per grid value.
    pub map_colors: RefCell<[u32; 256]>,
    /// A set of `HighlightInfo` (the active highlights).
    pub highlights: RefCell<Vec<HighlightInfo>>,
    /// The new highlights (`AddNewHighlight`; multi insertion, after the equal ones).
    pub new_highlights: RefCell<Vec<HighlightInfo>>,
    /// A string: the name of the highlight effect (`ActivateHighlight`).
    pub highlight_effect: RefCell<String>,
    /// The occupancy grid (`UpdateOccupancyMap`).
    pub occupancy_grid: RefCell<Option<Rc<SimGrid<i16>>>>,
    /// A list of unsigned integers.
    pub hooked_message_ids: RefCell<Vec<u32>>,
    /// A list of unsigned integers.
    pub view_stack: RefCell<std::collections::VecDeque<u32>>,
    /// The view set by `SetDataView`, released in the destructor.
    pub custom_view: RefCell<Option<Rc<dyn av_iface::CustomView>>>,
}

/// Plain-data members of `WinMapView`, kept in one `Send + Sync` struct behind `st`.
#[derive(Clone)]
struct MapViewState {
    initialized: u8,
    /// Five ints, zeroed by the constructor.
    ints_1dc: [i32; 5],
    /// Two bytes; the constructor writes the 16-bit value 1 to them.
    flag_1f0: u8,
    marked_cells_in_renderer: u8,
    active: u8,
    /// The current data view.
    grid_view: i32,
    grid_mode: i32,
    /// Resamples the grid to the city's size.
    resample_grid: u8,
    /// Per-lot grid average.
    lot_average: u8,
    /// Mask of zone types (bit = `GetZoneType`) of the per-lot average.
    lot_average_zone_mask: u32,
    /// The divisor of `uint16_scale` and `sint16_scale` (set in `SetDataView`; 256 without the
    /// property 0x4a0b47ec).
    scale_divisor: i32,
    /// The 16.16 scale for the unsigned 16-bit grid display (read as 64 bits; written when the data
    /// view is set).
    uint16_scale: i64,
    /// The 16.16 scale for the signed 16-bit grid display (read as 64 bits).
    sint16_scale: i64,
    /// The highlights view (used by `UpdateHighlights` and `MergeNewHighlights`).
    highlight_view: i32,
    /// 8 bytes, zeroed.
    qword_a70: u64,
    /// ARGB color of the highlights' frame (Update: rectangle of the occupant's cells).
    highlight_rect_color: u32,
    /// ARGB color of the highlights' circle (Update: radius = intensity).
    highlight_circle_color: u32,
    /// Values 99 and 76 for the first two views (desirability, traffic).
    desirability_view: i32,
    traffic_view: i32,
    large_view: i32,
    traffic_mode: u8,
    /// Up to 8 bytes of property 0x6b7c5cdd (`SetDataView`; the count is `travel_type_count`).
    travel_types: [u8; 8],
    travel_type_count: u8,
    /// The legend (0x8a2871c4) appears in `ShowLargeWindow`.
    legend_visible: u8,
    current_view_instance: i32,
    base_view_state: [u8; 8],
    /// The system time in milliseconds, read when the view is constructed.
    last_update_time: i32,
    flag_aec: u8,
    /// The view has no data panel around it: the HTML HUD's own picker and legend stand in for the panel's
    /// windows, so the panel's buttons, legend and minimap are never created (see [`WinMapView::new_windowless`]).
    windowless: bool,
}

const _: () = {
    const fn plain<T: Send + Sync>() {}
    plain::<MapViewState>();
};

crate::plain_state::plain_state_accessors!(WinMapView, st, {
    initialized / put_initialized: u8,
    ints_1dc / put_ints_1dc: [i32; 5],
    flag_1f0 / put_flag_1f0: u8,
    marked_cells_in_renderer / put_marked_cells_in_renderer: u8,
    active / put_active: u8,
    grid_view / put_grid_view: i32,
    grid_mode / put_grid_mode: i32,
    resample_grid / put_resample_grid: u8,
    lot_average / put_lot_average: u8,
    lot_average_zone_mask / put_lot_average_zone_mask: u32,
    scale_divisor / put_scale_divisor: i32,
    uint16_scale / put_uint16_scale: i64,
    sint16_scale / put_sint16_scale: i64,
    highlight_view / put_highlight_view: i32,
    qword_a70 / put_qword_a70: u64,
    highlight_rect_color / put_highlight_rect_color: u32,
    highlight_circle_color / put_highlight_circle_color: u32,
    desirability_view / put_desirability_view: i32,
    traffic_view / put_traffic_view: i32,
    large_view / put_large_view: i32,
    traffic_mode / put_traffic_mode: u8,
    travel_types / put_travel_types: [u8; 8],
    travel_type_count / put_travel_type_count: u8,
    legend_visible / put_legend_visible: u8,
    current_view_instance / put_current_view_instance: i32,
    base_view_state / put_base_view_state: [u8; 8],
    last_update_time / put_last_update_time: i32,
    flag_aec / put_flag_aec: u8,
    windowless / put_windowless: bool,
});

thread_local! {
    /// The map views this crate created, kept typed next to the window handles they are held through.
    static MAP_VIEWS: av_iface::concrete_slot::ConcreteSlot<WinMapView> =
        const { av_iface::concrete_slot::ConcreteSlot::new() };
}

impl WinMapView {
    /// Creates the view with default state: the fields with starting values 1, 3, 99 and 76 set, all others zero, collections empty, and the timestamp set to the current system millisecond time.
    pub fn new_data(me: Weak<WinMapView>) -> WinMapView {
        WinMapView {
            me,
            r#gen: WinGen::new_data(),
            st: RefCell::new(MapViewState {
                initialized: 0,
                ints_1dc: [0; 5],
                flag_1f0: 1,
                marked_cells_in_renderer: 0,
                active: 0,
                grid_view: 0,
                grid_mode: 3,
                resample_grid: 0,
                lot_average: 0,
                lot_average_zone_mask: 0,
                scale_divisor: 0,
                uint16_scale: 0,
                sint16_scale: 0,
                highlight_view: 0,
                qword_a70: 0,
                highlight_rect_color: 0,
                highlight_circle_color: 0,
                desirability_view: 99,
                traffic_view: 76,
                large_view: 0,
                traffic_mode: 0,
                travel_types: [0; 8],
                travel_type_count: 0,
                legend_visible: 0,
                current_view_instance: 0,
                base_view_state: [0; 8],
                last_update_time: Time::get_millisecond_system_time().cast_signed(),
                flag_aec: 0,
                windowless: false,
            }),
            marked_cells: RefCell::new(None),
            msg_server: RefCell::new(None),
            cell_colors: RefCell::new([0; 256]),
            map_colors: RefCell::new([0; 256]),
            highlights: RefCell::new(Vec::new()),
            new_highlights: RefCell::new(Vec::new()),
            highlight_effect: RefCell::new(String::new()),
            occupancy_grid: RefCell::new(None),
            hooked_message_ids: RefCell::new(Vec::new()),
            view_stack: RefCell::new(std::collections::VecDeque::new()),
            custom_view: RefCell::new(None),
        }
    }

    /// `new WinMapView()`.
    pub fn new() -> Rc<WinMapView> {
        let rc = Rc::new_cyclic(|me| Self::new_data(me.clone()));
        let w: WinRef = rc.clone();
        win::Window::attach(&w);
        MAP_VIEWS.with(|s| s.publish(&rc));
        rc
    }

    /// The map view behind a window handle, read from this crate's typed slot. None for a window
    /// this crate did not create.
    pub fn concrete<I: ?Sized>(handle: &Rc<I>) -> Option<Rc<WinMapView>> {
        MAP_VIEWS.with(|s| s.get(handle))
    }

    /// A map view without its data panel, for the HTML HUD: the data-view state, the view stack and the city
    /// overlay work as usual, while the panel's windows (buttons, legend, data-view minimap) are never created.
    /// The view itself stays hidden.
    pub fn new_windowless() -> Rc<WinMapView> {
        let rc = Self::new();
        rc.put_windowless(true);
        rc.set_flag(VISIBLE, false);
        rc
    }

    /// Selects a data view the way the data panel's view buttons do, for a view without the panel: the panel counts
    /// as shown (with its first-show default desirability view), the view becomes the base view and the map shows
    /// it unless a tool's view is on the view stack. View 0 turns the data view off.
    pub fn select_base_view(&self, view: u32) {
        if self.desirability_view() == 99 {
            self.put_desirability_view(40);
        }
        self.set_fae4(1);
        self.set_base_view(view);
        self.put_large_view(view.cast_signed());
    }

    fn parent(&self) -> WinRef {
        // The original uses the pointer unchecked.
        self.get_parent_win().expect("cSC4WinMapView without GetParentWin")
    }

    /// Shows the large view. It works without a parent window, makes each window visible, and shows the legend according to the legend flag.
    pub fn show_large_window(&self) -> bool {
        let p = self.parent();
        set_window_visible(&*p, win_id::LARGE, true, false);
        set_window_visible(&*p, win_id::A, true, false);
        set_window_visible(&*p, win_id::B, true, false);
        set_window_visible(&*p, win_id::SMALL, false, false);
        set_window_visible(&*p, win_id::DESIRABLE, false, false);
        set_window_visible(&*p, win_id::TRAFFIC_A, false, false);
        set_window_visible(&*p, win_id::TRAFFIC_B, false, false);
        set_window_visible(&*p, win_id::LEGEND, self.legend_visible() != 0, false)
    }

    pub fn show_desirable_window(&self) -> bool {
        let p = self.parent();
        set_window_visible(&*p, win_id::DESIRABLE, true, false);
        set_window_visible(&*p, win_id::A, true, false);
        set_window_visible(&*p, win_id::B, true, false);
        set_window_visible(&*p, win_id::SMALL, false, false);
        set_window_visible(&*p, win_id::LARGE, false, false);
        set_window_visible(&*p, win_id::LEGEND, false, false);
        set_window_visible(&*p, win_id::TRAFFIC, false, false);
        set_window_visible(&*p, win_id::TRAFFIC_A, false, false);
        set_window_visible(&*p, win_id::TRAFFIC_B, false, false)
    }

    pub fn show_traffic_window(&self) -> bool {
        let p = self.parent();
        set_window_visible(&*p, win_id::DESIRABLE, true, false);
        set_window_visible(&*p, win_id::A, true, false);
        set_window_visible(&*p, win_id::B, true, false);
        set_window_visible(&*p, win_id::SMALL, false, false);
        set_window_visible(&*p, win_id::LARGE, false, false);
        set_window_visible(&*p, win_id::LEGEND, false, false);
        set_window_visible(&*p, win_id::TRAFFIC, true, false);
        set_window_visible(&*p, win_id::TRAFFIC_A, true, false);
        set_window_visible(&*p, win_id::TRAFFIC_B, true, false)
    }

    pub fn show_small_window(&self) -> bool {
        let p = self.parent();
        set_window_visible(&*p, win_id::SMALL, true, false);
        set_window_visible(&*p, win_id::A, true, false);
        set_window_visible(&*p, win_id::LARGE, false, false);
        set_window_visible(&*p, win_id::DESIRABLE, false, false);
        set_window_visible(&*p, win_id::B, false, false);
        set_window_visible(&*p, win_id::LEGEND, false, false)
    }

    /// Hides the legend's text and color lines in the parent window and invalidates the window and its parents.
    /// View 0 hides only the title and legend and leaves the legend flag alone. Other views read their palette (colors, texts, and a title with a default) from the view's effects.
    /// For each non-null color, draws a swatch at a fixed position, with its text to the left when the index is at most the text count, measured with the system font minus margins. Rows advance by the height plus 17, rounded down to a multiple of 18.
    /// When the index equals the text count, the text read is past the end of the list; this port uses the first entry instead.
    /// Finally sets the legend flag for view 3; the legend shows only if the parent's large-window button is visible.
    pub fn display_legend(&self, view: u32) {
        use av_lib::sl_string::SLString;
        use av_win::controls::flat_rect::as_flat_rect;
        use av_win::controls::text::{WinTextInterface, as_text};
        use framework::math::Rect;

        const ROW_TEXT: u32 = 0x8a90_9e00;
        const ROW_COLOR: u32 = 0x8a90_9e10;
        const TITLE: u32 = 0x8a90_9d6a;
        const STRING_GROUP: u32 = 0x6a23_1eaa;
        const DEFAULT_TITLE: u32 = 0x2a5e_854f;
        const FONT_ID: u32 = 0xe9c8_6b5f;

        if self.windowless() {
            // No legend window: the HUD reads the legend from the same view exemplar.
            return;
        }
        let child = |p: &WinRef, id: u32| -> WinRef {
            // The original uses the child unchecked (the interface lookup on a null crashes).
            p.get_child_window_from_id_recursive(id).unwrap_or_else(|| panic!("DisplayLegend: no window {id:#x}"))
        };
        let set_title = |p: &WinRef, instance: u32| {
            let t = child(p, TITLE);
            if let Some(text) = as_text(&*t) {
                let s = SLString::from_ids(STRING_GROUP, instance, true);
                text.set_caption(s.string.to_char());
            }
        };

        for id in ROW_TEXT..ROW_TEXT + 9 {
            let p = self.parent();
            set_window_visible(&*p, id + 0x10, false, false);
            set_window_visible(&*p, id, false, false);
        }
        let p = self.parent();
        child(&p, ROW_TEXT).invalidate_self_and_parents();

        if view == 0 {
            set_title(&p, DEFAULT_TITLE);
            set_window_visible(&*self.parent(), win_id::LEGEND, false, false);
            return;
        }

        let instance = view.wrapping_add(0x4a0b_6800);
        let key = PersistResourceKey { type_id: 0x6534_284a, group_id: 0x690f_693f, instance_id: instance };
        let res = av_iface::sl::rm_get::<dyn av_iface::ResExemplarInterface>(&*ctx().rm(), &key);
        if let Some(ex) = res {
            let holder = ex.as_isc_property_holder().expect("AsISCPropertyHolder");
            let mut colors = Vec::new();
            let mut strings = Vec::new();
            let mut title = DEFAULT_TITLE;
            prop_u32s(&*holder, 0x4a0b_47f2, &mut colors);
            prop_u32s(&*holder, 0x4a0b_47f3, &mut strings);
            prop_u32(&*holder, 0x4a0b_47f4, &mut title);
            let p = self.parent();
            set_title(&p, title);
            let font = av_win::services::wcm().expect("RZ::WCM()").system_font(FONT_ID.cast_signed());
            let mut y = 0i32;
            for (i, &color) in colors.iter().enumerate() {
                if color == 0 {
                    continue;
                }
                let w = child(&self.parent(), ROW_COLOR + i.trunc::<u32>());
                if let Some(fr) = as_flat_rect(&*w) {
                    let top = y + 61;
                    let r = Rect::new(371, top, w.get_w() + 371, w.get_h() + top);
                    w.set_flag(VISIBLE, true);
                    w.set_area_rect(&r);
                    let gw = fr.as_igz_win().expect("AsIGZWin");
                    let native = gw.make_fill_color(
                        (color >> 16).trunc::<u8>(),
                        (color >> 8).trunc::<u8>(),
                        color.trunc::<u8>(),
                    );
                    fr.iface_set_fill_color_native(native);
                }
                if strings.len() < i {
                    continue;
                }
                let w = child(&self.parent(), ROW_TEXT + i.trunc::<u32>());
                let Some(text) = as_text(&*w) else { continue };
                let (gx, gy) = text.get_gutters();
                let top = y + 24;
                let mut r = Rect::new(278, top, w.get_w() + 278, w.get_h() + top);
                let mut s = SLString::from_ids(STRING_GROUP, strings.get(i).copied().unwrap_or(0), true);
                w.set_flag(VISIBLE, true);
                w.set_area_rect(&r);
                text.set_caption(s.string.to_char());
                r.right -= i32::from(gx) * 2;
                r.bottom -= i32::from(gy) * 2;
                s.string.trim();
                let f = font.as_ref().expect("SystemFont(0xe9c86b5f)");
                f.calculate_text_area(s.string.to_char().as_bytes(), &mut r, true, true);
                let h = (r.bottom - r.top).wrapping_add(17);
                y = y.wrapping_add(h).wrapping_sub(((h.cast_unsigned()) % 18).cast_signed());
            }
        }

        if instance == 0x4a0b_6803 {
            self.put_legend_visible(1);
            if child(&self.parent(), win_id::LARGE).get_flag(VISIBLE) {
                set_window_visible(&*self.parent(), win_id::LEGEND, true, false);
            }
        } else {
            self.put_legend_visible(0);
            set_window_visible(&*self.parent(), win_id::LEGEND, false, false);
        }
    }

    /// Initializes the minimap child of the parent: sets its flags, makes the default zone color transparent, and sets zone colors 1 through 9.
    pub fn init_window(&self) {
        let p = self.parent();
        let Some(w) = p.get_child_as_recursive(ID_MINI_MAP, av_iface::IID_WIN_MINI_MAP) else { return };
        let Some(mm) = seams::as_mini_map(&w) else { return };
        mm.set_flags(u32::MAX, 0);
        mm.set_default_zone_color_to_trans();
        for (i, &c) in MINI_MAP_ZONE_COLORS.iter().enumerate() {
            mm.set_zone_color(i.trunc::<u32>() + 1, c);
        }
    }

    /// Places a new highlight at the center of the occupant's lot, or at the occupant's position if it has no lot. Turns the occupant's highlight on and inserts it into the new-highlights set after entries with the same key.
    /// The inserted entry has no effect, the given intensity and that position.
    pub fn add_new_highlight(&self, occ: &Rc<dyn OccupantInterface>, intensity: f32) {
        let mut position = [0f32; 3];
        let lm = ctx().lot_manager();
        match lm.get_occupant_lot(Some(occ)) {
            None => occ.get_position(&mut position),
            Some(lot) => lot.get_center(&mut position),
        }
        occ.set_highlight(1, false);
        let info = HighlightInfo { occupant: Some(occ.clone()), effect: None, intensity, position };
        let k = info.key();
        let mut v = self.new_highlights.borrow_mut();
        let at = v.partition_point(|h| h.key() <= k);
        v.insert(at, info);
    }

    /// If the effect name is not empty, creates the visual effect. Its transform has type 2 and subtype 1 when the scale is 1.0, otherwise 3; the rotation is identity, and the translation is the position and scale.
    /// Sets the source transform, starts the effect, and stores it on the highlight.
    pub fn activate_highlight(&self, info: &mut HighlightInfo) {
        let name = self.highlight_effect.borrow().clone();
        if name.is_empty() {
            return;
        }
        let em = ctx().effects_manager();
        let mut eff: Option<Rc<dyn VisualEffectInterface>> = None;
        if em.create_visual_effect_by_name(&name, &mut eff) {
            let e = eff.clone().expect("CreateVisualEffect true without effect");
            let scale = info.intensity + info.intensity;
            let mut t = Transform { generation: 2, flags: if scale == 1.0f32 { 1 } else { 3 }, ..Default::default() };
            t.rot.rows[0].x = 1.0;
            t.rot.rows[1].y = 1.0;
            t.rot.rows[2].z = 1.0;
            t.trans_scale = [info.position[0], info.position[1], info.position[2], scale];
            e.set_source_transform(&t);
            e.start(VisualEffectTransitionType(0));
            info.effect = Some(e);
        }
    }

    /// Merges the new highlights into the active ones; both are ordered by occupant pointer.
    /// Active entries that are smaller leave: their highlight is turned off and their effect stopped. New entries that are smaller are activated and join the active set.
    /// On equal keys: if the occupant is non-null, both sides just advance. If it is null, the old effect is stopped, the new one is activated, and the active entry takes its occupant, effect, intensity and position.
    /// Remaining entries on either side are handled as above; the new set is emptied. Returns whether anything changed.
    pub fn merge_new_highlights(&self) -> bool {
        fn deactivate(h: &HighlightInfo) {
            if let Some(o) = &h.occupant {
                o.set_highlight(0, false);
            }
            if let Some(e) = &h.effect {
                e.stop(VisualEffectTransitionType(0));
            }
        }
        let mut new = std::mem::take(&mut *self.new_highlights.borrow_mut());
        let mut old = self.highlights.borrow().clone();
        let mut changed = false;
        let (mut i, mut j) = (0usize, 0usize);
        let key = |h: &HighlightInfo| h.key().wrap::<i64>();
        while i < old.len() {
            if j == new.len() {
                changed = true;
                for h in old.drain(i..) {
                    deactivate(&h);
                }
                break;
            }
            let (ko, kn) = (key(&old[i]), key(&new[j]));
            // The three-way split mirrors the original's tree walk.
            #[allow(clippy::comparison_chain)]
            if ko < kn {
                deactivate(&old[i]);
                old.remove(i);
                changed = true;
            } else if kn < ko {
                self.activate_highlight(&mut new[j]);
                // __find_leaf with the hint: enters before old[i], after the equal ones.
                let at = old[..i].partition_point(|h| key(h) <= kn);
                old.insert(at, new[j].clone());
                i += 1;
                j += 1;
                changed = true;
            } else {
                if old[i].occupant.is_none() {
                    if let Some(e) = &old[i].effect {
                        e.stop(VisualEffectTransitionType(0));
                    }
                    self.activate_highlight(&mut new[j]);
                    old[i] = new[j].clone();
                    changed = true;
                }
                i += 1;
                j += 1;
            }
        }
        if j < new.len() {
            changed = true;
        }
        for h in &mut new[j..] {
            self.activate_highlight(h);
            let k = key(h);
            let at = old.partition_point(|o| key(o) <= k);
            old.insert(at, h.clone());
        }
        *self.highlights.borrow_mut() = old;
        drop(new);
        changed
    }

    /// Draws an unsigned byte grid with no bias applied, using the shared drawing body.
    pub fn display_standard_uint8_grid(&self, grid: &[Vec<u8>], buf: &dyn BufferInterface, w: f32, h: f32) {
        self.display_grid_bytes(grid, false, buf, w, h);
    }

    /// Draws a signed byte grid, like the unsigned version, with sign-extended reads during resampling and averaging. Generated bytes get 0x80 added, and the color index is `XORed` with 0x80.
    pub fn display_standard_sint8_grid(&self, grid: &[Vec<i8>], buf: &dyn BufferInterface, w: f32, h: f32) {
        let bytes: Vec<Vec<u8>> = grid.iter().map(|r| r.iter().map(|&v| v.cast_unsigned()).collect()).collect();
        self.display_grid_bytes(&bytes, true, buf, w, h);
    }

    /// Converts each float to an integer by truncation; out-of-range values become `i32::MIN`. The result is drawn as a byte grid, with rows sized by the first row.
    pub fn display_standard_float32_grid_as_uint8(&self, grid: &[Vec<f32>], buf: &dyn BufferInterface, w: f32, h: f32) {
        let cols = grid.first().map_or(0, std::vec::Vec::len);
        let out: Vec<Vec<u8>> =
            grid.iter().map(|r| (0..cols).map(|c| cvttss2si(r[c]).trunc::<u8>()).collect()).collect();
        self.display_standard_uint8_grid(&out, buf, w, h);
    }

    /// Scales each value by the factor and shifts right 16, then adds 128 to get the byte. Values outside 0..=255 saturate: overflow becomes 0xff and underflow becomes 0. Then draws as a byte grid.
    pub fn display_standard_sint16_grid_scaled(&self, grid: &[Vec<i16>], buf: &dyn BufferInterface, w: f32, h: f32) {
        let cols = grid.first().map_or(0, std::vec::Vec::len);
        let scale = self.sint16_scale();
        let out: Vec<Vec<u8>> = grid
            .iter()
            .map(|r| {
                (0..cols)
                    .map(|c| {
                        let v = ((scale.wrapping_mul(i64::from(r[c])).cast_unsigned()) >> 16).trunc::<u32>();
                        let b = v.wrapping_add(128);
                        if b > 255 {
                            ((-129i32).wrapping_sub(v.cast_signed()) >> 31).trunc::<u8>()
                        } else {
                            b.trunc::<u8>()
                        }
                    })
                    .collect()
            })
            .collect();
        self.display_standard_uint8_grid(&out, buf, w, h);
    }

    /// Scales each value by the factor and shifts right 16 as unsigned. Results of 255 or more (checked on the low 32 bits) become 0xff. Rows are sized by the first row, then drawn as a byte grid.
    pub fn display_standard_uint16_grid_scaled(&self, grid: &[Vec<u16>], buf: &dyn BufferInterface, w: f32, h: f32) {
        let cols = grid.first().map_or(0, std::vec::Vec::len);
        let scale = self.uint16_scale().cast_unsigned();
        let out: Vec<Vec<u8>> = grid
            .iter()
            .map(|r| {
                (0..cols)
                    .map(|c| {
                        let v = (scale.wrapping_mul(u64::from(r[c])) >> 16).trunc::<u32>();
                        if v >= 255 { 0xff } else { v.trunc::<u8>() }
                    })
                    .collect()
            })
            .collect();
        self.display_standard_uint8_grid(&out, buf, w, h);
    }

    /// On first use, creates the occupancy grid (initialized, with tract size 1 and a fixed instance ID).
    /// Copies the developer's population map into it. With the same shift, cells are copied one by one. A coarser grid averages the 2^d by 2^d source cells by summing and shifting right by d per axis. A finer grid repeats each source cell across its block.
    /// Finally processes the occupancy and capacity maps together, dividing occupancy by capacity as a percentage. The maps are used without checking for null.
    pub fn update_occupancy_map(&self, dev: &dyn GrowthDeveloperInterface) {
        if self.occupancy_grid.borrow().is_none() {
            let g = SimGrid::<i16>::new();
            framework::refcount::add_ref(&*g); // Takes an extra COM reference on the object.
            g.init();
            g.set_tract_size(1);
            g.set_instance_id(0x89d5_c471);
            *self.occupancy_grid.borrow_mut() = Some(g);
        }
        let pop = dev.get_population_map().expect("GetPopulationMap");
        let cap = dev.get_capacity_map().expect("GetCapacityMap");
        let grid = self.occupancy_grid.borrow().clone().expect("+0xa98");
        let shift = grid.get_tract_shift();
        let cx = grid.get_tract_count_x();
        let cz = grid.get_tract_count_z();
        let dst = grid.get_grid_data();
        let src_shift = pop.get_tract_shift();
        let src_cx = pop.get_tract_count_x();
        let src_cz = pop.get_tract_count_z();
        let src = pop.get_grid_data();
        let d = &dst;
        let s = &src;
        let diff = shift.wrapping_sub(src_shift);
        if diff == 0 {
            for x in 0..cx {
                for z in 0..cz {
                    d[x.wrap::<usize>()][z.wrap::<usize>()].set(s[x.wrap::<usize>()][z.wrap::<usize>()].get());
                }
            }
        } else if shift > src_shift {
            let sh = diff.cast_unsigned();
            for x in 0..cx {
                for z in 0..cz {
                    let (z0, z1) = (z.wrapping_shl(sh), (z + 1).wrapping_shl(sh));
                    let mut sum = 0i32;
                    for xx in x.wrapping_shl(sh)..(x + 1).wrapping_shl(sh) {
                        let row = &s[xx.wrap::<usize>()];
                        for zz in z0..z1 {
                            sum = sum.wrapping_add(i32::from(row[zz.wrap::<usize>()].get()));
                        }
                    }
                    d[x.wrap::<usize>()][z.wrap::<usize>()].set(sum.wrapping_shr(sh).wrapping_shr(sh).trunc::<i16>());
                }
            }
        } else {
            let sh = u32::from(src_shift.wrapping_sub(shift).trunc::<u8>());
            for x in 0..src_cx {
                let (x0, x1) = (x.wrapping_shl(sh), (x + 1).wrapping_shl(sh));
                for z in 0..src_cz {
                    let (z0, z1) = (z.wrapping_shl(sh), (z + 1).wrapping_shl(sh));
                    if x0 < x1 {
                        let v = s[x.wrap::<usize>()][z.wrap::<usize>()].get();
                        for xx in x0..x1 {
                            for zz in z0..z1 {
                                d[xx.wrap::<usize>()][zz.wrap::<usize>()].set(v);
                            }
                        }
                    }
                }
            }
        }
        process_two_grids_with_callback_i16_u16(&*grid, &*cap, &mut |a, b| divide(a, b));
    }

    /// Draws `grid` (rows along x, columns along z) into `frame` of the locked buffer, one pixel at a time: each
    /// pixel shows the grid cell under it, so a grid larger than the frame is shrunk and a smaller one is enlarged.
    /// Pixels outside the buffer are skipped. Used when the original block drawing would not fit the buffer or the
    /// city is not drawn in the original layout.
    fn blit_grid_in_frame(
        &self,
        grid: &[Vec<u8>],
        frame: &OverlayFrame,
        buf: &dyn BufferInterface,
        idx: &dyn Fn(u8) -> usize,
    ) {
        let rows = grid.len();
        let cols = grid.first().map_or(0, Vec::len);
        let (fw, fh) = (frame.width.max(0).wrap::<usize>(), frame.height.max(0).wrap::<usize>());
        if rows == 0 || cols == 0 || fw == 0 || fh == 0 || !buf.lock(0x8040) {
            return;
        }
        let area = buf.get_buffer_area();
        let (bw, bh) = ((area.right - area.left).max(0), (area.bottom - area.top).max(0));
        let bits = buf.get_color_surface_bits();
        let stride = buf.get_color_surface_stride().cast_unsigned() as usize;
        let colors = self.map_colors.borrow();
        for py in 0..fh {
            let y = frame.top + py.trunc::<i32>();
            if !(0..bh).contains(&y) {
                continue;
            }
            let c = (py * cols / fh).min(cols - 1);
            for px in 0..fw {
                let x = frame.left + px.trunc::<i32>();
                if !(0..bw).contains(&x) {
                    continue;
                }
                let r = (px * rows / fw).min(rows - 1);
                let col = colors[idx(grid[r][c])].swap_bytes().rotate_right(8);
                let at = y.wrap::<usize>() * stride + x.wrap::<usize>() * 4;
                // SAFETY: pixel (x, y) lies inside the locked buffer (both are clipped to its area above).
                unsafe { bits.add(at).cast::<u32>().write_unaligned(col) };
            }
        }
        buf.unlock(0x8040);
    }

    /// Shared body of the unsigned and signed 8-bit grid displays; `signed` selects the signed version.
    ///
    /// 1. If the resample flag is set and the city's cell counts (X and Z) are larger than the grid: bilinearly resample (16.16 fixed point) to the city's size, display that with the city's cell widths in X and Z, and stop.
    /// 2. If the per-lot averaging flag is set: draw from a zeroed copy in which each lot whose zone type is in the zone mask gets the rounded average of the grid over its bounding rectangle.
    /// 3. In the locked buffer: cell (row r, column c) is a block of `sx x sy` pixels at (r*sx, c*sy), colored from the color table with R and B swapped. sx and sy double while the buffer area exceeds the grid.
    /// 4. If the marked-cells flag is set: cells whose color in the marked-cell color table is >= `0x100_0000` go to the marked-cell view. It is cleared, given those cells and colors, and its cell size is set to (w, h).
    fn display_grid_bytes(&self, grid: &[Vec<u8>], signed: bool, buf: &dyn BufferInterface, w: f32, h: f32) {
        let area = buf.get_buffer_area();
        let rows = grid.len().trunc::<i32>();
        let cols = grid[0].len();
        if self.resample_grid() != 0 {
            let city = ctx().city();
            let cx = city.cell_count_x();
            let cz = city.cell_count_z();
            if cx > rows || cz > cols.trunc::<i32>() {
                let out = resample_grid(grid, signed, cx, cz);
                let wx = city.cell_width_x();
                let wz = city.cell_width_z();
                return self.display_standard_uint8_grid(&out, buf, wx, wz);
            }
        }
        let bias: u8 = if signed { 0x80 } else { 0 };
        let mut copy: Vec<Vec<u8>> = Vec::new();
        let use_copy = self.lot_average() != 0;
        if use_copy {
            let city = ctx().city();
            city.cell_count_x();
            city.cell_count_z();
            // The copy has the grid's shape: it is drawn in the grid's place.
            copy = vec![vec![0u8; cols]; rows.max(0).wrap::<usize>()];
            let mask = self.lot_average_zone_mask();
            city.cell_count_x();
            city.cell_count_z();
            let lm = ctx().lot_manager();
            let it = lm.get_safe_lot_iterator();
            while let Some(lot) = seams::next_lot(&it) {
                let zt = lot.get_zone_type().cast_unsigned();
                if (mask >> (zt & 31)) & 1 == 0 {
                    continue;
                }
                let mut r = GridRect::<i32>::default();
                lot.get_bounding_rect(&mut r);
                let n = r.x2.wrapping_add(1).wrapping_sub(r.x1).wrapping_mul(r.y2.wrapping_add(1).wrapping_sub(r.y1));
                let mut sum = 0i32;
                if r.x1 <= r.x2 {
                    for x in r.x1..=r.x2 {
                        let mut y = r.y1;
                        while y != r.y2.wrapping_add(1) {
                            let b = grid[x.wrap::<usize>()][y.wrap::<usize>()];
                            sum = sum.wrapping_add(if signed { i32::from(b.cast_signed()) } else { i32::from(b) });
                            y = y.wrapping_add(1);
                        }
                    }
                }
                let half = n / 2;
                let v = if sum < 0 {
                    let q = (sum - half) / n;
                    if q == 0 { -1 } else { q }
                } else {
                    let q = (sum + half) / n;
                    if q == 0 { 1 } else { q }
                };
                let fill = (v.trunc::<u8>()).wrapping_add(bias);
                if r.x1 <= r.x2 {
                    for x in r.x1..=r.x2 {
                        if r.y2 + 1 > r.y1 {
                            copy[x.wrap::<usize>()][r.y1.wrap::<usize>()..(r.y2 + 1).wrap::<usize>()].fill(fill);
                        }
                    }
                }
            }
            // Releases the lot iterator.
            seams::release_lot_iterator(&it);
        }
        let g: &[Vec<u8>] = if use_copy { &copy } else { grid };
        let idx = |b: u8| (b ^ bias) as usize;

        let (bw, bh) = (area.right - area.left, area.bottom - area.top);
        let mut gw = bw;
        let mut gh = bh;
        let mut sx = 1i32;
        while gw > rows {
            sx <<= 1;
            gw >>= 1;
        }
        let mut sy = 1i32;
        while gh > cols.trunc::<i32>() {
            sy <<= 1;
            gh >>= 1;
        }
        let frame = OverlayFrame::of_city(bw, bh);
        let fits =
            i64::from(rows) * i64::from(sx) <= i64::from(bw) && cols.trunc::<i64>() * i64::from(sy) <= i64::from(bh);
        if !(frame.original && fits) {
            self.blit_grid_in_frame(g, &frame, buf, &idx);
        } else if buf.lock(0x8040) {
            let bits = buf.get_color_surface_bits();
            let stride = buf.get_color_surface_stride();
            let colors = self.map_colors.borrow();
            for r in 0..rows.max(0).wrap::<usize>() {
                // SAFETY: row `r` of the locked surface; the grid fits the buffer (checked above: sx * rows, sy * cols).
                let mut p = unsafe { bits.offset((r.cast_signed()) * (sx as isize) * 4) };
                for c in 0..cols {
                    let col = colors[idx(g[r][c])].swap_bytes().rotate_right(8);
                    for k in 0..sy.max(0) as isize {
                        #[allow(
                            clippy::cast_ptr_alignment,
                            reason = "pixels are accessed with unaligned reads and writes"
                        )]
                        // SAFETY: line `k` of the cell (k < sy) inside the locked surface.
                        let q = (unsafe { p.offset(k * stride as isize) }).cast::<u32>();
                        for n in 0..sx.max(0).wrap::<usize>() {
                            // SAFETY: pixel `n` of the cell (n < sx) inside the locked surface.
                            let qn = unsafe { q.add(n) };
                            // SAFETY: `qn` is inside the surface; unaligned write.
                            unsafe { qn.write_unaligned(col) };
                        }
                    }
                    // SAFETY: the next cell column of the same locked surface.
                    p = unsafe { p.offset(stride as isize * sy as isize) };
                }
            }
            buf.unlock(0x8040);
        }

        if self.marked_cells_in_renderer() != 0 {
            let mut points = Vec::new();
            let mut cell_colors = Vec::new();
            let table = self.cell_colors.borrow();
            for r in 0..rows.max(0).wrap::<usize>() {
                for c in 0..cols {
                    let col = table[idx(g[r][c])];
                    if col >= 0x0100_0000 {
                        points.push(GridPoint { x: r.trunc::<i32>(), y: c.trunc::<i32>() });
                        cell_colors.push(col);
                    }
                }
            }
            let mcv = self.marked_cells.borrow().clone().expect("cSC4WinMapView +0x1e8 SC4MarkedCellView");
            // Inlined body of clearing the marked cells.
            mcv.clear_marked_cells();
            mcv.add_marked_cells(&points);
            mcv.set_cell_colors(&cell_colors);
            mcv.set_cell_size(w, h);
        }
    }
}

/// Computes floor(x) with a rounding trick: rounds x - 0.5 to the nearest integer, then adds one when x equals that value plus one. This is correct even when ties round to even.
pub fn magic_floor(x: f32) -> i32 {
    let i = (((x + -0.5f32) + 12582912.0f32).to_bits().cast_signed()).wrapping_sub(0x4b40_0000);
    let j = i.wrapping_add(1);
    if x == j.to_f32_lossy() { j } else { i }
}

/// Computes ceil(x) with the same trick, using x + 0.5 and subtracting one.
pub fn magic_ceil(x: f32) -> i32 {
    let i = (((x + 0.5f32) + 12582912.0f32).to_bits().cast_signed()).wrapping_sub(0x4b40_0000);
    let j = i.wrapping_sub(1);
    if x == j.to_f32_lossy() { j } else { i }
}

/// A copy of a simulation grid's values, row by row, for drawing.
fn grid_rows<T: Copy + 'static>(g: &dyn SimGridInterface<T>) -> Vec<Vec<T>> {
    g.get_grid_data().iter().map(|row| row.iter().map(Cell::get).collect()).collect()
}

/// Calls from Update and `DrawTransportationPotholeDecals` to SL services.
mod update_seams {
    use super::*;
    use av_iface::prelude::ctx;

    /// Adds the marked-cell view to the renderer as a 3D view object.
    pub fn renderer_add_marked_cell_view(mcv: &Rc<crate::marked_cell_view::MarkedCellView>, a: i32, b: u32) {
        let r = renderer_3d().expect("SL::spRenderer (the original does not check)");
        let vo: Rc<dyn av_iface::ViewObject3DInterface> = mcv.clone();
        r.add_view_object(Some(&vo), a, b);
    }
    /// Returns the current camera rotation from the camera control.
    pub fn camera_rotation() -> i32 {
        let r = renderer_3d().expect("SL::spRenderer (the original does not check)");
        let cc = r.get_camera_control().expect("GetCameraControl null (the original dereferences it)");
        cc.get_rotation()
    }
    /// `SL::spGF` as GimexFactoryInterface (the slot is `dyn Any`, stored as `Rc<dyn GimexFactoryInterface>`,
    /// as in `av_lib::sl_buffer`).
    pub fn gimex_factory() -> Rc<dyn av_iface::GimexFactoryInterface> {
        ctx().gf()
    }
    /// Creates a buffer from a persisted resource key. The interface slot is still raw: the key is passed as a raw pointer and the buffer as a pointer to an optional shared handle.
    pub fn create_from_resource(
        gf: &dyn av_iface::GimexFactoryInterface,
        key: &PersistResourceKey,
        flags: u32,
        out: &mut Option<Rc<dyn BufferInterface>>,
        color: i32,
    ) {
        let mut k = PersistResourceKey { type_id: key.type_id, group_id: key.group_id, instance_id: key.instance_id };
        gf.create_from_resource(
            (&raw mut k).cast::<std::ffi::c_void>(),
            flags,
            std::ptr::from_mut::<Option<Rc<dyn BufferInterface>>>(out).cast::<std::ffi::c_void>(),
            color,
        );
    }
}

impl WinMapView {
    /// Makes the button exclusive in the mode group, sets the base view and the legend, and stores the view. If the parent's flag window is visible, shows the large window.
    /// Returns the flag value, or the result of showing the large window.
    pub fn on_view_mode_button_selected(&self, button: u32, view: i32) -> bool {
        do_button_exclusion(&*self.parent(), 0x5001, 17, button);
        self.set_base_view(view.cast_unsigned());
        self.display_legend(view.cast_unsigned());
        let w = self.parent().get_child_window_from_id_recursive(win_id::DESIRABLE);
        let mut r = match w {
            Some(w) => w.get_flag(VISIBLE),
            None if self.windowless() => false,
            None => panic!("OnViewModeButtonSelected: no window 0xaa32bcd5"),
        };
        if r {
            r = self.show_large_window();
        }
        self.put_large_view(view);
        r
    }

    /// Makes the button exclusive in the desirability group, sets the base view, displays the legend, and stores the view.
    pub fn on_desirability_mode_button_selected(&self, button: u32, view: i32) {
        do_button_exclusion(&*self.parent(), 0x6001, 12, button);
        self.set_base_view(view.cast_unsigned());
        self.display_legend(view.cast_unsigned());
        self.put_desirability_view(view);
    }

    /// Makes the button exclusive in the traffic group, sets the base view, displays the legend, and stores the view.
    pub fn on_traffic_mode_button_selected(&self, button: u32, view: i32) {
        do_button_exclusion(&*self.parent(), 0x8003, 10, button);
        self.set_base_view(view.cast_unsigned());
        self.display_legend(view.cast_unsigned());
        self.put_traffic_view(view);
    }

    /// Runs only when a flag is set. Clears a related byte. If the marked cells are enabled and not yet handed to the renderer, adds them and sets the flag. Records the current time.
    /// If the parent has no minimap, stops there. View 0 removes the overlay. Other views create a buffer sized to the minimap area, initialize it with `{9, 32}`, fill it with zero, and draw the view's grid.
    /// Views outside the table, or modes 64 to 75 without a developer, return early without setting an overlay or time; the buffer is released on this path.
    /// Then draws the highlights: with one flag, fills the occupant's cells in pixel scale, clipped to the area, with antialiased blending; with another, draws a ring whose radius is the intensity scaled to the width, with alpha falling off within two units.
    /// Sets the overlay to the buffer, updates view 76, releases the buffer, and finishes the update.
    /// The buffer is created directly rather than through the component factory.
    pub fn update(&self) {
        use graphic::buffer::PixelBuffer;
        use graphic::color_type::BufferColorType;
        if self.active() == 0 {
            return;
        }
        let mut fade = self.base_view_state();
        fade[7] = 0; // +0xae5
        self.put_base_view_state(fade);
        if self.flag_1f0() != 0
            && self.marked_cells_in_renderer() == 0
            && let Some(mcv) = self.marked_cells.borrow().clone()
        {
            update_seams::renderer_add_marked_cell_view(&mcv, 5, 1000);
            self.put_marked_cells_in_renderer(1);
        }
        let p = self.parent();
        let mm = p.get_child_as_recursive(ID_MINI_MAP, av_iface::IID_WIN_MINI_MAP).and_then(|w| seams::as_mini_map(&w));
        let (mm, width, height) = match mm {
            Some(mm) => {
                let area = mm.as_igz_win().expect("cISC4WinMiniMap::AsIGZWin").get_area();
                (Some(mm), area.right.wrapping_sub(area.left), area.bottom.wrapping_sub(area.top))
            }
            // Without the panel the view is still drawn, at the panel minimap's size, so the city overlay (the
            // marked cells the drawing fills) keeps showing; no minimap receives the picture.
            None if self.windowless() => (None, WINDOWLESS_MAP_SIZE, WINDOWLESS_MAP_SIZE),
            None => {
                self.put_last_update_time(Time::get_millisecond_system_time().cast_signed());
                return;
            }
        };
        let view = self.grid_view();
        if view == 0 {
            if let Some(mm) = &mm {
                mm.set_overlay(None);
            }
            self.update_finish();
            return;
        }
        let gb = PixelBuffer::new();
        let buf: Rc<dyn BufferInterface> = gb.clone();
        buf.init(width.cast_unsigned(), height.cast_unsigned(), BufferColorType::new(9, 32));
        buf.fill_all(0, None);
        if !self.update_draw_view(view, &buf, width) {
            return;
        }
        self.update_draw_highlights(&buf, width, height);
        if let Some(mm) = &mm {
            mm.set_overlay(Some(&buf));
            if self.grid_view() == 76 {
                mm.update();
            }
        }
        drop(buf);
        self.update_finish();
    }

    /// Common ending of the update: runs the finish step and records the current time.
    fn update_finish(&self) {
        // Refreshes the custom view if one is set.
        if let Some(o) = self.custom_view.borrow().clone() {
            o.refresh_custom_view();
        }
        self.put_last_update_time(Time::get_millisecond_system_time().cast_signed());
    }

    /// The switch on `grid_view` in Update. Returns false in the cases that exit without an
    /// overlay (`break`).
    fn update_draw_view(&self, view: i32, buf: &Rc<dyn BufferInterface>, width: i32) -> bool {
        let b = &**buf;
        let u8g = |g: Option<Rc<dyn SimGridInterface<u8>>>| {
            let g = g.expect("cSC4WinMapView::Update: grid null");
            let d = grid_rows(&*g);
            let (w, h) = (g.get_tract_width_x(), g.get_tract_width_z());
            self.display_standard_uint8_grid(&d, b, w, h);
        };
        let i16g = |g: Option<Rc<dyn SimGridInterface<i16>>>| {
            let g = g.expect("cSC4WinMapView::Update: grid null");
            let d = grid_rows(&*g);
            let (w, h) = (g.get_tract_width_x(), g.get_tract_width_z());
            self.display_standard_sint16_grid_scaled(&d, b, w, h);
        };
        let pollution =
            |t: u32| ctx().pollution_sim().get_pollution_grid(av_iface::PollutionSimulator_PollutionType(t));
        match view {
            0 | 11 => {}
            1 => {
                let g = ctx().aura_sim().get_aura_grid().expect("GetAuraGrid");
                let d = grid_rows(&*g);
                let (w, h) = (g.get_tract_width_x(), g.get_tract_width_z());
                self.display_standard_sint8_grid(&d, b, w, h);
            }
            2 => u8g(ctx().land_value_sim().get_total_land_value_map()),
            3 => u8g(ctx().police_sim().get_police_power_grid()),
            4 => {
                let crime = ctx().crime_sim();
                u8g(crime.get_crime_grid());
                let mut incidents = Vec::new();
                crime.get_crime_incident_array(&mut incidents);
                let cx = ctx().city().cell_count_x();
                let cz = ctx().city().cell_count_z();
                let frame = OverlayFrame::of_city(width, b.height().cast_signed());
                let gf = update_seams::gimex_factory();
                let color = b.get_bits_per_pixel().cast_signed();
                // The count is the number of 28-byte entries; the scale is the width divided by the city's size in cells, as a float.
                let n = incidents.len().trunc::<i32>();
                if n > 0 {
                    for inc in incidents.iter().take(n.wrap::<usize>()) {
                        let key = PersistResourceKey {
                            type_id: inc.record_value_10,
                            group_id: inc.record_value_14,
                            instance_id: inc.record_value_18,
                        };
                        let mut decal: Option<Rc<dyn BufferInterface>> = None;
                        update_seams::create_from_resource(&*gf, &key, 1, &mut decal, color);
                        let rot = update_seams::camera_rotation();
                        let (cxp, cy) = frame.cell_pixel(inc.cell_x.to_f32_lossy(), inc.cell_z.to_f32_lossy(), cx, cz);
                        // A null decal (no resource for the key) skips the blit instead of dereferencing null.
                        // The key is read from the element's three key fields, as in the loop.
                        if let Some(d) = decal.as_ref() {
                            map_view_rotated_alpha_blt(b, &**d, cxp, cy, rot.wrapping_neg());
                        }
                        drop(decal);
                    }
                }
            }
            5 => {
                u8g(ctx().fire_protection_sim().get_fire_protection_grid());
            }
            6 => {
                u8g(ctx().flammability_sim().get_flammability_grid());
            }
            7 => u8g(ctx().power_sim().get_powered_grid_mut()),
            8 => i16g(pollution(0)),
            24 => i16g(pollution(1)),
            25 => i16g(pollution(2)),
            26 => i16g(pollution(3)),
            9 => self.update_congestion_view(buf),
            10 => u8g(ctx().plumbing_sim().get_watered_grid()),
            12 => i16g(ctx().aura_sim().get_park_map()),
            27 | 28 => {
                let res = ctx().residential_sim();
                let mut g = None;
                let (mut lo, mut hi) = (0f32, 0f32);
                if view == 27 {
                    res.get_average_eq_grid(&mut g, Some(&mut lo), Some(&mut hi));
                } else {
                    res.get_average_hq_grid(&mut g, Some(&mut lo), Some(&mut hi));
                }
                let g = g.expect("GetAverage*QGrid");
                let d = grid_rows(&*g);
                let w = g.get_tract_width_x();
                let h = g.get_tract_width_z();
                self.display_standard_float32_grid_as_uint8(&d, b, w, h);
            }
            29 => {
                let mut map = None;
                ctx().weather_sim().get_moisture_value_map_ptr(&mut map);
                let map = map.expect("GetMoistureValueMapPtr");
                let m = map.borrow();
                let rows = m.len().trunc::<i32>();
                let cols = m[0].len().trunc::<i32>();
                let t = ctx().terrain();
                let cx = t.cell_count_x();
                let cw = t.cell_width();
                let cz = t.cell_count_z();
                let cw2 = t.cell_width();
                let w = (cw * cx.to_f32_lossy() / rows.to_f32_lossy()).trunc_sat::<i32>();
                let h = (cw2 * cz.to_f32_lossy() / cols.to_f32_lossy()).trunc_sat::<i32>();
                self.display_standard_uint8_grid(&m, b, w.to_f32_lossy(), h.to_f32_lossy());
            }
            30 => u8g(ctx().residential_sim().get_average_age_map()),
            76 => self.update_traffic_volume_view(buf),
            64..=75 => {
                let Some(bds) = ctx().try_building_development_sim() else { return false };
                const TYPES: [u32; 12] =
                    [0x1010, 0x1020, 0x1030, 0x3110, 0x3120, 0x3130, 0x3320, 0x3330, 0x4100, 0x4200, 0x4300, 0x4400];
                let t = av_iface::BuildingDevelopmentSimulator_DeveloperType(TYPES[(view - 64).wrap::<usize>()]);
                let Some(dev) = bds.get_developer_by_type(t) else { return false };
                if self.flag_aec() != 0 {
                    self.update_growth_view(&*dev, b);
                } else {
                    match self.grid_mode() {
                        6 => self.update_growth_view(&*dev, b),
                        2 => {
                            let g = dev.get_capacity_map().expect("GetCapacityMap");
                            let d = grid_rows(&*g);
                            let (w, h) = (g.get_tract_width_x(), g.get_tract_width_z());
                            self.display_standard_uint16_grid_scaled(&d, b, w, h);
                        }
                        3 | 4 => i16g(dev.get_population_map()),
                        5 => {
                            self.update_occupancy_map(&*dev);
                            let g = self.occupancy_grid.borrow().clone().expect("+0xa98");
                            let d = grid_rows(&*g);
                            let w = g.get_tract_width_x();
                            let h = g.get_tract_width_z();
                            self.display_standard_sint16_grid_scaled(&d, b, w, h);
                        }
                        _ => {}
                    }
                }
            }
            _ => return false,
        }
        true
    }

    /// Growth view: the flag `resample_grid` is cleared while drawing. A short grid sized like the
    /// population map (its x and z counts) is zeroed. If the growth and decline lists are valid,
    /// each item of the growth list writes `(f8 << 2) * 3` (ushort) into its cell. It is drawn as a
    /// scaled signed 16-bit grid, using the map's widths.
    fn update_growth_view(&self, dev: &dyn GrowthDeveloperInterface, b: &dyn BufferInterface) {
        let saved = self.resample_grid();
        self.put_resample_grid(0);
        let rows = dev.get_population_map().expect("GetPopulationMap").get_tract_count_x();
        let cols = dev.get_population_map().expect("GetPopulationMap").get_tract_count_z();
        let mut grid: Vec<Vec<i16>> = vec![Vec::new(); rows.max(0).wrap::<usize>()];
        for r in &mut grid {
            r.resize(cols.wrap::<usize>(), 0);
        }
        if dev.growth_and_decline_lists_are_valid() {
            for it in dev.get_growth_list() {
                let v = (it.flag << 2).wrapping_mul(3).trunc::<u16>();
                grid[it.x.wrap::<usize>()][it.z.wrap::<usize>()] = v.cast_signed();
            }
            let w = dev.get_population_map().expect("GetPopulationMap").get_tract_width_x();
            let h = dev.get_population_map().expect("GetPopulationMap").get_tract_width_z();
            self.display_standard_sint16_grid_scaled(&grid, b, w, h);
        }
        self.put_resample_grid(saved);
    }

    /// View 9 of Update (congestion): the congestion map as Uint8, the potholes
    /// (`draw_transportation_pothole_decals`) and, when the marked-cell flag is set, the marked cells:
    /// for each cell, a road-damage check marks with color 0; otherwise value != 0 marks with the
    /// color from the colour table, indexed by value.
    fn update_congestion_view(&self, buf: &Rc<dyn BufferInterface>) {
        let traffic = ctx().traffic_sim();
        let g = traffic.get_congestion_map().expect("GetCongestionMap");
        let d = grid_rows(&*g);
        let (w, h) = (g.get_tract_width_x(), g.get_tract_width_z());
        self.display_standard_uint8_grid(&d, &**buf, w, h);
        self.draw_transportation_pothole_decals(&**buf);
        if self.marked_cells_in_renderer() == 0 {
            return;
        }
        let mut points = Vec::new();
        let mut colors = Vec::new();
        let cx = g.get_tract_count_x();
        let cz = g.get_tract_count_z();
        let d = grid_rows(&*g);
        let table = *self.cell_colors.borrow();
        for x in 0..cx {
            for z in 0..cz {
                if traffic.is_road_damaged(x, z) {
                    points.push(GridPoint { x, y: z });
                    colors.push(0);
                } else {
                    let v = d[x.wrap::<usize>()][z.wrap::<usize>()];
                    if v != 0 {
                        points.push(GridPoint { x, y: z });
                        colors.push(table[v as usize]);
                    }
                }
            }
        }
        let mcv = self.marked_cells.borrow().clone().expect("cSC4WinMapView +0x1e8 SC4MarkedCellView");
        mcv.clear_marked_cells();
        mcv.add_marked_cells(&points);
        mcv.set_cell_colors(&colors);
        mcv.set_cell_size(g.get_tract_width_x(), g.get_tract_width_z());
    }

    /// Traffic volume map (view 76). It builds three grids: volume (ushort), and signed flow along x
    /// and along z. Each has tract size 1, count 1 and values set to 0.
    /// The static phase steps 0..15. If the mode equals 84 (ferries), every route in the ferry routes
    /// in use adds its count to each cell of its two compressed routes (see [`Self::traffic_volume_add_ferry_route`]). Otherwise [`Self::traffic_volume_from_densities`] is used.
    /// Then it draws the pothole decals and the marked cells (with the marked-cell flag). It sets the
    /// last colour of one table to 0xffffffff and of the other to 0xcfffffff (the last colour of each
    /// table), draws the moving arrows ([`traffic_volume_arrows`]), and draws the volume grid as a
    /// scaled unsigned 16-bit grid after clearing the marked-cell flag. Finally it shuts down and
    /// releases the grids (flow z, flow x, volume).
    fn update_traffic_volume_view(&self, buf: &Rc<dyn BufferInterface>) {
        let traffic = ctx().try_traffic_sim();
        // The original keeps SL::spTrafficSim in a local (-0x80) and calls it without a check.
        let ts = || traffic.clone().expect("SL::spTrafficSim (the original does not check it)");
        let g0 = SimGrid::<u16>::new();
        let g1 = SimGrid::<i16>::new();
        let g2 = SimGrid::<i16>::new();
        // The inline constructor sets the flag and the count to 1.
        framework::refcount::add_ref(&*g0);
        g0.init();
        SimGridInterface::set_tract_size(&*g0, 1);
        g0.set_tract_values(0);
        framework::refcount::add_ref(&*g1);
        g1.init();
        SimGridInterface::set_tract_size(&*g1, 1);
        g1.set_tract_values(0);
        framework::refcount::add_ref(&*g2);
        g2.init();
        SimGridInterface::set_tract_size(&*g2, 1);
        g2.set_tract_values(0);
        let rows = g0.get_tract_count_x();
        let cols = g0.get_tract_count_z();
        let max = self.scale_divisor().cast_unsigned();
        let fa8c = self.traffic_mode();
        let (d0, d1, d2) = (g0.get_grid_data(), g1.get_grid_data(), g2.get_grid_data());
        let phase = UPDATE_ARROW_PHASE.with(|s| {
            let n = s.get().wrapping_add(1);
            s.set(if n <= 15 { n } else { 0 });
            s.get()
        });
        if self.traffic_view() == 84 {
            let mut routes: Vec<av_iface::TrafficSimulator_FerryRouteInfo> = Vec::new();
            ts().get_ferry_routes_in_use(&mut routes);
            // One reader (-0xf0) and one UncompressedData (-0xa0) for every route, as the original.
            let mut reader = CompressedRouteReader::default();
            let mut cell = UncompressedData::default();
            for r in &routes {
                // The u16 for the first route is read from the low halves of `f14` and `f18`. For
                // the second route it is read from the high halves.
                reader.set_data(&r.route);
                let n = if fa8c == 1 { r.int_18.trunc::<u16>() } else { r.int_14.trunc::<u16>() };
                while reader.get_next(&mut cell) {
                    traffic_volume_add_ferry_cell(&d0, &d1, &d2, &cell, n);
                }
                reader.set_data(&r.bytes_40);
                while reader.get_next(&mut cell) {
                    let n = if fa8c == 1 {
                        (r.int_18.cast_unsigned() >> 16) as u16
                    } else {
                        (r.int_14.cast_unsigned() >> 16) as u16
                    };
                    traffic_volume_add_ferry_cell(&d0, &d1, &d2, &cell, n);
                }
            }
            drop(routes);
        } else {
            self.traffic_volume_from_densities(&*ts(), &d0, &d1, &d2, rows, cols, max, fa8c);
        }
        self.draw_transportation_pothole_decals(&**buf);
        if self.marked_cells_in_renderer() != 0 {
            let ts = ts();
            let mut points = Vec::new();
            let mut colors = Vec::new();
            for x in 0..rows.max(0) {
                for z in 0..cols.max(0) {
                    if ts.is_road_damaged(x, z) {
                        points.push(GridPoint { x, y: z });
                        colors.push(0);
                        continue;
                    }
                    let v = d0[x.wrap::<usize>()][z.wrap::<usize>()].get();
                    if v == 0 {
                        continue;
                    }
                    let div = self.scale_divisor().cast_unsigned();
                    points.push(GridPoint { x, y: z });
                    // `cvtsi2sd; mulsd 255.0; cvtsi2sd %r15 (u32); divsd; cvttsd2si; movzwl`.
                    let idx = cvttsd2si(f64::from(v) * 255.0 / f64::from(div)).trunc::<u16>();
                    colors.push(self.marked_cell_color(idx));
                }
            }
            let mcv = self.marked_cells.borrow().clone().expect("cSC4WinMapView +0x1e8 SC4MarkedCellView");
            // Inlined body of `clear_marked_cells`, which resets one stored value to another.
            mcv.clear_marked_cells();
            mcv.add_marked_cells(&points);
            mcv.set_cell_colors(&colors);
            mcv.set_cell_size(g0.get_tract_width_x(), g0.get_tract_width_z());
        }
        self.map_colors.borrow_mut()[255] = 0xffff_ffff;
        self.cell_colors.borrow_mut()[255] = 0xcfff_ffff;
        traffic_volume_arrows(&d0, &d1, &d2, rows, cols, phase, self.scale_divisor().cast_unsigned());
        let saved = self.marked_cells_in_renderer();
        self.put_marked_cells_in_renderer(0);
        let (w, h) = (g0.get_tract_width_x(), g0.get_tract_width_z());
        self.display_standard_uint16_grid_scaled(&grid_rows(&*g0), &**buf, w, h);
        self.put_marked_cells_in_renderer(saved);
        drop((d0, d1, d2));
        SimGridInterface::shutdown(&*g2);
        framework::refcount::release(&*g2);
        drop(g2);
        SimGridInterface::shutdown(&*g1);
        framework::refcount::release(&*g1);
        drop(g1);
        SimGridInterface::shutdown(&*g0);
        framework::refcount::release(&*g0);
        drop(g0);
    }

    /// Colour of the marked cell for index `idx`, read at `0x1fc + idx * 4`. Indices 256..511 read the
    /// table after it, which holds the map colours, and that is kept.
    /// Unlike the original game, from 512 on this returns 0 (no colour), since the read would run past
    /// the object. Only the ferry view reaches it, when volumes are above twice the volume limit.
    fn marked_cell_color(&self, idx: u16) -> u32 {
        let i = idx as usize;
        if i < 256 {
            self.cell_colors.borrow()[i]
        } else if i < 512 {
            self.map_colors.borrow()[i - 256]
        } else {
            0
        }
    }

    /// Densities branch of view 76. Travel types (the stored bytes, with their count) map to network
    /// types via `TRAVEL_TO_NETWORK`; values above 8 become 1.
    /// For each cell and each travel type with capacity above 0, the traffic edge density is read (x
    /// and z as bytes, the raw travel byte, and the flag equal to 1) into `p` (u16[16] plus a total),
    /// and:
    /// - flow x += sum over i of p[i] - p[4i] - p[8+i] + p[4i+2],
    /// - flow z += sum over i of p[4+i] - p[4i+1] - p[12+i] + p[4i+3] (i = 0..3: the four lanes of one
    ///   pass; integer adds, so order does not matter),
    /// - volume = (volume if nonzero, else (volume limit + 0x17f) >> 8) + total.
    ///   The cell's volume is capped (signed) at (volume limit * 255) >> 8, and the flows are clamped to a
    ///   short. `max` and `fa8c` are the copies of the volume limit and of the flag that Update took.
    #[allow(clippy::too_many_arguments)]
    fn traffic_volume_from_densities(
        &self,
        ts: &dyn av_iface::TrafficSimulatorInterface,
        d0: &[Vec<Cell<u16>>],
        d1: &[Vec<Cell<i16>>],
        d2: &[Vec<Cell<i16>>],
        rows: i32,
        cols: i32,
        max: u32,
        fa8c: u8,
    ) {
        let travel = self.travel_types();
        let mut networks = [0i32; 8];
        for i in 0..self.travel_type_count() as usize {
            let t = i64::from(travel[i].cast_signed()).cast_unsigned();
            networks[i] = if t > 8 { 1 } else { TRAVEL_TO_NETWORK[t.wrap::<usize>()] };
        }
        if rows <= 0 {
            return;
        }
        let cap = i32::from((max.wrapping_shl(8).wrapping_sub(max) >> 8).trunc::<u16>());
        let start = i32::from((max.wrapping_add(0x17f) >> 8).trunc::<u16>());
        for x in 0..i64::from(rows) {
            if cols <= 0 {
                continue;
            }
            for z in 0..i64::from(cols) {
                let (mut fx, mut fz, mut vol) = (0i32, 0i32, 0i32);
                if self.travel_type_count() != 0 {
                    let mut i = 0usize;
                    loop {
                        let c = ts.get_capacity(
                            av_iface::TrafficSimulator_NetworkType(networks[i]),
                            x.trunc::<i32>(),
                            z.trunc::<i32>(),
                        );
                        if c > 0.0 {
                            let t = self.travel_types()[i];
                            let d = ts.get_traffic_edge_density_at(
                                x.trunc::<u16>(),
                                z.trunc::<u16>(),
                                av_iface::TrafficSimulator_TravelType(u32::from(t)),
                                fa8c == 1,
                            );
                            let p = |k: usize| i32::from(d.grid[k >> 2][k & 3]);
                            for k in 0..4 {
                                fx = fx
                                    .wrapping_add(p(k))
                                    .wrapping_sub(p(4 * k))
                                    .wrapping_sub(p(8 + k))
                                    .wrapping_add(p(4 * k + 2));
                                fz = fz
                                    .wrapping_add(p(4 + k))
                                    .wrapping_sub(p(4 * k + 1))
                                    .wrapping_sub(p(12 + k))
                                    .wrapping_add(p(4 * k + 3));
                            }
                            if vol == 0 {
                                vol = start;
                            }
                            vol = vol.wrapping_add(i32::from(d.total));
                        }
                        i += 1;
                        if i >= self.travel_type_count() as usize {
                            break;
                        }
                    }
                }
                d0[x.wrap::<usize>()][z.wrap::<usize>()].set(if vol <= cap {
                    vol.trunc::<u16>()
                } else {
                    cap.trunc::<u16>()
                });
                d1[x.wrap::<usize>()][z.wrap::<usize>()].set(clamp_short(fx));
                d2[x.wrap::<usize>()][z.wrap::<usize>()].set(clamp_short(fz));
            }
        }
    }

    /// Highlights drawn by Update, over the `width` x `height` buffer.
    fn update_draw_highlights(&self, buf: &Rc<dyn BufferInterface>, width: i32, height: i32) {
        let b = &**buf;
        let hl = self.highlights.borrow().clone();
        let frame = self.highlight_rect_color();
        if frame != 0 && b.lock(0x8040) {
            let city = ctx().city();
            let cx = city.cell_count_x();
            let cz = city.cell_count_z();
            let f = OverlayFrame::new(cx, cz, width, height);
            for h in &hl {
                let Some(occ) = &h.occupant else { continue };
                let mut r = GridRect::<i32>::default();
                occ.get_bounding_city_cells(&mut r);
                let x1 = f.left + r.x1.wrapping_mul(f.width) / cx;
                let z1 = f.top + r.y1.wrapping_mul(f.height) / cz;
                let x2 = f.left + r.x2.wrapping_add(1).wrapping_mul(f.width) / cx;
                let z2 = f.top + r.y2.wrapping_add(1).wrapping_mul(f.height) / cz;
                let (r2, b2) = (x2.wrapping_add(1), z2.wrapping_add(1));
                let a = b.get_buffer_area();
                if x2 >= a.left && x1 < a.right && z2 >= a.top && z1 < a.bottom {
                    let left = if x1 > a.left { x1 } else { a.left };
                    let top = if z1 > a.top { z1 } else { a.top };
                    let right = if r2 < a.right { r2 } else { a.right };
                    let bottom = if b2 < a.bottom { b2 } else { a.bottom };
                    for y in top..bottom {
                        for x in left..right {
                            put_antialiased_pixel(b, x, y, frame, frame >> 24);
                        }
                    }
                }
            }
            b.unlock(0x8040);
        }
        let ring = self.highlight_circle_color();
        if ring != 0 {
            let size_x = ctx().city().size_x();
            if hl.is_empty() {
                return;
            }
            let scale = width.to_f32_lossy() / size_x;
            let f = OverlayFrame::of_city(width, height);
            // The original layout scales both axes by the width; any other city keeps its proportions in its frame.
            let (scale_x, scale_z, left, top) = if f.original {
                (scale, scale, 0.0, 0.0)
            } else {
                let size_z = ctx().city().size_z();
                (
                    f.width.to_f32_lossy() / size_x,
                    f.height.to_f32_lossy() / size_z,
                    f.left.to_f32_lossy(),
                    f.top.to_f32_lossy(),
                )
            };
            for h in &hl {
                if !(h.intensity > 0.0) {
                    continue;
                }
                let (px, pz) = if f.original {
                    (h.position[0] * scale_x, h.position[2] * scale_z)
                } else {
                    (left + h.position[0] * scale_x, top + h.position[2] * scale_z)
                };
                if !b.lock(0x8040) {
                    continue;
                }
                let a = b.get_buffer_area();
                let r = h.intensity * scale_x;
                let y0 = a.top.max(magic_floor(pz - r + -0.5));
                let y1 = magic_ceil(r + pz + 0.5).min(a.bottom - 1);
                if y0 <= y1 {
                    let rr = (r + 1.0) * (r + 1.0);
                    let cxp = px + 0.5;
                    let czp = pz + 0.5;
                    let xmax = a.right - 1;
                    for y in y0..=y1 {
                        let dy = y.to_f32_lossy() - czp;
                        let dy2 = dy * dy;
                        let t = rr - dy2;
                        if t >= 0.0 {
                            let s = t.sqrt();
                            let x0 = a.left.max(magic_floor(cxp - s));
                            let x1 = magic_ceil(s + cxp).min(xmax);
                            for x in x0..=x1 {
                                let dx = x.to_f32_lossy() - cxp;
                                let d = ((dx * dx + dy2).sqrt() - r).abs();
                                if d < 2.0 {
                                    let alpha = 255 - magic_floor(d * 128.0);
                                    put_antialiased_pixel(b, x, y, ring, alpha.cast_unsigned());
                                }
                            }
                        }
                    }
                }
                b.unlock(0x8040);
            }
        }
    }
}

thread_local! {
    /// Phase (0..15) of the arrows of view 76. It is kept per thread rather than as one global, since the game thread is the only one that draws.
    static UPDATE_ARROW_PHASE: Cell<u32> = const { Cell::new(0) };
}

/// Network type of each travel type byte of view 76.
const TRAVEL_TO_NETWORK: [i32; 9] = [0, 1, 1, 2, 1, 2, 3, 4, 5];

/// Short clamp for view 76: values above 0x7ffe become 0x7fff, and values below -0x7fff become 0x8000.
fn clamp_short(v: i32) -> i16 {
    v.clamp(-0x8000, 0x7fff).trunc::<i16>()
}

use framework::cast::*;
use framework::x86::cvttsd2si;

/// One cell of a ferry route in view 76. The volume (x and z as i16) gets `n` added. For the
/// direction 0..3: 0 subtracts n from flow x, 1 subtracts n from flow z, 2 adds n to flow x, 3 adds
/// n to flow z. Each flow is clamped to a short (>= 0x8000 becomes 0x7fff, <= -0x8000 becomes
/// 0x8000).
/// Negative cell indices panic here, since they would index outside the vectors.
fn traffic_volume_add_ferry_cell(
    d0: &[Vec<Cell<u16>>],
    d1: &[Vec<Cell<i16>>],
    d2: &[Vec<Cell<i16>>],
    c: &UncompressedData,
    n: u16,
) {
    let (x, z) = ((c.x as isize).cast_unsigned(), (c.z as isize).cast_unsigned());
    d0[x][z].set(d0[x][z].get().wrapping_add(n));
    let n = i32::from(n);
    match c.next_direction {
        0 => d1[x][z].set(clamp_short(i32::from(d1[x][z].get()) - n)),
        1 => d2[x][z].set(clamp_short(i32::from(d2[x][z].get()) - n)),
        2 => d1[x][z].set(clamp_short(i32::from(d1[x][z].get()) + n)),
        3 => d2[x][z].set(clamp_short(i32::from(d2[x][z].get()) + n)),
        _ => {}
    }
}

/// Moving arrows of view 76. Each cell with volume >= 11 gets the value of the volume limit
/// (truncated to 16 bits) when the flow with the larger ratio (|fx/v| > |fz/v|, in floats) points
/// along its axis and the cell is on the phase. That means the ratio (as double) > 0.9 and
/// (coord & 15) == phase, or the ratio < -0.9 and (coord & 15) ^ 15 == phase (`~coord & 15` on z).
fn traffic_volume_arrows(
    d0: &[Vec<Cell<u16>>],
    d1: &[Vec<Cell<i16>>],
    d2: &[Vec<Cell<i16>>],
    rows: i32,
    cols: i32,
    phase: u32,
    mark: u32,
) {
    for x in 0..rows.max(0).wrap::<usize>() {
        let xl = (x.trunc::<u32>()) & 0xf;
        let xr = xl ^ 0xf;
        for z in 0..cols.max(0).wrap::<usize>() {
            let mut v = u32::from(d0[x][z].get());
            if v >= 11 {
                let a = i32::from(d1[x][z].get()).to_f32_lossy() / v.cast_signed().to_f32_lossy();
                let b = i32::from(d2[x][z].get()).to_f32_lossy() / v.cast_signed().to_f32_lossy();
                let hit = if a.abs() > b.abs() {
                    let a = f64::from(a);
                    if a > 0.9 { xl == phase } else { xr == phase && -0.9 > a }
                } else {
                    let b = f64::from(b);
                    if b > 0.9 {
                        (z.trunc::<u32>() & 0xf) == phase
                    } else {
                        -0.9 > b && (!(z.trunc::<u32>()) & 0xf) == phase
                    }
                };
                if hit {
                    v = mark;
                }
            }
            d0[x][z].set(v.trunc::<u16>());
        }
    }
}

/// Resource key of the pothole decal.
const POTHOLE_DECAL_KEY: (u32, u32, u32) = (0x7ab5_0e44, 0x1abe_787d, 0x4bfc_2a54);
/// The occupant type of the landfills (OccupantTypeFilter of `UpdateHighlights`, 0x6a11bd2b) and the
/// landfill zone (14) of the zone grid.
const LANDFILL_OCCUPANT_TYPE: u32 = 0x6a11_bd2b;
const LANDFILL_ZONE: i8 = 14;

impl WinMapView {
    /// Draws the pothole decals for cells with road damage, at each cell's pixel in the overlay frame (see
    /// [`OverlayFrame::cell_pixel`]: the width divided by the map's x size, for an original city).
    /// For each cell where the traffic sim reports road damage, the decal is created on first use with
    /// `CreateFromResource(POTHOLE_DECAL_KEY, 1, &b, 9)`. If creation yields null, it exits without
    /// releasing anything. The decal is drawn as a rotated alpha blit at (x * scale, z * scale), with
    /// the camera's rotation negated.
    pub fn draw_transportation_pothole_decals(&self, buf: &dyn BufferInterface) {
        let traffic = ctx().traffic_sim();
        let city = ctx().city();
        let cx = city.cell_count_x();
        let cz = city.cell_count_z();
        let w = buf.width();
        let mut decal: Option<Rc<dyn BufferInterface>> = None;
        if cx <= 0 {
            return;
        }
        let frame = OverlayFrame::of_city(w.cast_signed(), buf.height().cast_signed());
        for x in 0..cx {
            if cz <= 0 {
                continue;
            }
            for z in 0..cz {
                if !traffic.is_road_damaged(x, z) {
                    continue;
                }
                if decal.is_none() {
                    let (t, g, i) = POTHOLE_DECAL_KEY;
                    let key = PersistResourceKey { type_id: t, group_id: g, instance_id: i };
                    update_seams::create_from_resource(&*update_seams::gimex_factory(), &key, 1, &mut decal, 9);
                    if decal.is_none() {
                        return;
                    }
                }
                let rot = update_seams::camera_rotation();
                let (px, pz) = frame.cell_pixel(x.to_f32_lossy(), z.to_f32_lossy(), cx, cz);
                let d = decal.clone().expect("decalque");
                map_view_rotated_alpha_blt(buf, &*d, px, pz, rot.wrapping_neg());
            }
        }
        drop(decal);
    }

    /// Gathers the occupants for the highlights view (`highlight_view`) into a list and adds each one
    /// as a highlight:
    /// - 1 schools (from the residential sim) and 2 hospitals (from the residential sim), 3 fire
    ///   departments (from the fire sim), and 4 police (from the police sim). Intensity is the fourth
    ///   output of the occupant coverage call with `half` (0.5).
    /// - 8 water (plumbing sim), 7 power (power sim), and 9 transport (traffic sim): intensity 0.
    /// - 6 garbage (pollution sim). For each zone-14 cell of the zone grid (its tract counts and grid
    ///   data), the first occupant of type 0x6a11bd2b is taken (occupant manager, with an occupant type
    ///   filter).
    /// - 5 the crime hotspot (crime sim): a highlight with no occupant at ((x + 0.5) * 16, altitude,
    ///   (z + 0.5) * 16), intensity 100, with the effect from `highlight_effect` (see
    ///   [`add_crime_hotspot_highlight`]). It is inserted into `new_highlights` after the equal ones.
    ///   Then the occupant list is released via the occupant manager, the new highlights are merged, and
    ///   the gathering list is cleared.
    pub fn update_highlights(&self) -> bool {
        let mut list: Vec<Rc<dyn OccupantInterface>> = Vec::new();
        // 0x3f000000: Percentage 0.5 (already as a fraction).
        let half = Percentage(0.5f32);
        let add_all = |list: &Vec<Rc<dyn OccupantInterface>>| {
            for occ in list.clone() {
                self.add_new_highlight(&occ, 0.0);
            }
        };
        type CoverageFn<'a> = dyn Fn(&Rc<dyn OccupantInterface>, &mut f32, &mut f32) + 'a;
        let add_coverage = |list: &Vec<Rc<dyn OccupantInterface>>, cov: &CoverageFn<'_>| {
            for occ in list.clone() {
                let (mut a, mut b) = (0f32, 0f32);
                cov(&occ, &mut a, &mut b);
                self.add_new_highlight(&occ, b);
            }
        };
        match self.highlight_view() {
            1 | 2 => {
                let r = ctx().residential_sim();
                if self.highlight_view() == 1 {
                    r.get_school_buildings(&mut list, None);
                } else {
                    r.get_hospital_buildings(&mut list, None);
                }
                add_coverage(&list, &|o, a, b| {
                    r.get_occupant_coverage(Some(o), &half, a, b);
                });
            }
            3 => {
                let f = ctx().fire_protection_sim();
                f.get_fire_stations(&mut list);
                add_coverage(&list, &|o, a, b| {
                    f.get_occupant_coverage(Some(o), &half, a, b);
                });
            }
            4 => {
                let p = ctx().police_sim();
                p.get_police_stations(&mut list);
                add_coverage(&list, &|o, a, b| {
                    p.get_occupant_coverage(Some(o), &half, a, b);
                });
            }
            5 => self.add_crime_hotspot_highlight(),
            6 => {
                ctx().pollution_sim().get_garbage_buildings(&mut list);
                add_all(&list);
                let zm = ctx().zone_manager();
                let om = ctx().occupant_manager();
                let tf = Rc::new(::av_lib::occupant_filter::OccupantTypeFilter::default());
                tf.ty.set(LANDFILL_OCCUPANT_TYPE);
                let filter: Rc<dyn OccupantFilterInterface> = tf;
                let g = zm.get_zone_grid().expect("GetZoneGrid");
                let nx = g.get_tract_count_x();
                let nz = g.get_tract_count_z();
                for x in 0..nx.max(0) {
                    let rows = g.get_grid_data();
                    if nz > 0 {
                        let row = &rows[x.wrap::<usize>()];
                        for z in 0..nz {
                            if row[z.wrap::<usize>()].get() == LANDFILL_ZONE {
                                let mut occ = None;
                                om.get_first_occupant_by_standard_city_cell_filter(&mut occ, x, z, Some(&filter));
                                if let Some(o) = occ {
                                    self.add_new_highlight(&o, 0.0);
                                }
                            }
                        }
                    }
                }
                drop(filter);
            }
            7 => {
                ctx().power_sim().get_power_plants(&mut list);
                add_all(&list);
            }
            8 => {
                ctx().plumbing_sim().get_water_producers(&mut list);
                add_all(&list);
            }
            9 => {
                ctx().traffic_sim().get_transit_switches(&mut list);
                add_all(&list);
            }
            _ => {}
        }
        ctx().occupant_manager().release_occupant_list(&mut list);
        let changed = self.merge_new_highlights();
        list.clear();
        changed
    }

    /// Adds the crime hotspot highlight, which has no occupant.
    fn add_crime_hotspot_highlight(&self) {
        let crime = ctx().crime_sim();
        let (mut flag, mut x, mut z) = (0u8, 0i32, 0i32);
        if !crime.get_crime_hotspot(Some(&mut flag), Some(&mut x), Some(&mut z)) {
            return;
        }
        // Position is (x + 0.5) * 16.0, computed in double precision, then converted to single precision.
        let px = ((f64::from(x) + 0.5) * 16.0).to_f32_lossy();
        let pz = ((f64::from(z) + 0.5) * 16.0).to_f32_lossy();
        let alt = ctx().terrain().get_altitude(px, pz);
        let mut info = HighlightInfo { occupant: None, effect: None, intensity: 0.0, position: [px, alt, pz] };
        let name = self.highlight_effect.borrow().clone();
        if !name.is_empty() {
            let em = ctx().effects_manager();
            let mut eff: Option<Rc<dyn VisualEffectInterface>> = None;
            if em.create_visual_effect_by_name(&name, &mut eff) {
                let e = eff.clone().expect("CreateVisualEffect true without effect");
                // Writes the 16-bit value 0x302 (generation 2).
                let mut t = Transform { generation: 2, flags: 3, ..Default::default() };
                t.rot.rows[0].x = 1.0;
                t.rot.rows[1].y = 1.0;
                t.rot.rows[2].z = 1.0;
                t.trans_scale = [px, alt, pz, 100.0];
                e.set_source_transform(&t);
                e.start(VisualEffectTransitionType(0));
                info.effect = Some(e);
            }
        }
        info.intensity = 100.0;
        // __find_leaf_high with the null key (cmpq/jge, signed): after the equal ones.
        let mut v = self.new_highlights.borrow_mut();
        let at = v.partition_point(|h| h.key().wrap::<i64>() <= 0);
        v.insert(at, info);
    }
}

// ---------------------------------------------------------------------------------------------
// Init, Shutdown e DoMessage(Message&) (T-UI-01).

/// Messages Init subscribes to, in order: the city post-init message turns the tick on, the city pre-shutdown message turns it off, and the view-changed message marks the view dirty.
const SUBSCRIPTIONS: Subscriptions = subscriptions![msg::CityPostInit, msg::CityPreShutdown, msg::ViewChanged];
/// The same messages in the order Shutdown cancels them.
const SUBSCRIPTIONS_REVERSED: Subscriptions = subscriptions![msg::ViewChanged, msg::CityPreShutdown, msg::CityPostInit];

/// Parent windows that Shutdown destroys, in order.
// const initialiser: `as` is the only conversion available in a const context
#[allow(clippy::cast_sign_loss)]
const SHUTDOWN_DESTROY_IDS: [u32; 7] = [
    -1977060942i32 as u32, // 0x8a2871b2
    -1977060943i32 as u32, // 0x8a2871b1
    -1439515436i32 as u32, // 0xaa3e15d4
    16896,                 // 0x4200
    -1439515435i32 as u32, // 0xaa3e15d5
    -1977060925i32 as u32, // 0x8a2871c3
    -1977060924i32 as u32, // 0x8a2871c4
];

/// Set to true the first time Init runs. Nothing else reads it.
static STATIC_INITIALIZED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// `SL::spMS2` as MessageServer2Interface (the slot is `dyn Any` in av_iface: `Rc<dyn MessageServer2Interface>`
/// or the concrete `MessageServer2`, as in `av_advisors::advisor_safety`).
fn ms2_server() -> Option<Rc<dyn framework::message2::MessageServer2Interface>> {
    ctx().try_ms2()
}

/// `SL::spRenderer` as Render3DInterface (the slot holds an `Rc<dyn Render3DInterface>`, as in
/// `av_advisors::advice_api`).
fn renderer_3d() -> Option<Rc<dyn av_iface::Render3DInterface>> {
    ctx().try_renderer()
}

/// Message target interface at offset +8.
impl framework::message2::MessageTarget2Interface for WinMapView {
    /// Handles a message. A type found in the sorted `hooked_message_ids` list (binary search, unsigned)
    /// sets the pending flag. For the view-changed message, the pending flag is set if the words at
    /// byte 4 of the two message payloads differ.
    /// The city pre-shutdown message removes the tickable object (this + 8, 0) from the animation tick
    /// manager and sets the ticking flag to 0. The city post-init message adds it to the animation tick
    /// manager and sets the ticking flag to 1.
    /// The animation tick calls `update_highlights` (true sets the pending flag). On view 76, the pending
    /// flag is 1 and the limit is 250 ms. Otherwise, without the pending flag it exits and the limit is
    /// 1000 ms. Once the limit has passed since `last_update_time` (unsigned), it calls Update. Always
    /// returns true.
    fn do_message(&self, msg: &framework::message2::MessageRef) -> bool {
        let t = msg.get_type();
        let set_dirty = || {
            let mut f = self.base_view_state();
            f[7] = 1; // +0xae5
            self.put_base_view_state(f);
        };
        {
            let ids = self.hooked_message_ids.borrow();
            let at = ids.partition_point(|&x| x < t);
            if at < ids.len() && t >= ids[at] {
                set_dirty();
            }
        }
        match_msg!(msg {
            msg::ViewChanged(_) => {
                let word4 = |v: u64| {
                    let p = v.wrap::<usize>() as *const u8;
                    assert!(!p.is_null(), "GetVoid null in the view-changed message (the original dereferences it)");
                    // SAFETY: the sender (CameraControlImpl) keeps the address of a live block
                    // during the MessageSend, as the original does.
                    let q = unsafe { p.add(4) };
                    // SAFETY: `q` is inside that block; read_unaligned needs no alignment.
                    unsafe { std::ptr::read_unaligned(q.cast::<u32>()) }
                };
                if word4(msg.get_data(1)) != word4(msg.get_data(2)) {
                    set_dirty();
                }
            }
            msg::CityPreShutdown(_) => {
                let target = data_view_seams::msg_target(self);
                data_view_seams::atm().remove_tickable_object(Some(&target), 0);
                self.put_active(0);
            }
            msg::CityPostInit(_) => {
                let target = data_view_seams::msg_target(self);
                data_view_seams::atm().add_tickable_object(Some(&target), 0);
                self.put_active(1);
            }
            msg::AnimationTick(_) => {
                if self.update_highlights() {
                    set_dirty();
                }
                let limit: u32 = if self.grid_view() == 76 {
                    set_dirty();
                    250
                } else {
                    if self.base_view_state()[7] == 0 {
                        return true;
                    }
                    1000
                };
                let now = Time::get_millisecond_system_time();
                if now.wrapping_sub(self.last_update_time().cast_unsigned()) < limit {
                    return true;
                }
                self.update();
            }
            _ => {}
        });
        true
    }
}

impl WinMapView {
    /// Initializes the view. It sets the window generator flags: 1 on, 0x10 off, 0x100 on, 4 off, then
    /// initializes the window generator. If already started, it returns true.
    /// Otherwise it sets the started flag to 1 and the static-initialized flag. Without a message server
    /// in `msg_server`, it gets the server; if that is null, it returns false when the view was already
    /// started. It then adds a reference and subscribes to the city post-init, city pre-shutdown and
    /// view-changed messages.
    /// Without a marked cell view in `marked_cells`, it creates one, adds a reference, initializes it, and
    /// sets ignore-depth-buffer and use-water-altitude to 1. The window generator's init result is
    /// discarded, and the function returns true.
    pub fn map_view_init(&self) -> bool {
        WinGenInterface::set_win_gen_flag(self, 1, true);
        WinGenInterface::set_win_gen_flag(self, 0x10, false);
        WinGenInterface::set_win_gen_flag(self, 0x100, true);
        WinGenInterface::set_win_gen_flag(self, 4, false);
        wgen::base::init(self);
        if self.initialized() != 0 {
            return true;
        }
        self.put_initialized(1);
        STATIC_INITIALIZED.store(true, std::sync::atomic::Ordering::Relaxed);
        if self.msg_server.borrow().is_none() {
            let Some(srv) = ms2_server() else { return false };
            *self.msg_server.borrow_mut() = Some(srv.clone());
            let target = data_view_seams::msg_target(self);
            SUBSCRIPTIONS.add(&*srv, &target);
        }
        if self.marked_cells.borrow().is_some() {
            return true;
        }
        let mcv = Rc::new(crate::marked_cell_view::MarkedCellView::new());
        *self.marked_cells.borrow_mut() = Some(mcv.clone());
        mcv.init();
        mcv.set_should_ignore_depth_buffer(true);
        mcv.set_should_use_water_altitude(true);
        true
    }

    /// Shuts the view down. If initialized, it clears the started flag and, if a window manager is
    /// available, destroys the seven parent windows. Parent windows are found without a check (by parent
    /// and by recursive child lookup).
    /// With the marked cell view (`marked_cells`): if there is a renderer and the marked-cell flag is
    /// set, it removes the view object and clears that flag. Then it shuts down and releases the view and
    /// clears `marked_cells`.
    /// With the message server (`msg_server`): it removes the notifications for each ID in
    /// `hooked_message_ids` and empties that vector, then removes the view-changed, city pre-shutdown and
    /// city post-init messages. It releases the server and clears `msg_server`.
    /// With the occupancy grid (`occupancy_grid`): it shuts down, releases it and clears `occupancy_grid`.
    /// It always shuts down the window generator and returns true.
    /// Unlike the original game, when a window is not found the destroy call is skipped, since
    /// `WindowManager::destroy_window` only accepts a window. A null pointer is never passed.
    pub fn map_view_shutdown(&self) -> bool {
        if self.initialized() != 0 {
            self.put_initialized(0);
            if let Some(mgr) = self.get_window_manager() {
                let p = self.parent();
                for id in SHUTDOWN_DESTROY_IDS {
                    if let Some(w) = p.get_child_window_from_id_recursive(id) {
                        mgr.destroy_window(&w);
                    }
                }
            }
            let mcv = self.marked_cells.borrow().clone();
            if let Some(mcv) = mcv {
                if let Some(r) = renderer_3d()
                    && self.marked_cells_in_renderer() != 0
                {
                    let vo: Rc<dyn av_iface::ViewObject3DInterface> = mcv.clone();
                    r.remove_view_object(Some(&vo));
                    self.put_marked_cells_in_renderer(0);
                }
                mcv.shutdown();
                *self.marked_cells.borrow_mut() = None;
            }
            let srv = self.msg_server.borrow().clone();
            if let Some(srv) = srv {
                let target = data_view_seams::msg_target(self);
                let ids = self.hooked_message_ids.borrow().clone();
                for id in ids {
                    srv.remove_notification(&target, id);
                }
                self.hooked_message_ids.borrow_mut().clear();
                SUBSCRIPTIONS_REVERSED.remove(&*srv, &target);
                *self.msg_server.borrow_mut() = None;
            }
            let grid = self.occupancy_grid.borrow_mut().take();
            if let Some(g) = grid {
                SimGridInterface::shutdown(&*g);
                framework::refcount::release(&*g);
            }
        }
        wgen::base::shutdown(self);
        true
    }

    /// Whether the parent's button `id` is on. It finds the child button recursively (type 0x8810) and checks `IsOn`. Returns false when there is no such button.
    fn parent_button_on(&self, id: u32) -> bool {
        match self.parent().get_child_as_recursive(id, IID_IGZ_WIN_BTN) {
            Some(w) => as_btn(&*w).is_some_and(av_win::controls::btn::WinBtnInterface::is_on),
            None => false,
        }
    }

    /// Only handles the command {3, 0x287259f6 (button activated), id}. If the tutorial system's
    /// UI command filter returns false, it returns true with nothing else done. The id is compared
    /// as a signed 64-bit value.
    /// View buttons 0x5001..0x5011 and 0x5101..0x5111 (id - 0x100) go to `view_mode_command`, with
    /// 0x5005 (desirability) and 0x5008 (traffic) handled apart. 0x6001..0x600c and 0x6101..0x610c go
    /// to `desirability_command`. 0x8001..0x800c go to `traffic_command`.
    /// 0x8100 and 0x8101 swap the traffic flag and reset the data view. 1244842642 and 3935010982
    /// restore the view via button 0x5005. 3391648240 and 3391648241 update the highlights and the view,
    /// show the large window, and return true without reaching the window generator.
    /// 2317906389 executes command 0x6a935cf1 on the command server. 3928519129 and 3928519145 hide
    /// the window. 171100867, 2737614036, 3935010983 and 3935010984 show the small window. Anything else
    /// goes to the window generator's message handler.
    /// The button exclusion receives the parent of the window.
    pub fn do_win_message(&self, m: &mut Message) -> bool {
        if m.msg_type != 3 {
            return wgen::base::do_message(self, m);
        }
        if !::av_advisors::tutorial_system::filter_ui_command_message(m) {
            return true;
        }
        if m.p1 != 0x2872_59f6 {
            return wgen::base::do_message(self, m);
        }
        let id = m.p2.cast_signed();
        let in_range = |base: i64, n: u64| (id.wrapping_sub(base).cast_unsigned()) <= n;
        if id <= 0x6100 {
            if in_range(0x5001, 16) || in_range(0x5101, 16) {
                let button = (if in_range(0x5001, 16) { id } else { id - 0x100 }).trunc::<u32>();
                self.view_mode_command(button);
            } else if in_range(0x6001, 11) {
                self.desirability_command(id.trunc::<u32>());
            }
            return wgen::base::do_message(self, m);
        }
        if id <= 0x8100 {
            if in_range(0x6101, 11) {
                self.desirability_command((id - 0x100).trunc::<u32>());
            } else if in_range(0x8001, 11) {
                self.traffic_command(id.trunc::<u32>());
            } else if id == 0x8100 {
                do_button_exclusion(&*self.parent(), 0x8100, 2, 0x8100);
                self.put_traffic_mode(0);
                self.reset_data_view();
            }
            return wgen::base::do_message(self, m);
        }
        if id <= 3928519128 {
            if id <= 2317906388 {
                match id {
                    1244842642 => self.restore_view_from_desirable_button(),
                    171100867 => {
                        self.show_small_window();
                    }
                    33025 => {
                        do_button_exclusion(&*self.parent(), 0x8100, 2, 0x8101);
                        self.put_traffic_mode(1);
                        self.reset_data_view();
                    }
                    _ => {}
                }
                return wgen::base::do_message(self, m);
            }
            if in_range(3391648240, 1) {
                self.update_highlights();
                self.update();
                self.show_large_window();
                return true;
            }
            if id == 2317906389 {
                let cs = ctx().command_server();
                cs.execute_command_id(0x6a93_5cf1);
            } else if id == 2737614036 {
                self.show_small_window();
            }
            return wgen::base::do_message(self, m);
        }
        if id <= 3935010982 {
            match id {
                3928519129 | 3928519145 => {
                    WinInterface::hide_window(self);
                }
                3935010982 => self.restore_view_from_desirable_button(),
                _ => {}
            }
            return wgen::base::do_message(self, m);
        }
        if in_range(3935010983, 1) {
            self.show_small_window();
        }
        wgen::base::do_message(self, m)
    }

    /// View buttons 0x5001..0x5011: 0x5005 and 0x5008 are handled apart, and the others are passed to the view-mode handler with the button and view.
    fn view_mode_command(&self, button: u32) {
        let view = match button {
            0x5001 => 0,
            0x5002 => 5,
            0x5003 => 3,
            0x5004 => 27,
            0x5005 => {
                // L10034dab5
                do_button_exclusion(&*self.parent(), 0x5001, 17, 0x5005);
                self.show_desirable_window();
                let v = self.desirability_view();
                self.set_base_view(v.cast_unsigned());
                self.display_legend(v.cast_unsigned());
                self.put_large_view(v);
                return;
            }
            0x5006 => 10,
            0x5007 => 7,
            0x5008 => {
                // Sets the base view through this object's own method, the same method as before.
                do_button_exclusion(&*self.parent(), 0x5001, 17, 0x5008);
                self.show_traffic_window();
                let v = if self.parent_button_on(0x8001) { 9 } else { self.traffic_view() };
                self.set_base_view(v.cast_unsigned());
                self.display_legend(v.cast_unsigned());
                self.put_large_view(v);
                return;
            }
            0x5009 => 32,
            0x500a => 2,
            0x500b => 1,
            0x500c => 30,
            0x500d => 28,
            0x500e => 8,
            0x500f => 24,
            0x5010 => 25,
            0x5011 => 26,
            _ => unreachable!("view button outside 0x5001..0x5011"),
        };
        self.on_view_mode_button_selected(button, view);
    }

    /// Handles the desirability buttons 0x6001..0x600c.
    fn desirability_command(&self, button: u32) {
        const VIEWS: [i32; 12] = [40, 41, 42, 50, 51, 52, 53, 54, 60, 61, 62, 63];
        self.on_desirability_mode_button_selected(button, VIEWS[(button - 0x6001) as usize]);
    }

    /// Handles the traffic buttons 0x8001..0x800c. 0x8001 (view 9, sequence off) and 0x8002 (sequence
    /// on) are handled apart; the others select views 76..85.
    fn traffic_command(&self, button: u32) {
        match button {
            0x8001 | 0x8002 => {
                let p = self.parent();
                do_button_exclusion(&*p, 0x8001, 2, button);
                let on = button == 0x8002;
                enable_child_win_sequence(&*p, on);
                let v = if on { self.traffic_view().cast_unsigned() } else { 9 };
                self.set_base_view(v);
                self.display_legend(v);
            }
            _ => self.on_traffic_mode_button_selected(button, 76 + (button - 0x8003).cast_signed()),
        }
    }

    /// For ids 0x4a32b892 and 0xea8a8ea6: if button 0x5005 is on, it shows the desirable window and
    /// sets the desirability view. Otherwise, by the current view (`grid_view`): view 76 is traffic with
    /// the sequence on, view 9 is traffic with 9, and any other view shows the large window with the
    /// large-window setting.
    fn restore_view_from_desirable_button(&self) {
        let v = if self.parent_button_on(0x5005) {
            self.show_desirable_window();
            self.desirability_view()
        } else if self.grid_view() == 76 {
            self.show_traffic_window();
            self.traffic_view()
        } else if self.grid_view() == 9 {
            self.show_traffic_window();
            9
        } else {
            self.show_large_window();
            self.large_view()
        };
        self.set_base_view(v.cast_unsigned());
        self.display_legend(v.cast_unsigned());
    }
}

// ---------------------------------------------------------------------------------------------
// Data views (R-O0-03d): SetDataView, HookUpdateMessages and the view stack.

/// The resource type of the data views: PersistResourceKey {0x6534284a, 0x690f693f, inst}
/// (the `movabsq $0x690f693f6534284a` of `SetDataView`).
const DATA_VIEW_TYPE: u32 = 0x6534284a;
const DATA_VIEW_GROUP: u32 = 0x690f693f;
/// The instance of view `n` (n != 0) is `n + 0x4a0b6800` (`SetDataView`, `a2 + 1242261504` = 0x4a0b6800; the instances 0x4a0b68NN of `SimCity_1.dat`).
const DATA_VIEW_INSTANCE_BASE: u32 = 0x4a0b_6800;
/// The IID requested from `COM()` for the data view object.
const IID_DATA_VIEW_OBJECT: u32 = 0x8a175d6b;

/// Properties of the data view exemplar.
mod dv_prop {
    pub const OCCUPANT_TYPES: u32 = 0x4a0b47e0;
    pub const INVERT_TYPES: u32 = 0x4a0b47e1;
    pub const NO_EMPTY_LOTS: u32 = 0x4a0b47e2;
    pub const VIEW_LEVEL: u32 = 0x4a0b47e3;
    pub const COLOR_RAMP: u32 = 0x4a0b47e4;
    pub const GRID_VIEW: u32 = 0x4a0b47e5;
    pub const ZONE_ALPHA: u32 = 0x4a0b47e6;
    pub const RESAMPLE: u32 = 0x4a0b47e7;
    pub const LOT_AVERAGE_ZONES: u32 = 0x4a0b47e8;
    pub const HIGHLIGHT_VIEW: u32 = 0x4a0b47e9;
    pub const HIGHLIGHT_EFFECT: u32 = 0x4a0b47ea;
    pub const OBJECT_CLSID: u32 = 0x4a0b47eb;
    pub const SCALE_DIVISOR: u32 = 0x4a0b47ec;
    pub const F1F8: u32 = 0x4a0b47ed;
    pub const HIGHLIGHT_CIRCLE_COLOR: u32 = 0x4a0b47ee;
    pub const HIGHLIGHT_RECT_COLOR: u32 = 0x4a0b47ef;
    pub const EMPTY_LOT_TEXTURES: u32 = 0x4a0b47f0;
    pub const NETWORK_MODE: u32 = 0x4a0b47f1;
    pub const MINI_MAP_FLAG: u32 = 0x4a0b47f5;
    pub const FA8D_BYTES: u32 = 0x6b7c5cdd;
}

/// The minimap (0x4203) of the parent, found by a recursive child lookup with the IID of the
/// minimap interface.
const ID_DATA_VIEW_MINI_MAP: u32 = 0x4203;
/// The windows that the data view reset shows and hides, found by a recursive lookup by id.
const ID_RESET_A: u32 = 0x8a2871d6;
const ID_RESET_B: u32 = 0x8a2871c5;

/// Calls to SetDataView/HookUpdateMessages on objects that the port does not reach yet.
mod data_view_seams {
    use super::*;
    use av_iface::AnimationTickManagerInterface;
    use av_iface::prelude::ctx;
    use framework::message2::TargetRef;

    /// The animation tick manager from the global service locator, used without a null check.
    pub fn atm() -> Rc<dyn AnimationTickManagerInterface> {
        ::av_lib::sl_accessor::atm_typed().expect("SL::ATM()")
    }
    /// `this + 8`, the MessageTarget2Interface of the WinMapView.
    pub fn msg_target(v: &WinMapView) -> TargetRef {
        let rc: Rc<WinMapView> = v.me.upgrade().expect("cSC4WinMapView vivo");
        rc
    }
    /// Sets the current view level of the 3D view, with the view level (1, 2 or 3).
    pub fn view3d_slot23(level: i32) {
        ctx().view3d().set_current_view_level(level.cast_unsigned());
    }
    /// Sets the current view filter of the 3D view, with the occupant filter. The
    /// `ViewFilterInformation` is the filter itself, since it begins with the filter pointer.
    pub fn view3d_set_filter(f: &Rc<dyn OccupantFilterInterface>) {
        let info: Rc<av_iface::ViewFilterInformation> = f.clone();
        ctx().view3d().set_current_view_filter_info(Some(&info));
    }
    /// Gets the resource for the view key, as `ISCResExemplar`, with IID 0xa52160f5.
    pub fn rm_get_exemplar(type_id: u32, group: u32, instance: u32) -> Option<Rc<dyn av_iface::ResExemplarInterface>> {
        let key = PersistResourceKey { type_id, group_id: group, instance_id: instance };
        av_iface::sl::get_resource::<dyn av_iface::ResExemplarInterface>(&key)
    }
    /// Creates the custom view object for the class id stored in the data view's `OBJECT_CLSID`
    /// property, asking its class for the custom-view interface. The class object may be a
    /// wrapper that does not publish the interface itself, so the interface is resolved through
    /// the object's own lookup.
    pub fn gzcom_create(clsid: u32, iid: u32) -> Option<Rc<dyn av_iface::CustomView>> {
        let fw = ctx().try_fw()?;
        let got = fw.com_ref().get_class_object_rc(clsid, iid)?;
        debug_assert_eq!(iid, <dyn av_iface::CustomView as framework::object::InterfaceId>::IID);
        framework::object::role::<dyn av_iface::CustomView, _>(&got)
    }
}

/// The boolean is stored as a byte and is true when the byte is nonzero (`*p != 0`).
fn variant_bool(v: &dyn av_iface::VariantInterface) -> u8 {
    // SAFETY: the variant returns the pointer to its value; read as a byte, as the original does.
    unsafe { *(v.as_bool() as *const u8) }
}
/// Reads the value as an unsigned 32-bit integer.
fn variant_u32(v: &dyn av_iface::VariantInterface) -> u32 {
    // SAFETY: the variant returns the pointer to its value.
    unsafe { *v.as_uint32() }
}
/// `ref_uint32()` and `get_count()` as a slice.
fn variant_u32s(v: &dyn av_iface::VariantInterface) -> Vec<u32> {
    v.uint32_values()
}

/// The emulation of the `pshufb` that the original `SetDataView` writes as `rf_vec_pshufb(lo, hi,
/// mlo, mhi, metade)`: shuffles the 16 bytes of (lo, hi) by the mask (bit 7 zeroes) and returns the
/// requested half.
fn pshufb(lo: u64, hi: u64, mlo: u64, mhi: u64, half: u32) -> u64 {
    let src: [u8; 16] = (u128::from(hi) << 64 | u128::from(lo)).to_le_bytes();
    let m: [u8; 16] = (u128::from(mhi) << 64 | u128::from(mlo)).to_le_bytes();
    let mut out = [0u8; 16];
    for i in 0..16 {
        out[i] = if m[i] & 0x80 != 0 { 0 } else { src[(m[i] & 15) as usize] };
    }
    let v = u128::from_le_bytes(out);
    if half == 0 { v.trunc::<u64>() } else { (v >> 64) as u64 }
}

/// Runs after the ramp is interpolated into the palette. `map` receives the colour of `cells` with RGB premultiplied by alpha (`(c*a + 0x80) >> 8`). Both tables are then converted from ARGB to ABGR with `bswap(rotl(x, 8))`.
pub fn premultiply_and_swizzle(cells: &mut [u32; 256], map: &mut [u32; 256]) {
    for i in (0..256).step_by(4) {
        let c = [cells[i], cells[i + 1], cells[i + 2], cells[i + 3]];
        let a = c.map(|x| x >> 24);
        let pack = |f: &dyn Fn(usize) -> u32| {
            (u64::from(f(0)) | u64::from(f(1)) << 32, u64::from(f(2)) | u64::from(f(3)) << 32)
        };
        let alpha = |k: usize| u64::from(c[k] & 0xff00_0000);
        let (r0, r1) = pack(&|k| (c[k] & 0xff0000).wrapping_mul(a[k]).wrapping_add(0x80_0000));
        let (g0, g1) = pack(&|k| (c[k] & 0xff00).wrapping_mul(a[k]).wrapping_add(0x8000));
        let (b0, b1) = pack(&|k| (c[k] & 0xff).wrapping_mul(a[k]).wrapping_add(0x80));
        let (mr0, mr1) = (0xff07ffffff03ffffu64, 0xff0fffffff0bffffu64);
        let (mg0, mg1) = (0xffff06ffffff02ffu64, 0xffff0effffff0affu64);
        let (mb0, mb1) = (0xffffff05ffffff01u64, 0xffffff0dffffff09u64);
        let lo = pshufb(r0, r1, mr0, mr1, 0)
            | alpha(0)
            | alpha(1) << 32
            | pshufb(g0, g1, mg0, mg1, 0)
            | pshufb(b0, b1, mb0, mb1, 0);
        let hi = pshufb(r0, r1, mr0, mr1, 1)
            | alpha(2)
            | alpha(3) << 32
            | pshufb(g0, g1, mg0, mg1, 1)
            | pshufb(b0, b1, mb0, mb1, 1);
        map[i] = lo.trunc::<u32>();
        map[i + 1] = (lo >> 32) as u32;
        map[i + 2] = hi.trunc::<u32>();
        map[i + 3] = (hi >> 32) as u32;
    }
    let swz = |x: u32| x.rotate_left(8).swap_bytes();
    for x in cells.iter_mut().chain(map.iter_mut()) {
        *x = swz(*x);
    }
}

impl WinMapView {
    /// The base view, held inside `fade`, bytes 2..6.
    fn fae0(&self) -> u32 {
        let b = self.base_view_state();
        u32::from_le_bytes([b[2], b[3], b[4], b[5]])
    }
    /// The window visibility flag, written by show and hide, held inside `fade`, byte 6.
    fn fae4(&self) -> u8 {
        self.base_view_state()[6]
    }

    fn msg_server(&self) -> Rc<dyn framework::message2::MessageServer2Interface> {
        self.msg_server.borrow().clone().expect("cSC4WinMapView +0x1e0 (cIGZMessageServer2)")
    }

    /// Hooks this view's update messages. Sets the animation manager's priority for the view to 192 for view 76 and 0 otherwise, appends the message the view listens to (`AnimationTick` by default) to the pending list, sorts that list, and registers each ID for notifications on the server. Returns nothing.
    pub fn hook_update_messages(&self) {
        let target = data_view_seams::msg_target(self);
        let (priority, ids) = self.hook_update_plan();
        data_view_seams::atm().set_new_priority(Some(&target), priority);
        let srv = self.msg_server();
        for id in ids {
            srv.add_notification(&target, id);
        }
    }

    /// Computes the priority, appends the view's update message and sorts the pending list. Returns the IDs in the order `AddNotification` would be called.
    pub fn hook_update_plan(&self) -> (u32, Vec<u32>) {
        let view = self.grid_view();
        let priority = if view == 76 { 192 } else { 0 };
        let id: u32 = match view {
            1 => 705278490,
            24 => 1517146538, // kMessagePollutionWaterChange
            9 | 76 => 1763999175,
            2 => (-2016643661i32).cast_unsigned(),
            4 => (-1997910529i32).cast_unsigned(),
            7 => 1778893550,
            8 => (-93466437i32).cast_unsigned(), // kMessagePollutionAirChange
            10 => 1766251572,
            25 => (-630336821i32).cast_unsigned(), // kMessagePollutionGarbageChange
            26 => (-630336675i32).cast_unsigned(), // kMessagePollutionRadiationChange
            29 => 162977166,
            _ => (-2035478290i32).cast_unsigned(), // kMessageAnimationTick
        };
        let ids = {
            let mut v = self.hooked_message_ids.borrow_mut();
            v.push(id);
            framework::libcxx::sort(&mut v[..], |a, b| a < b);
            v.clone()
        };
        (priority, ids)
    }

    /// The minimap of the parent, as the data view asks for it (found by a recursive child lookup).
    fn data_view_mini_map(&self) -> Option<Rc<dyn WinMiniMapInterface>> {
        self.parent()
            .get_child_as_recursive(ID_DATA_VIEW_MINI_MAP, av_iface::IID_WIN_MINI_MAP)
            .and_then(|w| seams::as_mini_map(&w))
    }

    /// Switches the map to the given data view. Returns false if the map is not ready or the view has no instance, and true if the view is already current. Before switching, releases the current view object and removes notifications for each pending message ID, clearing the list.
    /// View 0 uses the default occupant filter, level 1, default zone alpha, clears cells and highlights, updates and refreshes the minimap (SetFlags(1, 0), Update, `InvalidateSelfAndParents`). It sets the current view to 0 without hooking update messages.
    /// Other views read their settings from the view's instance via the resource manager: the complex occupant filter, level, networks, palette, grid, scales and highlights, plus the object for the current view. Then it updates, refreshes the minimap, sets the current view and hooks update messages.
    pub fn set_data_view(&self, view: u32) -> bool {
        use dv_prop::*;
        if self.active() == 0 {
            return false;
        }
        let inst = if view == 0 { 0 } else { view.wrapping_add(DATA_VIEW_INSTANCE_BASE) };
        if inst.cast_signed() == self.current_view_instance() {
            return true;
        }
        let old = self.custom_view.borrow_mut().take();
        if let Some(o) = old {
            // Shuts down the custom view, then releases it.
            o.shutdown_custom_view();
            drop(o);
        }
        let hooked = self.hooked_message_ids.borrow().clone();
        if !hooked.is_empty() {
            let target = data_view_seams::msg_target(self);
            let srv = self.msg_server();
            for id in hooked {
                srv.remove_notification(&target, id);
            }
        }
        self.hooked_message_ids.borrow_mut().clear();
        let marked = || self.marked_cells.borrow().clone().expect("cSC4WinMapView +0x1e8 (SC4MarkedCellView)");
        let zm = || ctx().zone_manager();
        let terrain = || ctx().terrain();
        let lot_dev = || ctx().building_development_sim().get_lot_developer().expect("GetLotDeveloper");

        if view == 0 {
            let filter: Rc<dyn OccupantFilterInterface> =
                Rc::new(::av_lib::occupant_filter::DefaultOccupantFilter::default());
            data_view_seams::view3d_slot23(1);
            terrain().set_plumbing_info_display_state(false);
            terrain().set_water_surface_display_state(true);
            data_view_seams::view3d_set_filter(&filter);
            let z = zm();
            z.set_zone_display_alpha(z.get_default_zone_display_alpha().trunc::<u8>());
            lot_dev().set_force_empty_lot_base_textures(false);
            marked().clear_marked_cells();
            self.put_grid_view(0);
            self.put_resample_grid(0);
            self.put_lot_average(0);
            self.put_highlight_view(0);
            self.highlight_effect.borrow_mut().clear();
            self.update_highlights();
            self.update();
            if let Some(mm) = self.data_view_mini_map() {
                mm.set_flags(1, 0);
                mm.update();
                mm.as_igz_win().expect("cISC4WinMiniMap::AsIGZWin").invalidate_self_and_parents();
            }
            self.put_current_view_instance(0);
            drop(filter);
            return true;
        }

        let Some(ex) = data_view_seams::rm_get_exemplar(DATA_VIEW_TYPE, DATA_VIEW_GROUP, inst) else {
            return false;
        };
        let filter = ComplexViewOccupantFilter::new();
        filter.put_invert_types(0);
        filter.put_invert_networks(0);
        filter.put_include_empty_lots(1);
        let ph = ex.as_isc_property_holder().expect("cISCResExemplar::AsISCPropertyHolder");
        let val = |id: u32| ph.get_property(id).map(|p| p.get_property_value_mut());

        let mut invert = 1u8;
        if let Some(v) = val(OCCUPANT_TYPES) {
            let mut t = filter.occupant_types.borrow_mut();
            for x in variant_u32s(&*v) {
                if x != 0 {
                    t.push(x);
                }
            }
            invert = 0;
        }
        if let Some(v) = val(INVERT_TYPES) {
            invert = u8::from(variant_bool(&*v) != 0);
        }
        filter.put_invert_types(invert);
        filter.put_include_empty_lots(1);
        if let Some(v) = val(NO_EMPTY_LOTS)
            && variant_bool(&*v) != 0
        {
            filter.put_include_empty_lots(0);
        }
        let empty_tex = val(EMPTY_LOT_TEXTURES).is_some_and(|v| variant_bool(&*v) != 0);
        lot_dev().set_force_empty_lot_base_textures(empty_tex);
        let level: i32 = match val(VIEW_LEVEL) {
            None => 1,
            Some(v) => match variant_u32(&*v).cast_signed() {
                1 => 3,
                2 => 2,
                _ => 1,
            },
        };
        data_view_seams::view3d_slot23(level);
        terrain().set_plumbing_info_display_state(level == 3);
        terrain().set_water_surface_display_state(level == 1);
        // The network mode switch: the property 0x4a0b47f1 (0, 1, 2) picks the case; without it
        // or outside that, the level (1, 3, 2).
        let mode = match val(NETWORK_MODE).map(|v| variant_u32(&*v).cast_signed()) {
            Some(0) => 1,
            Some(1) => 3,
            Some(2) => 2,
            _ => level,
        };
        match mode {
            1 => {
                filter.put_invert_networks(1);
                filter.network_types.borrow_mut().extend_from_slice(&[4, 7]);
            }
            3 => {
                filter.put_invert_networks(1);
                filter.network_types.borrow_mut().push(7);
                filter.set_force_include_pipe_occupants(true);
            }
            2 => {
                filter.put_invert_networks(1);
                filter.network_types.borrow_mut().push(4);
                filter.set_force_include_subway_occupants(true);
            }
            _ => {}
        }
        if let Some(v) = val(FA8D_BYTES) {
            let data = v.uint32_values();
            let n = (v.get_count().trunc::<u8>()).min(8);
            self.put_travel_type_count(n);
            let mut b = self.travel_types();
            for (slot, x) in b.iter_mut().zip(data.iter()).take(n as usize) {
                // The low byte of each u32 of the variant.
                *slot = (*x).trunc::<u8>();
            }
            self.put_travel_types(b);
        }
        let filter_dyn: Rc<dyn OccupantFilterInterface> = filter.clone();
        data_view_seams::view3d_set_filter(&filter_dyn);
        let mut alpha = zm().get_default_zone_display_alpha().trunc::<u8>();
        if let Some(v) = val(ZONE_ALPHA) {
            // SAFETY: `as_uint8()` returns a pointer to the value.
            alpha = unsafe { *v.as_uint8() };
        }
        zm().set_zone_display_alpha(alpha);
        if let Some(v) = val(COLOR_RAMP) {
            let ramp = variant_u32s(&*v);
            let mut cells = self.cell_colors.borrow_mut();
            av_advisors::n_ui::interpolate_ramp_to_palette(&mut cells[..], 256, &ramp, ramp.len().trunc::<i32>());
            premultiply_and_swizzle(&mut cells, &mut self.map_colors.borrow_mut());
        }
        marked().clear_marked_cells();
        self.put_grid_view(0);
        if let Some(v) = val(GRID_VIEW) {
            self.put_grid_view(variant_u32(&*v).cast_signed());
        }
        let g = self.grid_view();
        marked().set_should_use_network_altitude(g == 9 || g == 76);
        self.put_grid_mode(1);
        if let Some(v) = val(F1F8) {
            self.put_grid_mode(variant_u32(&*v).cast_signed());
        }
        self.put_resample_grid(0);
        if let Some(v) = val(RESAMPLE) {
            self.put_resample_grid(variant_bool(&*v));
        }
        self.put_lot_average(0);
        if let Some(v) = val(LOT_AVERAGE_ZONES) {
            self.put_lot_average(1);
            self.put_lot_average_zone_mask(variant_u32(&*v));
        }
        self.put_resample_grid(self.resample_grid() | self.lot_average());
        self.put_uint16_scale(256);
        self.put_sint16_scale(256);
        self.put_scale_divisor(256);
        if let Some(v) = val(SCALE_DIVISOR) {
            let d = variant_u32(&*v).cast_signed();
            if (d.wrapping_sub(2).cast_unsigned()) <= 0xfffffd {
                // `divl` (0xffff00 unsigned, zero-extended) and `idivq` + `cltq` (0x7fff00).
                self.put_uint16_scale(i64::from(0xff_ff00u32 / d.cast_unsigned()));
                self.put_sint16_scale(i64::from((0x7f_ff00i64 / i64::from(d)).trunc::<i32>()));
            }
            self.put_scale_divisor(d);
        }
        self.put_highlight_view(0);
        if let Some(v) = val(HIGHLIGHT_VIEW) {
            self.put_highlight_view(variant_u32(&*v).cast_signed());
        }
        self.highlight_effect.borrow_mut().clear();
        if let Some(v) = val(HIGHLIGHT_EFFECT) {
            let mut s = framework::string::EngineString::new();
            v.get_val_string(&mut s);
            *self.highlight_effect.borrow_mut() = s.to_char().to_string();
        }
        self.put_highlight_rect_color(0);
        self.put_highlight_circle_color(0);
        if let Some(v) = val(HIGHLIGHT_RECT_COLOR) {
            self.put_highlight_rect_color(variant_u32(&*v));
        }
        if let Some(v) = val(HIGHLIGHT_CIRCLE_COLOR) {
            self.put_highlight_circle_color(variant_u32(&*v));
        }
        if let Some(v) = val(OBJECT_CLSID) {
            let clsid = variant_u32(&*v);
            let old = self.custom_view.borrow_mut().take();
            drop(old);
            let o = data_view_seams::gzcom_create(clsid, IID_DATA_VIEW_OBJECT);
            if let Some(o) = &o {
                // Initializes the custom view.
                o.init_custom_view();
            }
            *self.custom_view.borrow_mut() = o;
        }
        self.update_highlights();
        self.update();
        let mm = self.data_view_mini_map();
        if let Some(mm) = &mm {
            mm.set_flags(1, 0);
            if let Some(v) = val(MINI_MAP_FLAG)
                && variant_bool(&*v) != 0
            {
                mm.set_flags(1, 1);
            }
            mm.update();
            mm.as_igz_win().expect("cISC4WinMiniMap::AsIGZWin").invalidate_self_and_parents();
        }
        self.put_current_view_instance(inst.cast_signed());
        self.hook_update_messages();
        drop(mm);
        drop(filter_dyn);
        drop(filter);
        true
    }

    /// Resets the map to the view on top of the view stack. If the stack is empty, it uses the base view when one is set, otherwise view 0. Then it applies that view with `SetDataView`.
    /// On the parent, 0x8a2871d6 is shown when no base view is set, and 0x8a2871c5 is shown and brought to front when one is. If the legend 0x8a2871c3 is visible, the legend is redisplayed.
    pub fn reset_data_view(&self) {
        let (view, not_base) = if let Some(&top) = self.view_stack.borrow().front() {
            (top, true)
        } else if self.fae4() != 0 {
            (self.fae0(), false)
        } else {
            (0, true)
        };
        self.set_data_view(view);
        let p = self.parent();
        let a = p.get_child_window_from_id_recursive(ID_RESET_A);
        let b = p.get_child_window_from_id_recursive(ID_RESET_B);
        if let Some(a) = a {
            a.set_flag(VISIBLE, !not_base);
        }
        if let Some(b) = b {
            b.set_flag(VISIBLE, not_base);
            if not_base {
                b.pull_to_front();
            }
        }
        if av_win::controls::utils::get_window_visible(&*p, win_id::B) {
            self.display_legend(view);
        }
    }

    /// The window visibility flag: set to 1 by show, 0 by hide.
    fn set_fae4(&self, v: u8) {
        let mut b = self.base_view_state();
        b[6] = v;
        self.put_base_view_state(b);
    }

    /// Shows the map on the parent window, without checking that the parent exists. If the legend 0x8a2871c3 is not visible, 0x8a2871b1 is shown. Then 0x8a2871b2 is shown.
    /// Each ID in `SHOW_WINDOW_BUTTON_IDS` found under the parent gets this view as its notification target. The legend is then displayed with `DisplayLegend(0)`.
    /// On the first show, when the view's show counter is at its initial value of 99, the buttons 0x5001, 0x6001, 0x8001, 0x8100 and 0x8003 are toggled on. Each is looked up again on the parent with IID 0x8810. The parent's child window sequence is disabled and the counter is set to 40.
    /// Finally the shown flag is set to 1 and `ResetDataView` is called. `DisplayLegend` and `ResetDataView` are passed in as parameters so tests can substitute them. Returns true.
    pub fn show_window_with(&self, display_legend: &dyn Fn(u32), reset_data_view: &dyn Fn()) -> bool {
        let p = self.parent();
        if !av_win::controls::utils::get_window_visible(&*p, win_id::B) {
            set_window_visible(&*p, win_id::SMALL, true, false);
        }
        set_window_visible(&*p, win_id::A, true, false);
        let me: Option<WinRef> = self.me.upgrade().map(|rc| rc as WinRef);
        for &id in &SHOW_WINDOW_BUTTON_IDS {
            if let Some(w) = p.get_child_window_from_id_recursive(id) {
                w.set_notification_target(me.as_ref());
            }
        }
        display_legend(0);
        if self.desirability_view() == 99 {
            for id in [0x5001u32, 0x6001, 0x8001, 0x8100, 0x8003] {
                // Looks up the parent again for each button.
                let p = self.parent();
                if let Some(w) = p.get_child_as_recursive(id, IID_IGZ_WIN_BTN)
                    && let Some(b) = as_btn(&*w)
                {
                    b.toggle_on();
                }
            }
            enable_child_win_sequence(&*self.parent(), false);
            self.put_desirability_view(40);
        }
        self.set_fae4(1);
        reset_data_view();
        true
    }

    /// Hides the map on the parent. If window 0x8a2871b1 is not found there, returns false and changes nothing.
    /// Otherwise it hides 0x4200, 0x8a2871b1, 0x8a2871b2, 0xaa32bcd4, 0xaa32bcd5, 0x8a2871c3 and 0x8a2871c4, clears the shown flag, and calls `reset_data_view`, which is passed in as a parameter so tests can substitute it. Returns true.
    pub fn hide_window_with(&self, reset_data_view: &dyn Fn()) -> bool {
        let p = self.parent();
        if p.get_child_window_from_id_recursive(win_id::SMALL).is_none() {
            return false;
        }
        for id in [ID_HIDE_4200, win_id::SMALL, win_id::A, win_id::LARGE, win_id::DESIRABLE, win_id::B, win_id::LEGEND]
        {
            set_window_visible(&*p, id, false, false);
        }
        self.set_fae4(0);
        reset_data_view();
        true
    }

    /// Pushes the view onto the front of the view stack and resets the data view.
    pub fn push_view(&self, view: u32) {
        self.view_stack.borrow_mut().push_front(view);
        self.reset_data_view();
    }

    /// Removes the first occurrence of the view, searching from the top of the stack, and resets the data view. If the view is not in the stack, does nothing.
    pub fn pop_view(&self, view: u32) {
        let pos = self.view_stack.borrow().iter().position(|&v| v == view);
        let Some(i) = pos else { return };
        self.view_stack.borrow_mut().remove(i);
        self.reset_data_view();
    }

    /// Stores the base view and resets the data view.
    pub fn set_base_view(&self, view: u32) {
        let mut b = self.base_view_state();
        b[2..6].copy_from_slice(&view.to_le_bytes());
        self.put_base_view_state(b);
        self.reset_data_view();
    }
}

/// The view-manager interface returned by the 3D view window's `GetViewManager`. `AddRef` and Release forward to the embedded window object, whose reference count is the Rc, and only report that count.
impl Object for WinMapView {
    // The exposed interfaces are generated from the skeleton's face list. AddRef and Release come from the window base with no side effects, so the defaults apply. The message-target interface is not a face; the window base provides it.
    framework::interfaces! { WinMapView {
        dyn framework::message2::MessageTarget2Interface,
        dyn av_iface::ViewManager,
        dyn WinGenInterface,
        dyn Object,
        dyn WinInterface,
        struct WinMapView,
    } }
}

/// The class itself as a face keyed by its CLSID 0x28c5a41f (the C pattern (3) of
/// docs/ARCHITECTURE.md "Type-safe seams"; port-only, the original's interface lookup does not
/// answer a CLSID), for View3DWin, which calls the non-virtual `InitWindow` on the window
/// its script made.
impl framework::object::InterfaceId for WinMapView {
    const IID: u32 = 0x28c5_a41f;
}
framework::role_slot!(WinMapView);

impl av_iface::ViewManager for WinMapView {
    /// Slot 3: [`WinMapView::set_base_view`].
    fn set_base_view(&self, base_view: u32) {
        WinMapView::set_base_view(self, base_view);
    }
    /// Slot 4: [`WinMapView::push_view`].
    fn push_view(&self, view: u32) {
        WinMapView::push_view(self, view);
    }
    /// Slot 5: [`WinMapView::pop_view`].
    fn pop_view(&self, view: u32) {
        WinMapView::pop_view(self, view);
    }
}

/// Releases the current view object, then drops the view stack, the pending message list, the string, the two sets and the window base. In Rust these are plain field drops, and their order is not observable.
impl WinInterface for WinMapView {
    av_win::impl_win_plumbing!(r#gen.win);
    /// The class's interface lookup (its `com_class!` faces), typed.
    fn as_gen_win(self: std::rc::Rc<Self>) -> Option<std::rc::Rc<dyn WinGenInterface>> {
        Some(self)
    }

    /// Returns true for the message-target-2 and view-manager interfaces. Anything else is passed to the window base's `query_interface`. `AddRef` and Release forward to the window base, whose count is the Rc.
    fn query_interface(&self, iid: u32) -> bool {
        match iid {
            IID_IGZ_MESSAGE_TARGET2 | IID_VIEW_MANAGER => true,
            _ => wgen::base::query_interface(iid),
        }
    }
    /// Handles window messages.
    fn do_message(&self, m: &mut Message) -> bool {
        self.do_win_message(m)
    }
    /// Initialises the view.
    fn init(&self) -> bool {
        self.map_view_init()
    }
    /// Shuts the view down.
    fn shutdown(&self) -> bool {
        self.map_view_shutdown()
    }
    /// Shows the view. See [`WinMapView::show_window_with`].
    fn show_window(&self) -> bool {
        self.show_window_with(&|v| self.display_legend(v), &|| self.reset_data_view())
    }
    /// Hides the view. See [`WinMapView::hide_window_with`].
    fn hide_window(&self) -> bool {
        self.hide_window_with(&|| self.reset_data_view())
    }
    /// Reports whether the view is visible. Returns false without a parent or without the map window 0x8a2871b2. Otherwise returns the window's visible flag.
    fn is_visible(&self) -> bool {
        let Some(p) = self.get_parent_win() else { return false };
        let Some(w) = p.get_child_window_from_id_recursive(ID_MAP_VIEW_PANEL) else { return false };
        w.get_flag(VISIBLE)
    }
    fn set_area(&self, l: i32, t: i32, r: i32, b: i32) {
        wgen::base::set_area(self, l, t, r, b);
    }
    fn is_point_in_window_screen_coordinates(&self, x: i32, y: i32) -> bool {
        wgen::base::is_point_in_window_screen_coordinates(self, x, y)
    }
    fn set_caption(&self, caption: &str) {
        wgen::base::set_caption(self, caption);
    }
    fn set_cursor(&self, cursor: Option<Rc<Cursor>>, update: bool) -> bool {
        wgen::base::set_cursor(self, cursor, update)
    }
    fn on_paint(&self) -> bool {
        wgen::base::on_paint(self)
    }
    fn on_key_down(&self, key: u32, flags: u32) -> bool {
        wgen::base::on_key_down(self, key, flags)
    }
    fn on_key_up(&self, key: u32, flags: u32) -> bool {
        wgen::base::on_key_up(self, key, flags)
    }
    fn on_mouse_down_l(&self, x: i32, y: i32, flags: u32) -> bool {
        wgen::base::on_mouse_down_l(self, x, y, flags)
    }
    fn on_mouse_up_l(&self, x: i32, y: i32, flags: u32) -> bool {
        wgen::base::on_mouse_up_l(self, x, y, flags)
    }
    fn on_mouse_move(&self, x: i32, y: i32, flags: u32) -> bool {
        wgen::base::on_mouse_move(self, x, y, flags)
    }
    fn on_command(&self, code: u32, p: u64) -> bool {
        wgen::base::on_command(self, code, p)
    }
}

impl WinGenInterface for WinMapView {
    fn win_gen(&self) -> &WinGen {
        &self.r#gen
    }
    fn as_win_gen_dyn(&self) -> &dyn WinGenInterface {
        self
    }
}

/// Floor and ceiling in `update` are computed inline with the magic-constant rounding trick, plus a correction step. `update` has no test: it needs the framework running to create its buffer and find the minimap in the parent.
#[cfg(test)]
mod tests_r_o0_03c {
    use super::{magic_ceil, magic_floor};

    #[test]
    fn r_o0_03c_magic_rounding() {
        // rint ties to even at x - 0.5 = 2.5 (x = 3.0) and 3.5 (x = 4.0): the correction gives floor.
        for &(x, f, c) in &[
            (2.3f32, 2, 3),
            (2.5, 2, 3),
            (2.7, 2, 3),
            (3.0, 3, 3),
            (4.0, 4, 4),
            (-0.5, -1, 0),
            (-1.0, -1, -1),
            (-2.25, -3, -2),
            (0.0, 0, 0),
            (255.99, 255, 256),
        ] {
            assert_eq!(magic_floor(x), f, "floor {x}");
            assert_eq!(magic_ceil(x), c, "ceil {x}");
        }
    }
}

#[cfg(test)]
mod tests_custom_view;

#[cfg(test)]
mod tests_large_city;

#[cfg(test)]
mod tests_traffic_volume;

#[cfg(test)]
mod tests_show_hide_window {
    //! Tests show and hide against real window objects: the map view and its panel windows under one parent, built the way the game scripts build them.
    use super::*;

    fn child(parent: &WinRef, id: u32) {
        let w: WinRef = WinGen::new();
        w.init();
        w.set_id(id);
        parent.child_add(&w);
    }

    fn shown(parent: &WinRef, id: u32) -> bool {
        av_win::controls::utils::get_window_visible(&**parent, id)
    }

    /// The main panel's data view button reaches the map view through a handler that shows the Mayor sub panel for that button. Each press shows the panel again rather than toggling it, so a second press does not hide it.
    /// Showing a window hides nothing, so the legend stays up.
    /// The panel closes through its own close buttons, or when another Mayor sub panel is shown. Both hide it, which also hides the legend along with the rest.
    #[test]
    fn second_show_keeps_the_panel_and_hide_window_closes_it() {
        // `ChildAdd` asks the window manager whether the windows are valid.
        let (wm, _gs) = av_win::testing::setup(800, 600);
        let main = wm.get_main_window().expect("main window");
        let parent: WinRef = WinGen::new();
        parent.init();
        main.child_add(&parent);
        for id in [ID_HIDE_4200, win_id::SMALL, win_id::A, win_id::LARGE, win_id::DESIRABLE, win_id::B, win_id::LEGEND]
        {
            child(&parent, id);
        }
        let mv = WinMapView::new();
        // Only `GetParentWin` is needed: `ChildAdd` would run the map view's `Init`, which wants
        // the city's message server.
        let w: WinRef = mv.clone();
        assert!(w.set_parent_win(Some(&parent)));
        // Not the first show (`desirability_view` is not 99): no toggle on and no enabling of the
        // child window sequence.
        mv.put_desirability_view(40);
        let none = |_: u32| {};
        let reset = || {};

        mv.show_window_with(&none, &reset);
        set_window_visible(&*parent, win_id::B, true, false); // DisplayLegend shows the legend
        assert!(shown(&parent, win_id::A));
        assert!(WinInterface::is_visible(&*mv));

        mv.show_window_with(&none, &reset);
        assert!(shown(&parent, win_id::B), "a second ShowWindow does not close the legend");
        assert!(WinInterface::is_visible(&*mv));

        assert!(mv.hide_window_with(&reset));
        for id in [ID_HIDE_4200, win_id::SMALL, win_id::A, win_id::LARGE, win_id::DESIRABLE, win_id::B, win_id::LEGEND]
        {
            assert!(!shown(&parent, id), "HideWindow left 0x{id:08x} visible");
        }
        assert!(!WinInterface::is_visible(&*mv));
    }
}

#[cfg(test)]
mod tests_windowless {
    //! The HTML HUD's map view has no data panel: selecting, showing and hiding views must work without any of the
    //! panel's windows, and the view itself never becomes visible.
    use super::*;

    #[test]
    fn a_windowless_view_selects_views_without_panel_windows() {
        let (wm, _gs) = av_win::testing::setup(800, 600);
        let main = wm.get_main_window().expect("main window");
        let holder: WinRef = win::new_gzwin();
        main.child_add(&holder);
        let mv = WinMapView::new_windowless();
        // Only `GetParentWin` is needed: `ChildAdd` would run `Init`, which wants the city's message server.
        let w: WinRef = mv.clone();
        assert!(w.set_parent_win(Some(&holder)));
        assert!(!w.get_flag(VISIBLE));

        // The HUD's pick: the panel counts as shown with its first-show defaults, and the view is the base view.
        mv.select_base_view(2);
        assert_eq!((mv.fae0(), mv.fae4()), (2, 1));
        assert_eq!(mv.desirability_view(), 40);
        assert_eq!(mv.large_view(), 2);

        // The classic routes into the view (view buttons, the advisors' and the Mayor panel's show) find no panel
        // window and carry on.
        assert!(!mv.on_view_mode_button_selected(0x5003, 3));
        assert_eq!(mv.fae0(), 3);
        mv.display_legend(3);
        assert!(WinInterface::show_window(&*mv));
        assert!(!WinInterface::is_visible(&*mv));
        assert!(!w.get_flag(VISIBLE));

        // Off is view 0.
        mv.select_base_view(0);
        assert_eq!(mv.fae0(), 0);
        assert!(holder.win().children().len() <= 1, "no panel window was created");
        assert!(w.win().children().is_empty());
    }
}

#[cfg(test)]
mod tests_a5_safe_lot_iterator {
    //! Inline walk of the lot list in `DisplayStandardUint8Grid` using the safe-list iterator over lot pointers, followed by releasing that iterator.
    use super::*;
    use av_iface::safe_list::SafeList;
    use framework::libcxx::ByAddress;

    #[test]
    fn next_lot_walks_and_release_leaves_the_list() {
        // The lots are only compared by address: a list of none gives end() at once.
        let list: SafeList<ByAddress<Rc<dyn LotInterface>>> = SafeList::new();
        let it = list.get_iterator();
        assert!(seams::next_lot(&it).is_none());
        assert_eq!(list.iterators.borrow().len(), 1);
        seams::release_lot_iterator(&it);
        assert!(list.iterators.borrow().is_empty());
    }
}

#[cfg(test)]
mod state_tests {
    use super::*;

    #[test]
    fn state_structs_are_send_and_sync() {
        fn assert_plain<T: Send + Sync>() {}
        assert_plain::<OccupantFilterState>();
        assert_plain::<MapViewState>();
    }
}
