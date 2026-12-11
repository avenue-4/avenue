//! COM director for the `SCLua` module. It registers four CLSIDs, each served by a generic class factory, and its `on_start` and `get_director_id` return constants. The base director behaviour comes from [`COMDllDirector`].
//! The factories here do not yet construct COM objects. The classes they would create (the Lua 5 command generator, the Lua 5 thread and `SCLua`) have no `Object` implementation in Rust yet, so the registered getters return false, the same as for an unregistered CLSID, and callers take their fallback path.

use framework::Object;
use framework::class_registry::COMDllDirector;
use framework::class_registry::ClsId;
use script::ids::{CLSID_GZLUA5_COMMAND_GENERATOR, CLSID_GZLUA5_THREAD, CLSID_SCLUA, CLSID_SCLUA_ALT};

/// The director ID is `0xca10_7f8b`, which is `-904888437` as a signed 32-bit value.
pub const DIRECTOR_ID: u32 = 0xca10_7f8b;

/// The four CLSIDs registered by the constructor, in registration order.
pub const REGISTERED_CLSIDS: [ClsId; 4] =
    [CLSID_GZLUA5_COMMAND_GENERATOR, CLSID_GZLUA5_THREAD, CLSID_SCLUA, CLSID_SCLUA_ALT];

/// Stand-in for `COMDllGenericClassFactoryT<T>::CreateInstance(iid, out)`
/// (see the module note): no COM object to hand out yet, so it answers false.
// The factory table fixes this signature: the outer `Option` is the creation result.
#[allow(clippy::option_option)]
fn class_not_creatable(_iid: u32) -> Option<Option<Box<dyn Object>>> {
    None
}

/// `COMDllGenericClassFactoryT<cSCLua>::CreateInstance(unsigned iid, void **out)`: `new
/// cSCLua`, the interface lookup (iid, out) (which `AddRefs` on a hit); a miss gets `AddRef` + Release
/// (the delete) and false. The object goes out in [`LuaCom`] (the `Rc` behind COM's box).
// The factory table fixes this signature: the outer `Option` is the creation result.
#[allow(clippy::option_option)]
fn create_sclua(iid: u32) -> Option<Option<Box<dyn Object>>> {
    let o = crate::lua::Lua::new();
    o.set_env(std::rc::Rc::new(GameSCLuaEnv));
    // The interface lookup with the AddRef of its hit.
    if o.clone().by_id(iid).is_some() {
        framework::refcount::add_ref(&*o); // Adds a reference to the object obtained from the class-object lookup.
        Some(Some(Box::new(LuaCom(o))))
    } else {
        framework::refcount::add_ref(&*o); // Adds a reference to the object obtained from the class-object lookup.
        framework::refcount::release(&*o); // Releases the reference taken on the class object.
        None
    }
}

/// The game's services for a cSCLua that COM creates: the GDR through
/// `GetFramework()->GetSystemService(0xebe0e860, 0xe898ed03)` (av_iface lookup),
/// `new CommandParameterSet` (`av_lib::gz_command`) and `VariantValue()` (`av_lib::property`).
struct GameSCLuaEnv;

impl crate::lua::LuaEnv for GameSCLuaEnv {
    fn game_data_registry(&self) -> Option<std::rc::Rc<dyn av_iface::GameDataRegistryInterface>> {
        av_iface::services::ctx().try_game_data_registry()
    }
    fn new_command_parameter_set(&self) -> std::rc::Rc<dyn av_iface::CommandParameterSetInterface> {
        av_lib::command::CommandParameterSet::new()
    }
    fn new_variant(&self) -> std::rc::Rc<dyn av_iface::VariantInterface> {
        av_lib::property::VariantCom::new().into_rc()
    }
}

/// The cSCLua class object as COM hands it out: the `Object` slots of the `Rc`'s object.
pub struct LuaCom(pub std::rc::Rc<crate::lua::Lua>);

impl Object for LuaCom {
    // The box is the boundary of COM's `Box<dyn Object>` getter: the interface lookup through
    // the object's `Rc`, the count is cSCLua's (observable: Lua5's AddRef/Release).
    fn by_id(self: std::rc::Rc<Self>, iid: u32) -> Option<framework::DynObj> {
        std::rc::Rc::clone(&self.0).by_id(iid)
    }
    fn sync_role(self: std::rc::Rc<Self>, handle: *const (), want: std::any::TypeId) -> bool {
        std::rc::Rc::clone(&self.0).sync_role(handle, want)
    }
    // AddRef / Release / RefCount kept as written: they do more than count (a forward
    // to a base, a last-release action, a fake that logs the call)
    fn count_op(&self, op: framework::refcount::Op) -> u32 {
        match op {
            framework::refcount::Op::AddRef => framework::refcount::add_ref(&*self.0),
            framework::refcount::Op::Release => framework::refcount::release(&*self.0),
            framework::refcount::Op::Get => framework::refcount::get(&*self.0),
        }
    }
}

/// cSCLuaCOMDirector: sizeof 0x90, a COMDllDirector with nothing of its own.
pub struct LuaCOMDirector {
    /// The COM DLL director base, `COMDllDirector`.
    pub base: COMDllDirector,
}

impl LuaCOMDirector {
    /// Builds the base director, then registers each CLSID in [`REGISTERED_CLSIDS`] with its generic factory, in that order.
    pub fn new() -> Self {
        let mut base = COMDllDirector::new();
        for clsid in REGISTERED_CLSIDS {
            // cSCLua (CLSID_SCLUA and CLSID_SCLUA_ALT) is ported; the two Lua5 classes are not.
            let f: framework::class_registry::ClassObjectGetter =
                if clsid == CLSID_SCLUA || clsid == CLSID_SCLUA_ALT { create_sclua } else { class_not_creatable };
            base.add_class_getter(clsid, f);
        }
        Self { base }
    }

    /// Startup hook. Always reports success (`true`).
    pub fn on_start(&mut self) -> bool {
        true
    }

    /// Returns the director ID constant [`DIRECTOR_ID`].
    pub fn get_director_id(&self) -> u32 {
        DIRECTOR_ID
    }
}

impl Default for LuaCOMDirector {
    fn default() -> Self {
        Self::new()
    }
}

/// Nothing to clean up here. The base director's teardown runs when the `base` field is dropped.
impl Drop for LuaCOMDirector {
    fn drop(&mut self) {}
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn constants_match_the_binary() {
        // Decimal values of the four CLSIDs registered by the constructor, in registration order.
        assert_eq!(REGISTERED_CLSIDS, [735133620u32, 724046071, 1260917162, (-367999838i32).cast_unsigned()]);
        // `DIRECTOR_ID` must equal -904888437 when read as a signed 32-bit value.
        assert_eq!(DIRECTOR_ID, (-904888437i32).cast_unsigned());
        let mut d = LuaCOMDirector::new();
        assert!(d.on_start());
        assert_eq!(d.get_director_id(), 0xca107f8b);
    }
}
