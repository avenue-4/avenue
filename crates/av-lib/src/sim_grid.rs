//! `SimGrid`<T>: the tract grid behind every simulator layer (crime, pollution, land value,
//! traffic...). A template in the original, instantiated for u8, i8, i16, u16, u32, i32, u64, i64,
//! f32 and f64; every instantiation has the same machine code up to the cell type, so the port is
//! one generic struct.
//! The grid holds: pointers to its serializable and simulator interfaces, an initialized flag,
//! a reference count, a class identifier, an instance ID, the tract size (cells per tract side),
//! a tract shift, the tract counts in X and Z, the tract widths, their reciprocals, and the
//! per-tract cell vectors indexed [x][z] in `data`.

use av_iface::prelude::ctx;
use std::cell::{Cell, Ref, RefCell, RefMut};
use std::rc::Rc;

use av_iface::{CityInterface, IStream, OStream, Object, Serializable, SimGridInterface};

/// Interface ID for the sim grid interface. It is the same for every element type, and the interface lookup checks it first.
pub const IID_SIM_GRID: u32 = 0xc9bd_939a;

use framework::x86::cvttsd2si as cvtt_i32;

use framework::cast::*;
use framework::x86::cvttsd2si64 as cvtt_i64;

/// Converts a `f64` to `u64`. Values from 2^63 upward have 2^63 subtracted, are truncated to an integer, and then have the top bit set again. NaN takes the low branch.
fn cvtt_u64(f: f64) -> u64 {
    const TWO63: f64 = 9.223_372_036_854_776e18;
    if f >= TWO63 { (cvtt_i64(f - TWO63).cast_unsigned()) ^ 0x8000_0000_0000_0000 } else { cvtt_i64(f).cast_unsigned() }
}

/// x86 `divsd`: neither operand can be NaN here (both come from integers), so a NaN result is an
/// invalid operation (0/0), which x86 answers with the default NaN, negative (0xfff8...): ARM
/// gives the positive one.
fn divsd(a: f64, b: f64) -> f64 {
    let r = a / b;
    if r.is_nan() { f64::from_bits(0xfff8_0000_0000_0000) } else { r }
}

/// A cell type of SimGrid<T>: what changes between the instantiations.
pub trait SimGridValue: av_iface::SimGridCell + Copy + Default + PartialEq + std::fmt::Debug + 'static {
    /// Class ID stored on each grid at construction. Each element type has its own value, registered with the class factory for that type.
    const CLSID: u32;
    /// `(long long)value`, the accumulator of the averages: zero/sign extension for the integers
    /// (`movzbl`/`movsbq`/`movl`...), the u64 bits as they are (`addq` straight from memory),
    /// `cvttss2si`/`cvttsd2si` to 64 bits for the floats.
    fn to_sum(self) -> i64;
    /// `(T)(sum / (double)(countX * countZ))`: `cvttsd2si` to eax for the types up to 32 bits
    /// (rax for u32), the u64 sequence, `cvtsd2ss` for float, the double as is.
    fn from_avg(avg: f64) -> Self;
    /// The OStream setter of the type (Write: slot 4 i8, 5 u8, 6 i16, 7 u16, 8 i32, 9 u32,
    /// 10 i64, 11 u64, 12 f32, 13 f64).
    fn write_to(self, s: &dyn OStream) -> bool;
    /// The IStream getter of the type, same slots as `write_to`.
    fn read_from(s: &dyn IStream, v: &mut Self) -> bool;
}

macro_rules! int_value {
    ($t:ty, $clsid:expr, $set:ident, $get:ident, $cvt:ident) => {
        impl SimGridValue for $t {
            const CLSID: u32 = $clsid;
            // Instantiated for every integer type: the widening/wrapping conversion to `i64` is the point.
            #[allow(clippy::cast_lossless, clippy::cast_possible_wrap)]
            fn to_sum(self) -> i64 {
                self as i64
            }
            // Instantiated for every integer type: narrowing the converted average is the point.
            #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
            fn from_avg(avg: f64) -> Self {
                $cvt(avg) as $t
            }
            fn write_to(self, s: &dyn OStream) -> bool {
                s.$set(self)
            }
            fn read_from(s: &dyn IStream, v: &mut Self) -> bool {
                s.$get(v)
            }
        }
    };
}

int_value!(u8, 0x49b9_e602, set_uint8, get_uint8, cvtt_i32);
int_value!(i8, 0x49b9_e603, set_sint8, get_sint8, cvtt_i32);
int_value!(u16, 0x49b9_e604, set_uint16, get_uint16, cvtt_i32);
int_value!(i16, 0x49b9_e605, set_sint16, get_sint16, cvtt_i32);
int_value!(u32, 0x49b9_e606, set_uint32, get_uint32, cvtt_i64);
int_value!(i32, 0x49b9_e607, set_sint32, get_sint32, cvtt_i32);
int_value!(u64, 0x49b9_e608, set_uint64, get_uint64, cvtt_u64);
int_value!(i64, 0x49b9_e609, set_sint64, get_sint64, cvtt_i64);

impl SimGridValue for f32 {
    const CLSID: u32 = 0x49b9_e60a;
    fn to_sum(self) -> i64 {
        cvtt_i64(f64::from(self))
    }
    fn from_avg(avg: f64) -> Self {
        avg.to_f32_lossy()
    }
    fn write_to(self, s: &dyn OStream) -> bool {
        s.set_float32(self)
    }
    fn read_from(s: &dyn IStream, v: &mut Self) -> bool {
        s.get_float32(v)
    }
}

impl SimGridValue for f64 {
    const CLSID: u32 = 0x49b9_e60b;
    fn to_sum(self) -> i64 {
        cvtt_i64(self)
    }
    fn from_avg(avg: f64) -> Self {
        avg
    }
    fn write_to(self, s: &dyn OStream) -> bool {
        s.set_float64(self)
    }
    fn read_from(s: &dyn IStream, v: &mut Self) -> bool {
        s.get_float64(v)
    }
}

/// The four city getters that `SetTractSize` reads through the city handle, in the order it calls
/// them: `cell_count_x` (cell count in X), `cell_count_z` (cell count in Z), `CellWidthX` (cell
/// width in X), and `CellWidthZ` (cell width in Z).
pub trait SimGridCity {
    fn cell_count_x(&self) -> i32;
    fn cell_count_z(&self) -> i32;
    fn cell_width_x(&self) -> f32;
    fn cell_width_z(&self) -> f32;
}

impl SimGridCity for dyn CityInterface {
    fn cell_count_x(&self) -> i32 {
        CityInterface::cell_count_x(self)
    }
    fn cell_count_z(&self) -> i32 {
        CityInterface::cell_count_z(self)
    }
    fn cell_width_x(&self) -> f32 {
        CityInterface::cell_width_x(self)
    }
    fn cell_width_z(&self) -> f32 {
        CityInterface::cell_width_z(self)
    }
}

/// Plain-data header of a grid: everything except the cell rows and the reference count.
#[derive(Clone, Copy, Debug, PartialEq)]
struct SimGridState {
    initialized: bool,
    clsid: u32,
    instance_id: u32,
    tract_size: i32,
    tract_shift: i32,
    tract_count_x: i32,
    tract_count_z: i32,
    tract_width_x: f32,
    tract_width_z: f32,
    one_over_tract_width_x: f32,
    one_over_tract_width_z: f32,
}

/// Destruction only frees the vector of rows, through the `Vec`'s `Drop`. Nothing else needs releasing.
pub struct SimGrid<T: SimGridValue> {
    st: Cell<SimGridState>,
    ref_count: framework::refcount::RefCount,
    /// Cells indexed `[x][z]`. Each cell is a `Cell`, so readers and writers share one borrow of
    /// the rows; only `init` and `read` resize them, through `borrow_mut`.
    data: RefCell<Vec<Vec<Cell<T>>>>,
}

impl<T: SimGridValue> SimGrid<T> {
    /// Builds an empty grid with the class ID set, tract size 0 and an empty row vector. The other fields are zeroed. The count and flag start at 0, and the creators call `AddRef` and `init` right after.
    pub fn new() -> Rc<Self> {
        Rc::new(Self {
            st: Cell::new(SimGridState {
                initialized: false,
                clsid: T::CLSID,
                instance_id: 0,
                tract_size: 0,
                tract_shift: 0,
                tract_count_x: 0,
                tract_count_z: 0,
                tract_width_x: 0.0,
                tract_width_z: 0.0,
                one_over_tract_width_x: 0.0,
                one_over_tract_width_z: 0.0,
            }),
            ref_count: framework::refcount::RefCount::new(0),
            data: RefCell::new(Vec::new()),
        })
    }

    /// The initialized flag (Init sets it, Shutdown clears it, Read/Write carry it).
    pub fn is_initialized(&self) -> bool {
        self.st.get().initialized
    }

    /// Applies `f` to a copy of the header and stores the result.
    fn update(&self, f: impl FnOnce(&mut SimGridState)) {
        let mut s = self.st.get();
        f(&mut s);
        self.st.set(s);
    }

    fn rows(&self) -> Ref<'_, [Vec<Cell<T>>]> {
        Ref::map(self.data.borrow(), Vec::as_slice)
    }

    /// Borrows the rows to resize them; panics if a caller still holds the rows.
    fn rows_mut(&self) -> RefMut<'_, Vec<Vec<Cell<T>>>> {
        self.data.borrow_mut()
    }

    /// Sets the tract size in cells. Setting the current size does nothing. Otherwise the shift is floor(log2(size)), tract counts are the city's cell counts shifted right by that amount, and widths are the size times the city's cell width, with their reciprocals stored. The row vector is resized to `countX` and each row to `countZ`. Existing cells are kept and new cells are zero. A negative count panics here.
    pub fn set_tract_size_on<C: SimGridCity + ?Sized>(&self, size: i32, city: &C) {
        let mut st = self.st.get();
        if st.tract_size == size {
            return;
        }
        st.tract_size = size;
        st.tract_shift = 0;
        if size >= 2 {
            let mut s = size.cast_unsigned();
            let mut n = 0;
            loop {
                let old = s;
                s >>= 1;
                n += 1;
                if old <= 3 {
                    break;
                }
            }
            st.tract_shift = n;
        }
        let sh = st.tract_shift;
        st.tract_count_x = shr(city.cell_count_x(), sh);
        st.tract_count_z = shr(city.cell_count_z(), sh);
        st.tract_width_x = st.tract_size.to_f32_lossy() * city.cell_width_x();
        let wz = st.tract_size.to_f32_lossy() * city.cell_width_z();
        st.tract_width_z = wz;
        st.one_over_tract_width_x = 1.0 / st.tract_width_x;
        st.one_over_tract_width_z = 1.0 / wz;
        self.st.set(st);
        let mut rows = self.rows_mut();
        rows.resize_with((st.tract_count_x as isize).cast_unsigned(), Vec::new);
        let count_z = st.tract_count_z;
        for row in rows.iter_mut() {
            row.resize((count_z as isize).cast_unsigned(), Cell::new(T::default()));
        }
    }
}

/// `cell >> shift` with the tract shift as the shift amount.
fn shr(v: i32, shift: i32) -> i32 {
    v >> u32::from(shift.trunc::<u8>() & 31)
}

impl<T: SimGridValue> SimGridInterface<T> for SimGrid<T> {
    /// Sets the initialised flag and returns true.
    fn init(&self) -> bool {
        self.update(|s| s.initialized = true);
        true
    }

    /// Clears the initialised flag and returns true.
    fn shutdown(&self) -> bool {
        self.update(|s| s.initialized = false);
        true
    }

    /// Returns the instance ID.
    fn get_instance_id(&self) -> u32 {
        self.st.get().instance_id
    }

    /// Sets the instance ID.
    fn set_instance_id(&self, id: u32) {
        self.update(|s| s.instance_id = id);
    }

    /// Returns the value of the tract containing the given cell. The cell coordinates are shifted right by the tract shift. There is no bounds check, so out-of-range coordinates panic here.
    fn get_cell_value(&self, x: i32, z: i32) -> T {
        let s = self.st.get().tract_shift;
        self.rows()[(shr(x, s) as isize).cast_unsigned()][(shr(z, s) as isize).cast_unsigned()].get()
    }

    /// Average value over a rectangle of cells. A rectangle inside a single tract returns that tract's value unchanged. Otherwise every cell adds its tract's value to a 64-bit sum, and the result is the sum divided by the cell count, cast to `T`. `countX * countZ` is computed in 32 bits. With no cells the division is 0/0 or 0/x. The loops only run when the count is positive, using 32-bit signed bounds.
    fn get_average_value_in_cell_rect(&self, x1: i32, z1: i32, count_x: i32, count_z: i32) -> T {
        let s = self.st.get().tract_shift;
        let rows = self.rows();
        let z_end = count_z.wrapping_add(z1);
        let tx = shr(x1, s);
        if tx == shr(count_x.wrapping_add(x1).wrapping_sub(1), s) {
            let tz = shr(z1, s);
            if tz == shr(z_end.wrapping_sub(1), s) {
                return rows[(tx as isize).cast_unsigned()][(tz as isize).cast_unsigned()].get();
            }
        }
        let mut sum: i64 = 0;
        if count_x > 0 {
            let x_end = count_x.wrapping_add(x1);
            let mut x = x1;
            loop {
                if count_z > 0 {
                    let row = &rows[(shr(x, s) as isize).cast_unsigned()];
                    let mut z = z1;
                    loop {
                        sum = sum.wrapping_add(row[(shr(z, s) as isize).cast_unsigned()].get().to_sum());
                        z = z.wrapping_add(1);
                        if z >= z_end {
                            break;
                        }
                    }
                }
                x = x.wrapping_add(1);
                if x >= x_end {
                    break;
                }
            }
        }
        T::from_avg(divsd(sum.to_f64_lossy(), f64::from(count_z.wrapping_mul(count_x))))
    }

    /// SimGrid<T>`::SetTractSize(int)`: reads `SL::spCity` (null crashes the original; here it
    /// panics) and runs [`SimGrid::set_tract_size_on`], where the addresses are.
    fn set_tract_size(&self, tract_size: i32) {
        if self.st.get().tract_size == tract_size {
            return;
        }
        let city = ctx().city();
        self.set_tract_size_on(tract_size, &*city);
    }

    /// Returns the tract size in cells.
    fn get_tract_size(&self) -> i32 {
        self.st.get().tract_size
    }

    /// Returns the tract shift, which is floor(log2) of the tract size.
    fn get_tract_shift(&self) -> i32 {
        self.st.get().tract_shift
    }

    /// Returns the number of tracts along X.
    fn get_tract_count_x(&self) -> i32 {
        self.st.get().tract_count_x
    }

    /// Returns the number of tracts along Z.
    fn get_tract_count_z(&self) -> i32 {
        self.st.get().tract_count_z
    }

    /// Returns the width of one tract along X.
    fn get_tract_width_x(&self) -> f32 {
        self.st.get().tract_width_x
    }

    /// Returns the width of one tract along Z.
    fn get_tract_width_z(&self) -> f32 {
        self.st.get().tract_width_z
    }

    /// Returns the reciprocal of the tract width along X.
    fn get_one_over_tract_width_x(&self) -> f32 {
        self.st.get().one_over_tract_width_x
    }

    /// Returns the reciprocal of the tract width along Z.
    fn get_one_over_tract_width_z(&self) -> f32 {
        self.st.get().one_over_tract_width_z
    }

    /// Returns whether the tract coordinates lie inside the grid. Negative values count as outside, because the comparison is unsigned.
    fn tract_is_in_bounds(&self, tract_x: i32, tract_z: i32) -> bool {
        (self.st.get().tract_count_x.cast_unsigned()) > tract_x.cast_unsigned()
            && (self.st.get().tract_count_z.cast_unsigned()) > tract_z.cast_unsigned()
    }

    /// Converts a world position to tract coordinates by multiplying by the reciprocal tract width and truncating toward zero.
    fn position_to_tract(&self, x: f32, z: f32, out_x: &mut i32, out_z: &mut i32) {
        *out_x = cvtt_i32(f64::from(x * self.st.get().one_over_tract_width_x));
        *out_z = cvtt_i32(f64::from(z * self.st.get().one_over_tract_width_z));
    }

    /// Returns the world position of a tract's corner: the tract index times the tract width.
    fn tract_corner_to_position(&self, x: i32, z: i32, out_x: &mut f32, out_z: &mut f32) {
        *out_x = x.to_f32_lossy() * self.st.get().tract_width_x;
        *out_z = z.to_f32_lossy() * self.st.get().tract_width_z;
    }

    /// Returns the world position of a tract's centre: (tract index + 0.5) times the tract width.
    fn tract_center_to_position(&self, x: i32, z: i32, out_x: &mut f32, out_z: &mut f32) {
        *out_x = (x.to_f32_lossy() + 0.5) * self.st.get().tract_width_x;
        *out_z = (z.to_f32_lossy() + 0.5) * self.st.get().tract_width_z;
    }

    /// Returns the value of a tract by tract coordinates. There is no bounds check beyond `Vec` indexing.
    fn get_tract_value(&self, tract_x: i32, tract_z: i32) -> T {
        self.rows()[(tract_x as isize).cast_unsigned()][(tract_z as isize).cast_unsigned()].get()
    }

    /// Average value over a rectangle of tracts. The tract values are summed in a 64-bit integer, then divided by the tract count and cast to `T`. The loops only run when the count is positive, using 64-bit indices against the sign-extended end.
    fn get_average_value_in_tract_rect(&self, start_x: i32, start_z: i32, count_x: i32, count_z: i32) -> T {
        let rows = self.rows();
        let mut sum: i64 = 0;
        if count_x > 0 {
            let x_end = i64::from(count_x.wrapping_add(start_x));
            let z_end = i64::from(count_z.wrapping_add(start_z));
            let mut x = i64::from(start_x);
            loop {
                if count_z > 0 {
                    let row = &rows[x.wrap::<usize>()];
                    let mut z = i64::from(start_z);
                    loop {
                        sum = sum.wrapping_add(row[z.wrap::<usize>()].get().to_sum());
                        z += 1;
                        if z >= z_end {
                            break;
                        }
                    }
                }
                x += 1;
                if x >= x_end {
                    break;
                }
            }
        }
        T::from_avg(divsd(sum.to_f64_lossy(), f64::from(count_z.wrapping_mul(count_x))))
    }

    fn get_grid_data(&self) -> Ref<'_, [Vec<Cell<T>>]> {
        self.rows()
    }

    fn assign_grid_data(&self, src: &dyn SimGridInterface<T>) {
        let rows = src.get_grid_data().to_vec();
        *self.rows_mut() = rows;
    }

    /// Sets one tract's value. There is no bounds check beyond `Vec` indexing.
    fn set_tract_value(&self, x: i32, z: i32, t: T) {
        self.rows()[(x as isize).cast_unsigned()][(z as isize).cast_unsigned()].set(t);
    }

    /// Sets every tract with x below the count along X and z below the count along Z to the given value.
    fn set_tract_values(&self, value: T) {
        let rows = self.rows();
        for row in &rows[..self.st.get().tract_count_x.max(0).wrap::<usize>()] {
            for cell in &row[..self.st.get().tract_count_z.max(0).wrap::<usize>()] {
                cell.set(value);
            }
        }
    }
}

/// Largest tract count per axis accepted when reading a grid; real cities use at most a few hundred.
const MAX_TRACT_COUNT: i32 = 1024;

/// Largest tract shift accepted when reading a grid (a tract spans at most 2^10 cells per side).
const MAX_TRACT_SHIFT: i32 = 10;

impl<T: SimGridValue> Serializable for SimGrid<T> {
    /// Serializes the grid. Writes version 1, then the flag as a single byte, the class ID and instance ID as `u32`, the size, shift and counts as `i32`, and the four widths as `f32`. Then every cell is written row by row with the element type's writer. Returns true without checking the stream for errors.
    fn write(&self, ostream: &dyn OStream) -> bool {
        let st = self.st.get();
        ostream.set_uint16(1);
        ostream.set_uint8(u8::from(st.initialized));
        ostream.set_uint32(st.clsid);
        ostream.set_uint32(st.instance_id);
        ostream.set_sint32(st.tract_size);
        ostream.set_sint32(st.tract_shift);
        ostream.set_sint32(st.tract_count_x);
        ostream.set_sint32(st.tract_count_z);
        ostream.set_float32(st.tract_width_x);
        ostream.set_float32(st.tract_width_z);
        ostream.set_float32(st.one_over_tract_width_x);
        ostream.set_float32(st.one_over_tract_width_z);
        let rows = self.rows();
        for row in &rows[..st.tract_count_x.max(0).wrap::<usize>()] {
            for cell in &row[..st.tract_count_z.max(0).wrap::<usize>()] {
                cell.get().write_to(ostream);
            }
        }
        true
    }

    /// Deserializes the grid. Returns false if the version is not 1. Otherwise reads the fields in the same order `write` uses, directly into the object, including the class ID. Rows are resized to the counts read, keeping existing cells and zero-filling new ones, and every cell is read in place. Returns true without checking the stream for errors. The version variable starts at 0 here.
    fn read(&self, istream: &dyn IStream) -> bool {
        let mut version = 0u16;
        istream.get_uint16(&mut version);
        if version != 1 {
            return false;
        }
        // Every header field is read into a local and checked first: a rejected header leaves the grid as it was.
        let mut b = 0u8;
        istream.get_uint8(&mut b);
        let (mut clsid, mut instance_id) = (self.st.get().clsid, self.st.get().instance_id);
        istream.get_uint32(&mut clsid);
        istream.get_uint32(&mut instance_id);
        let (mut size, mut shift, mut count_x, mut count_z) = (0i32, 0i32, 0i32, 0i32);
        istream.get_sint32(&mut size);
        istream.get_sint32(&mut shift);
        istream.get_sint32(&mut count_x);
        istream.get_sint32(&mut count_z);
        let mut widths = [0f32; 4];
        for w in &mut widths {
            istream.get_float32(w);
        }
        // A corrupt count (negative or absurdly large) must not drive the allocation below, and a shift outside
        // the real range would index outside the grid.
        if !(0..=MAX_TRACT_COUNT).contains(&count_x)
            || !(0..=MAX_TRACT_COUNT).contains(&count_z)
            || !(0..=MAX_TRACT_SHIFT).contains(&shift)
        {
            return false;
        }
        let st = SimGridState {
            initialized: b != 0,
            clsid,
            instance_id,
            tract_size: size,
            tract_shift: shift,
            tract_count_x: count_x,
            tract_count_z: count_z,
            tract_width_x: widths[0],
            tract_width_z: widths[1],
            one_over_tract_width_x: widths[2],
            one_over_tract_width_z: widths[3],
        };
        self.st.set(st);
        let mut rows = self.rows_mut();
        rows.resize_with((st.tract_count_x as isize).cast_unsigned(), Vec::new);
        let count_z = st.tract_count_z;
        for row in &mut rows[..st.tract_count_x.max(0).wrap::<usize>()] {
            row.resize((count_z as isize).cast_unsigned(), Cell::new(T::default()));
            for cell in &mut row[..count_z.max(0).wrap::<usize>()] {
                T::read_from(istream, cell.get_mut());
            }
        }
        true
    }

    /// Returns the class ID stored at construction.
    fn get_gzclsid(&self) -> u32 {
        self.st.get().clsid
    }
}

impl<T: SimGridValue> Object for SimGrid<T> {
    // Handles the interface lookup. The grid interface and `IUnknown` return the object itself, and the serializable interface returns the serializable view at offset 8. Each successful query increments the reference count and returns true.
    framework::interfaces! { SimGrid<T> {
        dyn SimGridInterface<T>,
        dyn Serializable,
        dyn Object,
    } }
    // Increments the reference count and returns it.
    // `Release` decrements the count and returns it while the count is at least 2, using a signed comparison. Otherwise it shuts the grid down and returns 0. Memory is owned by the `Rc` here, so only the shutdown is kept.
    framework::count_op!(ref_count signed => |o| SimGridInterface::shutdown(o));
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod tests_corrupt_header {
    use super::*;

    /// Serialized version 1 header: the counts and shift are given, the rest is fixed. No cells follow.
    fn header(shift: i32, count_x: i32, count_z: i32) -> Vec<u8> {
        let mut b = 1u16.to_le_bytes().to_vec();
        b.push(1);
        b.extend_from_slice(&[0; 8]);
        for v in [16i32, shift, count_x, count_z] {
            b.extend_from_slice(&v.to_le_bytes());
        }
        for _ in 0..4 {
            b.extend_from_slice(&1.0f32.to_le_bytes());
        }
        b
    }

    /// A rejected header (huge count or out-of-range shift) leaves the existing grid dimensions intact.
    #[test]
    fn rejected_header_keeps_existing_grid_dimensions() {
        let g = SimGrid::<u8>::new();
        let seg = av_testkit::ram::RamSegment::new();
        seg.set_record(1, 2, 3, header(4, 3, 5));
        assert!(seg.read(&*g, 1, 2, 3));
        assert_eq!(
            {
                let s = g.st.get();
                (s.tract_count_x, s.tract_count_z, s.tract_shift)
            },
            (3, 5, 4)
        );
        for (shift, x, z) in [(4, 0x7fff_ffff, 5), (4, 3, -1), (11, 3, 5), (-1, 3, 5)] {
            seg.set_record(1, 2, 3, header(shift, x, z));
            assert!(!seg.read(&*g, 1, 2, 3), "shift {shift} counts {x}x{z}");
            assert_eq!(
                {
                    let s = g.st.get();
                    (s.tract_count_x, s.tract_count_z, s.tract_shift)
                },
                (3, 5, 4)
            );
            assert_eq!(g.rows().len(), 3);
        }
    }
}
