//! AdviceSubject: port of the original game module (sheet R3-O0-02).

use av_api::prelude::ctx;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

use av_api::*;
use framework::cast::*;

/// Serialization class ID for this subject type.
pub const CLSID_ADVICE_SUBJECT: u32 = 0x6a26_d049;
/// Serialization version 4: Write stores it as a u16, and Read rejects any other version.
pub const ADVICE_SUBJECT_VERSION: u16 = 4;

/// `COM()->GetClassObject(0x6a26d049, 0x6a26d050, &p)`: the new AdviceSubject every
/// advisor makes for its events and Lua locals. The callers do not test the result (a null
/// COM or an unknown class crashes the original).
pub fn gzcom_new_advice_subject() -> Rc<dyn AdviceSubjectInterface> {
    ctx()
        .create::<dyn AdviceSubjectInterface>(CLSID_ADVICE_SUBJECT)
        .expect("GetClassObject(0x6a26d049, 0x6a26d050): the original does not test it")
}

/// Subject record implementing the base object, serializable and advice-subject interfaces.
pub struct AdviceSubject {
    // No reference count is stored in this struct; shared ownership is handled by `Rc`, which frees the subject when the last handle is dropped.
    pub has_location: Cell<bool>,
    pub location_x: Cell<f32>,
    pub location_z: Cell<f32>,
    pub data1: Cell<u32>,
    pub data2: Cell<u32>,
    /// The object this subject refers to, held as an owned, shared reference that may be empty.
    pub object_a: RefCell<Option<Rc<dyn Object>>>,
}

impl AdviceSubject {
    /// Constructs an empty subject: no location, data1 and data2 set to 0, and no object.
    pub fn new() -> Rc<Self> {
        Rc::new(Self {
            has_location: Cell::new(false),
            location_x: Cell::new(0.0),
            location_z: Cell::new(0.0),
            data1: Cell::new(0),
            data2: Cell::new(0),
            object_a: RefCell::new(None),
        })
    }

    /// With a location set, clamps x and z to at least 0 and at most the city's cell count in each axis. Bounds are compared in cell units, not meters. NaN values are left untouched.
    pub fn validate_location(&self) {
        if !self.has_location.get() {
            return;
        }
        // The original dereferences SL::spCity without a check.
        let city = ctx().city();
        let cx = city.cell_count_x();
        let cz = city.cell_count_z();
        self.clamp_location(cx, cz);
    }

    /// Clamps the x and z location to the city's cell bounds, as a separate step.
    pub fn clamp_location(&self, cx: i32, cz: i32) {
        let mut x = self.location_x.get();
        if 0.0f32 > x {
            self.location_x.set(0.0);
            x = 0.0;
        }
        let fx = cx.to_f32_lossy();
        let mut z = self.location_z.get();
        if 0.0f32 > z {
            self.location_z.set(0.0);
            z = 0.0;
        }
        let fz = cz.to_f32_lossy();
        if x > fx {
            self.location_x.set(fx);
        }
        if z > fz {
            self.location_z.set(fz);
        }
    }
}

/// Clears the held object reference before the subject is dropped.
impl Drop for AdviceSubject {
    fn drop(&mut self) {
        let o = self.object_a.borrow_mut().take();
        drop(o);
    }
}

impl Object for AdviceSubject {
    // Answers interface queries: the serializable and advice-subject interfaces return this object, and any other id is handled by the base object.
    // Takes an explicit `me` pointer for now; callers query through the `Rc`.
    framework::interfaces! { AdviceSubject {
        dyn Serializable,
        dyn AdviceSubjectInterface,
        dyn Object,
    } }
}

impl AdviceSubjectInterface for AdviceSubject {
    /// Sets the x and z location, marks a location as present, then validates it against the city bounds.
    fn set_location(&self, x: f32, z: f32) {
        self.location_x.set(x);
        self.location_z.set(z);
        self.has_location.set(true);
        self.validate_location();
    }
    /// Returns the x location, or 0 when no location is set.
    fn get_location_x(&self) -> f32 {
        if self.has_location.get() { self.location_x.get() } else { 0.0 }
    }
    /// Returns the z location, or 0 when no location is set.
    fn get_location_z(&self) -> f32 {
        if self.has_location.get() { self.location_z.get() } else { 0.0 }
    }
    /// Reports whether a location has been set.
    fn has_location(&self) -> bool {
        self.has_location.get()
    }
    /// Stores a new object reference, taking a reference on the new object and releasing the old one. Always returns true.
    fn set_object(&self, object_ref: Option<&Rc<dyn Object>>) -> bool {
        let old = self.object_a.replace(object_ref.cloned());
        drop(old);
        true
    }
    /// Returns the held object, if any.
    fn get_object_a(&self) -> Option<Rc<dyn Object>> {
        self.object_a.borrow().clone()
    }
    /// Returns the first data value.
    fn get_data1(&self) -> i32 {
        self.data1.get().cast_signed()
    }
    /// Sets the first data value.
    fn set_data1(&self, new_data1: u32) {
        self.data1.set(new_data1);
    }
    /// Returns the second data value.
    fn get_data2(&self) -> i32 {
        self.data2.get().cast_signed()
    }
    /// Sets the second data value.
    fn set_data2(&self, new_data2: u32) {
        self.data2.set(new_data2);
    }
    /// Creates a new subject copying this one's fields and returns it through `out`. The copy takes the location only if this subject has one, and copies the object, data1 and data2 values. The `out` parameter is always present here, so the call always produces a result.
    fn clone(&self) -> Option<Rc<dyn AdviceSubjectInterface>> {
        // the AddRefs and the Release are Unknown's (no side effect): the `Rc`s
        let n = AdviceSubject::new();
        let i: Rc<dyn AdviceSubjectInterface> = n.clone();
        if AdviceSubjectInterface::has_location(self) {
            let x = self.get_location_x();
            let z = self.get_location_z();
            i.set_location(x, z);
        }
        i.set_object(self.get_object_a().as_ref());
        i.set_data1(self.get_data1().cast_unsigned());
        i.set_data2(self.get_data2().cast_unsigned());
        Some(i)
    }
}

impl Serializable for AdviceSubject {
    /// Writes the version (4) as a u16, a has-location byte, the x and z floats when a location is set, then data1 and data2 as u32, then the object through the serialization helper. Returns true only if the stream has no error.
    fn write(&self, stream: &dyn OStream) -> bool {
        stream.set_uint16(ADVICE_SUBJECT_VERSION);
        let has = self.has_location.get();
        stream.set_sint8(i8::from(has));
        if has {
            stream.set_float32(self.location_x.get());
            stream.set_float32(self.location_z.get());
        }
        stream.set_uint32(self.data1.get());
        stream.set_uint32(self.data2.get());
        let obj = self.object_a.borrow().clone();
        ::av_lib::load_save::write_serializable_rc(stream, obj.as_ref());
        !stream.get_error()
    }
    /// Rejects any version other than 4 and returns false. Otherwise reads the has-location byte (nonzero means set), x and z when set, data1 and data2, then replaces the held object reference through the serialization helper. Returns true only if the stream has no error.
    fn read(&self, stream: &dyn IStream) -> bool {
        let mut version = 0u16;
        stream.get_uint16(&mut version);
        if version != ADVICE_SUBJECT_VERSION {
            return false;
        }
        let mut b = 0i8;
        stream.get_sint8(&mut b);
        self.has_location.set(b != 0);
        if b != 0 {
            let mut x = self.location_x.get();
            stream.get_float32(&mut x);
            self.location_x.set(x);
            let mut z = self.location_z.get();
            stream.get_float32(&mut z);
            self.location_z.set(z);
        }
        let mut d = self.data1.get();
        stream.get_uint32(&mut d);
        self.data1.set(d);
        let mut d = self.data2.get();
        stream.get_uint32(&mut d);
        self.data2.set(d);
        let old = self.object_a.borrow_mut().take();
        drop(old);
        let obj = ::av_lib::load_save::read_serializable_as(stream, 1, false).ok().flatten();
        *self.object_a.borrow_mut() = obj;
        !stream.get_error()
    }
    framework::gzclsid! {
        /// Returns the serialization class ID.
        return CLSID_ADVICE_SUBJECT
    }
}
