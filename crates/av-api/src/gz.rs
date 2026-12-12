//! Framework and engine types the game's interfaces take, under one name each.
//! Re-exports where the port already has the type; traits from the binary's vtables
//! (tools/sc4skel.py --rust-iface, returns from tools/sc4ret.py) where it does not yet.
//! Conventions: docs/reference/av-iface.md.

use std::ffi::{c_char, c_void};
use std::rc::Rc;

pub use framework::cmdline::CmdLine;
pub use framework::random::RandomSuper;
pub use framework::time::Time;
pub use framework::{EngineString, Message2, MessageTarget2Interface, Object};

pub use av_win::Message;
pub use av_win::WinInterface;
pub use av_win::key_accelerator::WinKeyAcceleratorInterface;
/// VariantInterface lives in `framework::variant`, next to its implementer; same name here.
#[cfg(feature = "fakes")]
pub use framework::variant::FakeVariantInterface;
pub use framework::variant::{IID_IGZ_VARIANT, VariantInterface};
/// BufferInterface: the graphic crate's trait is the COM interface itself (`Object`, slots 5..41 of
/// PixelBuffer), and `GraphicSystem2Interface` hands those out. `av_win::draw::BufferInterface` is `Window`'s own
/// narrower mirror, bound to this one by av_win's adapters: the game's interfaces take this one.
pub use graphic::buffer::BufferInterface;
pub use graphic::simgl::driver::GDriverInterface;
pub use graphic::simgl::graphic_system::GraphicSystem2Interface;
pub use lua50_sys::lua_State;
/// PersistDBSerialRecord lives in the persist crate, next to the record it narrows; same name here.
#[cfg(feature = "fakes")]
pub use persist::iface::FakePersistDBSerialRecord;
pub use persist::iface::{IID_IGZ_PERSIST_DB_SERIAL_RECORD, PersistDBSerialRecord};
pub use sound::interfaces::SndRegisterSet;

/// The `Persist` interfaces live in the persist crate; same names here.
pub use persist::iface::{
    IID_IGZ_PERSIST_CACHE_STRATEGY, IID_IGZ_PERSIST_DB_SEGMENT, IID_IGZ_PERSIST_RESOURCE,
    IID_IGZ_PERSIST_RESOURCE_FACTORY, IID_IGZ_PERSIST_RESOURCE_KEY_FILTER, IID_IGZ_PERSIST_RESOURCE_KEY_LIST,
    IID_IGZ_PERSIST_RESOURCE_MANAGER, PersistCacheStrategy, PersistDBRecord, PersistDBSegment, PersistResourceFactory,
    PersistResourceInterface, PersistResourceKey, PersistResourceKeyFilter, PersistResourceKeyList,
    PersistResourceKeyListInterface, PersistResourceManagerInterface, SERVICE_IGZ_PERSIST_RESOURCE_MANAGER,
};

/// Rectangle of four `i32` fields: left, top, right, and bottom.
/// Window centering takes the width as right - left and the height as bottom - top. The layout matches [`framework::math::Rect`], and a test checks the offsets.
pub type IntRect = framework::math::Rect;
/// Point of two `i32` values: x at +0 and y at +4 (8 bytes).
/// The layout matches [`av_win::types::Point`], and a test checks it.
pub type IntPoint = av_win::types::Point;

/// UnknownEnumerator (R0: placeholder; the callback of `UnknownListInterface::EnumElements`)
#[av_derive::fakeable]
pub trait UnknownEnumerator: Object {
    /// Callback invoked as `(element, context, extra)`. Its return value is not used by the enumerators.
    fn enumerate(&self, element: Option<&Rc<dyn Object>>, context: Option<&Rc<dyn Object>>, extra: u32) -> bool;
}

/// Cursor interface. Its methods are the vtable slots listed below.
/// Interface ID 0x834c471e (-2092153058).
pub const IID_IGZ_CURSOR: u32 = 0x834c471e;
/// Port implementer: Cursor (not in the port yet).
#[av_derive::fakeable]
pub trait CursorInterface: Object {
    // The first three methods are the `Object` methods (the interface lookup and the reference
    // count).
    // The fourth and fifth methods are both destructor entries, mapped to Drop.
    // This method initializes the cursor and returns a bool.
    fn init(&self) -> bool;
    /// This method shuts the cursor down and returns a bool.
    fn shutdown(&self) -> bool;
    /// This method sets the cursor from the given flag. Return type not yet determined.
    fn set_cursor(&self, cursor: bool);
    /// This method shows or hides the cursor according to the flag. The return value comes from a tail call and is not yet typed.
    fn show_cursor(&self, show: bool) -> u64;
    /// This method writes the cursor hot spot coordinates into the two out-parameters and returns a u32.
    fn get_cursor_hot_spot(&self, out_x: &mut i32, out_y: &mut i32) -> u32;
    /// This method sets the cursor hot spot to (x, y).
    fn set_cursor_hot_spot(&self, x: i32, y: i32);
    /// This method loads a cursor from the given string and returns a u32.
    fn load_cursor_a(&self, string: &EngineString) -> u32;
    /// This method sets the cursor handle from the given raw pointer.
    fn set_cursor_handle(&self, handle: *mut c_void);
    /// This method sets the cursor's buffer. Return type not yet determined.
    fn set_cursor_buffer(&self, buffer: Option<&Rc<dyn BufferInterface>>);
    /// This method reports whether the system supports cursors.
    fn system_has_cursor_support(&self) -> bool;
    /// This method returns the cursor's buffer, if one is set.
    fn get_cursor_buffer(&self) -> Option<Rc<dyn BufferInterface>>;
    /// This method reports whether a cursor has been loaded.
    fn is_loaded(&self) -> bool;
}
framework::interface_id!(dyn CursorInterface = IID_IGZ_CURSOR);

/// DateInterface (IID 0x43378255) and its implementer SharedDate live in `framework::date`, next to JulianDate;
/// re-exported here under the names the game crates use.
pub use framework::date::{DateInterface, IID_IGZ_DATE, SharedDate};

/// Input stream interface. Its methods are the vtable slots listed below.
/// Interface ID 0x051b11bd (85660093).
pub const IID_IGZI_STREAM: u32 = 0x051b11bd;
/// Port implementer: `framework::stream::IStream` (and the game's DBSegmentIStream, whose slots 21.. are DBSegmentIStreamInterface's).
#[av_derive::fakeable]
pub trait IStream: Object {
    // The first three methods are the `Object` methods.
    // This method skips the given amount and returns a bool. The return value comes from a tail call.
    fn skip(&self, value: u32) -> bool;
    /// This method reads an `i8` into the out-parameter and returns a bool.
    fn get_sint8(&self, out_sint8: &mut i8) -> bool;
    /// This method reads a `u8` into the out-parameter and returns a bool.
    fn get_uint8(&self, out_uint8: &mut u8) -> bool;
    /// This method reads an `i16` into the out-parameter and returns a bool.
    fn get_sint16(&self, out_sint16: &mut i16) -> bool;
    /// This method reads a `u16` into the out-parameter and returns a bool.
    fn get_uint16(&self, out_uint16: &mut u16) -> bool;
    /// This method reads an `i32` into the out-parameter and returns a bool.
    fn get_sint32(&self, out_sint32: &mut i32) -> bool;
    /// This method reads a `u32` into the out-parameter and returns a bool.
    fn get_uint32(&self, out_uint32: &mut u32) -> bool;
    /// This method reads an `i64` into the out-parameter and returns a bool.
    fn get_sint64(&self, out_sint64: &mut i64) -> bool;
    /// This method reads a `u64` into the out-parameter and returns a bool.
    fn get_uint64(&self, out_uint64: &mut u64) -> bool;
    /// This method reads an `f32` into the out-parameter and returns a bool.
    fn get_float32(&self, out_float32: &mut f32) -> bool;
    /// This method reads an `f64` into the out-parameter and returns a bool.
    fn get_float64(&self, out_float64: &mut f64) -> bool;
    /// Reads a char string into `out`, at most `out.len()` bytes, and returns a u32.
    /// The return value comes from a tail call.
    fn get_rz_char_str(&self, out: &mut [u8]) -> u32;
    /// This method reads a string into the given `EngineString` and returns a bool.
    fn get_gz_str(&self, out_string: &mut EngineString) -> bool;
    /// This method reads a serializable object through the given `Serializable` and returns a bool.
    fn get_gz_serializable(&self, serializable: &dyn Serializable) -> bool;
    /// Reads `out.len()` raw bytes into `out`; false on a stream error.
    fn get_void(&self, out: &mut [u8]) -> bool;
    /// This method returns a bool reporting the stream's error state.
    fn get_error(&self) -> bool;
    /// This method sets the stream's user-data variant. Return type not yet determined.
    fn set_user_data(&self, variant: Option<&Rc<dyn VariantInterface>>);
    /// This method returns the stream's user-data variant, if one is set.
    fn get_user_data(&self) -> Option<Rc<dyn VariantInterface>>;
    /// The stream's DBSegmentIStreamInterface (the interface lookup 0x4999a8f5, an embedded subobject
    /// of the stream) for a caller that holds only the `&dyn` stream and so cannot ask its `Rc`
    /// (docs/ARCHITECTURE.md "COM in the port", Interface access 3: a typed accessor on the
    /// interface trait). The returned `Rc` is the original's interface lookup reference.
    ///
    /// The default is a stream that does not answer DBSegmentIStreamInterface; a stream class that does
    /// overrides this with its self handle (`me`, an interface method that hands out `this` from
    /// `&self`).
    fn as_db_segment_i_stream(&self) -> Option<Rc<dyn crate::DBSegmentIStreamInterface>> {
        None
    }
}
framework::interface_id!(dyn IStream = IID_IGZI_STREAM);

/// Output stream interface. Its methods are the vtable slots listed below.
/// Interface ID 0xc51b11cb (-988081717).
pub const IID_IGZO_STREAM: u32 = 0xc51b11cb;
/// Port implementer: `framework::stream::OStream` (and the game's DBSegmentOStream, whose slots 21.. are DBSegmentOStreamInterface's).
#[av_derive::fakeable]
pub trait OStream: Object {
    // The first three methods are the `Object` methods.
    // This method flushes the stream.
    fn flush(&self);
    /// This method writes an `i8` value and returns a bool.
    fn set_sint8(&self, sint8: i8) -> bool;
    /// This method writes a `u8` value and returns a bool.
    fn set_uint8(&self, uint8: u8) -> bool;
    /// This method writes an `i16` value and returns a bool.
    fn set_sint16(&self, sint16: i16) -> bool;
    /// Writes a `u16` to the segment output stream, returning a `bool`.
    fn set_uint16(&self, uint16: u16) -> bool;
    /// Writes an `i32` to the segment output stream, returning a `bool`.
    fn set_sint32(&self, sint32: i32) -> bool;
    /// Writes a `u32` to the segment output stream, returning a `bool`.
    fn set_uint32(&self, uint32: u32) -> bool;
    /// Writes an `i64` to the segment output stream, returning a `bool`.
    fn set_sint64(&self, sint64: i64) -> bool;
    /// Writes a `u64` to the segment output stream, returning a `bool`.
    fn set_uint64(&self, uint64: u64) -> bool;
    /// Writes an `f32` to the segment output stream, returning a `bool`.
    fn set_float32(&self, float32: f32) -> bool;
    /// Writes an `f64` to the segment output stream, returning a `bool`.
    fn set_float64(&self, float64: f64) -> bool;
    /// Writes a C string to the segment output stream. The `u32` result is passed through from the underlying call.
    fn set_rz_char_str(&self, value: &std::ffi::CStr) -> u32;
    /// Writes a string to the segment output stream, returning a `bool`.
    fn set_gz_str(&self, string: &EngineString) -> bool;
    /// Writes a serializable object to the segment output stream, returning a `bool`.
    fn set_gz_serializable(&self, serializable: &dyn Serializable) -> bool;
    /// Writes the raw bytes of `value` to the stream; false on a stream error.
    fn set_void(&self, value: &[u8]) -> bool;
    /// Returns a `bool` reporting the stream's error state.
    fn get_error(&self) -> bool;
    /// Attaches an optional variant as the stream's user data.
    fn set_user_data(&self, variant: Option<&Rc<dyn VariantInterface>>);
    /// Returns the stream's attached user data as an optional reference-counted variant.
    fn get_user_data(&self) -> Option<Rc<dyn VariantInterface>>;
    /// The stream's DBSegmentOStreamInterface (the interface lookup 0x6999a8fb, an embedded subobject
    /// of the stream):
    /// see [`IStream::as_db_segment_i_stream`].
    fn as_db_segment_o_stream(&self) -> Option<Rc<dyn crate::DBSegmentOStreamInterface>> {
        None
    }
}
framework::interface_id!(dyn OStream = IID_IGZO_STREAM);

/// Vtable slots of the `Serializable` interface, limited to its six slots; the first three are inherited from Object.
pub const IID_IGZ_SERIALIZABLE: u32 = 0xe4fda3d4;
/// Port implementer: every game class that saves itself.
#[av_derive::fakeable]
pub trait Serializable: Object {
    fn write(&self, ostream: &dyn OStream) -> bool;
    fn read(&self, istream: &dyn IStream) -> bool;
    fn get_gzclsid(&self) -> u32;
}
framework::interface_id!(dyn Serializable = IID_IGZ_SERIALIZABLE);

/// Vtable slots of the `UnknownListInterface` interface.
pub const IID_IGZ_UNKNOWN_LIST: u32 = 0x0000012e;
/// Port implementer: `av_iface::rz_unknown_list::UnknownList`.
#[av_derive::fakeable]
pub trait UnknownListInterface: Object {
    fn size(&self) -> u32;
    fn get_element(&self, index: u32, iid: u32) -> Option<Rc<dyn Object>>;
    fn enum_elements(
        &self,
        unknown_enumerator: &dyn UnknownEnumerator,
        element: Option<&Rc<dyn Object>>,
        extra: u32,
    ) -> bool;
    fn push_front(&self, element: Option<&Rc<dyn Object>>) -> bool;
    fn push_front_2(&self, unknown_list: &dyn UnknownListInterface) -> bool;
    fn push_back(&self, element: Option<&Rc<dyn Object>>) -> bool;
    fn push_back_2(&self, unknown_list: &dyn UnknownListInterface) -> bool;
    fn peek_front(&self, iid: u32) -> Option<Rc<dyn Object>>;
    fn peek_back(&self, iid: u32) -> Option<Rc<dyn Object>>;
    fn pop_front(&self, iid: u32) -> Option<Rc<dyn Object>>;
    fn pop_back(&self, iid: u32) -> Option<Rc<dyn Object>>;
    /// Clears the list.
    fn clear(&self) -> bool;
    /// Clears the list, then pushes `unknown_list` onto the front. The push always returns `true`, so this always returns `true`.
    fn copy_from(&self, unknown_list: &dyn UnknownListInterface) -> bool;
    fn create_clone(&self) -> Rc<dyn UnknownListInterface>;
    fn const_enum_elements(
        &self,
        unknown_enumerator: &dyn UnknownEnumerator,
        element: Option<&Rc<dyn Object>>,
        extra: u32,
    ) -> bool;
    // UnknownList::~UnknownList(): Drop
    // UnknownList::~UnknownList(): Drop
}
framework::interface_id!(dyn UnknownListInterface = IID_IGZ_UNKNOWN_LIST);

/// Interface ID: `0x4b8c39e4` (1267481060).
pub const IID_IGZ_COMMAND_PARAMETER_SET: u32 = 0x4b8c39e4;
/// Port implementer: `framework::command::CommandParameterSet`.
#[av_derive::fakeable]
pub trait CommandParameterSetInterface: Object {
    fn get_parameter_count(&self) -> u32;
    fn set_parameter_count(&self, parameter_count: u32) -> u64;
    fn index(&self, id: u32) -> Option<Rc<dyn VariantInterface>>;
    fn get_parameter(&self, id: u32) -> Option<Rc<dyn VariantInterface>>;
    fn set_parameter(&self, id: u32, variant: &dyn VariantInterface) -> Option<Rc<dyn VariantInterface>>;
    fn append_parameter(&self, variant: &dyn VariantInterface) -> u64;
    fn remove_parameter(&self, id: u32) -> bool;
    fn set_status_parameter_value(&self, status_parameter_value: i32) -> u32;
    fn compare_parameter_string(&self, id: u32, value: *const c_char, case_sensitive: bool) -> u32;
    fn validate_parameter(&self, id: u32, kind: u32) -> bool;
    fn get_first_parameter_id(&self) -> u32;
    fn get_next_parameter_id(&self, id: u32) -> u32;
    // CommandParameterSet::~CommandParameterSet(): Drop
    // CommandParameterSet::~CommandParameterSet(): Drop
}
framework::interface_id!(dyn CommandParameterSetInterface = IID_IGZ_COMMAND_PARAMETER_SET);

/// Interface view of the image factory, covering all 19 of its methods.
/// The methods the `MySim` pool's import path calls are typed; the remaining methods are left raw.
/// Interface ID 0x02ffbb60 (50314080) is used when querying for this interface.
pub const IID_IGZ_GIMEX_FACTORY: u32 = 0x02ffbb60;
/// Class ID of the image factory, used together with the interface ID 0x02ffbb60 to fetch its class object.
pub const CLSID_GZ_GIMEX_FACTORY: u32 = 0xa2ffb5d3;
/// Port implementer: GimexFactory (`av_image::factory::GimexFactory` has the logic, no COM yet).
#[av_derive::fakeable]
pub trait GimexFactoryInterface: Object {
    // Loads from a file into a buffer; its return type is unconfirmed and guessed to be `int`.
    fn load_from_file(&self, file_path: *mut c_void, dest: *mut c_void, color_type: i32) -> i32;
    /// Creates the buffer and loads the image into it. Returns a bool.
    fn load_from_file_2(
        &self,
        path: &EngineString,
        buffer: &mut Option<Rc<dyn BufferInterface>>,
        color_type: i32,
    ) -> bool;
    /// Saves the buffer to a file using the given rectangle and quality. Returns a u32.
    fn save_to_file(&self, path: &EngineString, buffer: &dyn BufferInterface, rect: &IntRect, quality: u32) -> u32;
    /// Saves the buffer to a file with the given quality. Typed as returning bool; callers only read the low byte of the result.
    fn save_to_file_2(&self, path: &EngineString, buffer: &dyn BufferInterface, quality: u32) -> bool;
    /// Loads into a buffer from an open file object rather than a path; return type unconfirmed, guessed to be `int`.
    fn load_from_file_3(&self, open_file: *mut c_void, hint: u32, dest: *mut c_void, color_type: i32) -> i32;
    /// Creates a buffer from an open file object; return type guessed to be `bool`.
    fn create_from_file(&self, open_file: *mut c_void, hint: u32, out_buffer: *mut c_void, color_type: i32) -> bool;
    /// Loads into a buffer from a resource key; return type guessed to be `int`.
    fn load_from_resource(&self, resource_key: *mut c_void, hint: u32, dest: *mut c_void, color_type: i32) -> i32;
    /// Creates a buffer from a resource key; return type guessed to be `int`.
    fn create_from_resource(&self, resource_key: *mut c_void, hint: u32, dest: *mut c_void, color_type: i32) -> i32;
    /// Loads state from a serial record. The return type is unverified.
    fn load_from_serial_record(&self, persist_rec: *mut c_void, hint: u32, dest: *mut c_void, color_type: i32) -> i32;
    /// Creates a new object from a serial record. The return type is unverified.
    fn create_from_serial_record(
        &self,
        persist_rec: *mut c_void,
        hint: u32,
        out_buffer: *mut c_void,
        color_type: i32,
    ) -> bool;
    /// Saves to a file, taking a rectangle argument. The return type is unverified.
    fn save_to_file_3(
        &self,
        open_file: *mut c_void,
        flags: u32,
        src_buffer: *mut c_void,
        rect: *mut c_void,
        options: u32,
    ) -> i32;
    /// Saves to a file without a rectangle argument. The return type is unverified.
    fn save_to_file_4(&self, open_file: *mut c_void, flags: u32, src_buffer: *mut c_void, options: u32) -> i32;
    /// Saves to a persist resource, taking a rectangle argument. The return type is unverified.
    fn save_to_resource(
        &self,
        resource_key: *mut c_void,
        persist_segment: *mut c_void,
        flags: u32,
        src_buffer: *mut c_void,
        rect: *mut c_void,
        options: u32,
    ) -> i32;
    /// Saves to a persist resource without a rectangle argument. The return type is unverified.
    fn save_to_resource_2(
        &self,
        resource_key: *mut c_void,
        persist_segment: *mut c_void,
        flags: u32,
        src_buffer: *mut c_void,
        options: u32,
    ) -> u64;
    /// Saves to a serial record, taking a rectangle argument. The return type is unverified.
    fn save_to_serial_record(
        &self,
        out_record: *mut c_void,
        record_size: u32,
        out_buffer: *mut c_void,
        rect: *mut c_void,
        buffer_flags: u32,
    ) -> i32;
    /// Saves to a serial record without a rectangle argument. The return type is unverified.
    fn save_to_serial_record_2(
        &self,
        out_record: *mut c_void,
        record_size: u32,
        out_buffer: *mut c_void,
        buffer_flags: u32,
    ) -> u64;
}
framework::interface_id!(dyn GimexFactoryInterface = IID_IGZ_GIMEX_FACTORY);

/// Interface ID of the `WinKnobInterface` knob interface.
pub const IID_IGZ_WIN_KNOB: u32 = 0x0bcb_f1df;

/// Methods of the knob implementation used by callers: setting the knob image, the frame count,
/// the minimum value, the maximum value, and the current value.
pub trait WinKnobInterface {
    fn set_knob_image(&self, image: Option<Rc<dyn BufferInterface>>);
    fn set_frame_count(&self, count: u32);
    fn set_min_value(&self, value: f32);
    fn set_max_value(&self, value: f32);
    fn set_value(&self, value: f32);
}
framework::interface_id!(dyn WinKnobInterface = IID_IGZ_WIN_KNOB);
