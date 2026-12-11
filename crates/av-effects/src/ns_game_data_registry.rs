//! nsGameDataRegistry: port of the original game module (card R2-O0-06).
//!
//! The template helpers of `nsGameDataRegistry` (`AddNode<T,U>`, `AddValue<T>`) and the
//! `GenericValueExchnageFunc*`. The original's instantiations differ only in the types of `T`/`U`
//! (the machine body is the same per family), so each address is a thin function over a common core.
//! Intentional divergence: `T*`/`U*` arrive as `Rc<dyn Object>` (the original's
//! The `interface lookup (1, &p)` is the identity for Object and the `Release` at the end undoes the
//! `AddRef`; here the `Rc` clone and the drop do the same, without a virtual call).

use av_iface::*;
use framework::cast::*;
use std::ffi::c_void;
use std::rc::Rc;

/// Registry of `GameDataRegistryInterface*` (null in the original = `None`).
pub type Registry<'a> = Option<&'a Rc<dyn GameDataRegistryInterface>>;
/// The `T*`/`U*` of the instantiations, already as `Object`.
pub type Node<'a> = Option<&'a Rc<dyn Object>>;

/// Common body of `AddNode<T, U>(T* node, const char* name, U* parent, int flags, void* ctx,
/// GameDataRegistryInterface* reg)`: without a node or a registry returns 0; the default parent is the root
/// (slot 21 `GetRootNodeEntry`); with `parent`, the parent is `GetEntryID(parent)` (slot 8) and a parent
/// without an entry (0) returns 0; otherwise `AddChildEntry(node, name, parent_entry, flags, ctx)` (slot 3).
fn add_node_core(node: Node, name: &str, parent: Node, flags: i32, ctx: *mut c_void, reg: Registry) -> u64 {
    let (Some(node), Some(reg)) = (node, reg) else { return 0 };
    let mut entry = reg.get_root_node_entry();
    // The interface lookup (1) of `node`: identity + AddRef (the clone lives until the end of the function).
    let node_unk: Rc<dyn Object> = Rc::clone(node);
    let parent_unk: Option<Rc<dyn Object>> = parent.map(Rc::clone);
    if parent.is_some() {
        entry = reg.get_entry_id(parent_unk.as_ref());
    }
    if entry == 0 { 0 } else { reg.add_child_entry(Some(&node_unk), name, entry, flags, ctx) }
}

/// Common body of `AddValue<T>` with a call callback (a command parameter set): same as
/// `AddNode` in the choice of the parent (root, or `GetEntryID(parent)`), and registers with
/// `AddChildEntry(key, name, cb, parent_entry, flags | 1, ctx)`.
fn add_value_call_core(
    key: *mut c_void,
    name: &str,
    cb: GameDataRegistry_ValueCallFn,
    parent: Node,
    flags: i32,
    ctx: *mut c_void,
    reg: Registry,
) -> u64 {
    let Some(reg) = reg else { return 0 };
    let mut entry = reg.get_root_node_entry();
    let parent_unk: Option<Rc<dyn Object>> = parent.map(Rc::clone);
    if parent.is_some() {
        entry = reg.get_entry_id(parent_unk.as_ref());
    }
    if entry == 0 { 0 } else { reg.add_child_entry_call(key, name, cb, entry, flags | 1, ctx) }
}

/// Common body of `AddValue<T>` with an exchange callback (a variant reference): like the call one,
/// but `AddChildEntry(key, name, cb, parent_entry, flags & ~1, ctx)`.
fn add_value_exchange_core(
    key: *mut c_void,
    name: &str,
    cb: GameDataRegistry_ValueExchangeFn,
    parent: Node,
    flags: i32,
    ctx: *mut c_void,
    reg: Registry,
) -> u64 {
    let Some(reg) = reg else { return 0 };
    let mut entry = reg.get_root_node_entry();
    let parent_unk: Option<Rc<dyn Object>> = parent.map(Rc::clone);
    if parent.is_some() {
        entry = reg.get_entry_id(parent_unk.as_ref());
    }
    if entry == 0 { 0 } else { reg.add_child_entry_value(key, name, cb, entry, flags & !1, ctx) }
}

// ---- AddNode<T, U> ----

pub fn add_node_c_civic_building_simulator(
    node: Node,
    name: &str,
    parent: Node,
    flags: i32,
    ctx: *mut c_void,
    reg: Registry,
) -> u64 {
    add_node_core(node, name, parent, flags, ctx, reg)
}
pub fn add_node_c_igz_unknown_c_automata_script_system(
    node: Node,
    name: &str,
    parent: Node,
    flags: i32,
    ctx: *mut c_void,
    reg: Registry,
) -> u64 {
    add_node_core(node, name, parent, flags, ctx, reg)
}
pub fn add_node_c_automata_script_system(
    node: Node,
    name: &str,
    parent: Node,
    flags: i32,
    ctx: *mut c_void,
    reg: Registry,
) -> u64 {
    add_node_core(node, name, parent, flags, ctx, reg)
}
pub fn add_node_c_aura_simulator(
    node: Node,
    name: &str,
    parent: Node,
    flags: i32,
    ctx: *mut c_void,
    reg: Registry,
) -> u64 {
    add_node_core(node, name, parent, flags, ctx, reg)
}
pub fn add_node_c_budget_simulator(
    node: Node,
    name: &str,
    parent: Node,
    flags: i32,
    ctx: *mut c_void,
    reg: Registry,
) -> u64 {
    add_node_core(node, name, parent, flags, ctx, reg)
}
pub fn add_node_c_my_sim_win_proc(
    node: Node,
    name: &str,
    parent: Node,
    flags: i32,
    ctx: *mut c_void,
    reg: Registry,
) -> u64 {
    add_node_core(node, name, parent, flags, ctx, reg)
}
pub fn add_node_c_effects_manager(
    node: Node,
    name: &str,
    parent: Node,
    flags: i32,
    ctx: *mut c_void,
    reg: Registry,
) -> u64 {
    add_node_core(node, name, parent, flags, ctx, reg)
}
pub fn add_node_c_city_situation_manager(
    node: Node,
    name: &str,
    parent: Node,
    flags: i32,
    ctx: *mut c_void,
    reg: Registry,
) -> u64 {
    add_node_core(node, name, parent, flags, ctx, reg)
}
pub fn add_node_c_occupant(node: Node, name: &str, parent: Node, flags: i32, ctx: *mut c_void, reg: Registry) -> u64 {
    add_node_core(node, name, parent, flags, ctx, reg)
}
pub fn add_node_c_my_sim_agent_simulator(
    node: Node,
    name: &str,
    parent: Node,
    flags: i32,
    ctx: *mut c_void,
    reg: Registry,
) -> u64 {
    add_node_core(node, name, parent, flags, ctx, reg)
}
pub fn add_node_c_my_sim(node: Node, name: &str, parent: Node, flags: i32, ctx: *mut c_void, reg: Registry) -> u64 {
    add_node_core(node, name, parent, flags, ctx, reg)
}

// ---- AddValue<T> with a call callback (CommandParameterSetInterface) ----

pub fn add_value_c_civic_building_simulator(
    key: *mut c_void,
    name: &str,
    cb: GameDataRegistry_ValueCallFn,
    parent: Node,
    flags: i32,
    ctx: *mut c_void,
    reg: Registry,
) -> u64 {
    add_value_call_core(key, name, cb, parent, flags, ctx, reg)
}
pub fn add_value_c_igz_unknown(
    key: *mut c_void,
    name: &str,
    cb: GameDataRegistry_ValueCallFn,
    parent: Node,
    flags: i32,
    ctx: *mut c_void,
    reg: Registry,
) -> u64 {
    add_value_call_core(key, name, cb, parent, flags, ctx, reg)
}
pub fn add_value_c_automata_script_system(
    key: *mut c_void,
    name: &str,
    cb: GameDataRegistry_ValueCallFn,
    parent: Node,
    flags: i32,
    ctx: *mut c_void,
    reg: Registry,
) -> u64 {
    add_value_call_core(key, name, cb, parent, flags, ctx, reg)
}
pub fn add_value_c_aura_simulator(
    key: *mut c_void,
    name: &str,
    cb: GameDataRegistry_ValueCallFn,
    parent: Node,
    flags: i32,
    ctx: *mut c_void,
    reg: Registry,
) -> u64 {
    add_value_call_core(key, name, cb, parent, flags, ctx, reg)
}
pub fn add_value_c_budget_simulator_call(
    key: *mut c_void,
    name: &str,
    cb: GameDataRegistry_ValueCallFn,
    parent: Node,
    flags: i32,
    ctx: *mut c_void,
    reg: Registry,
) -> u64 {
    add_value_call_core(key, name, cb, parent, flags, ctx, reg)
}
pub fn add_value_c_effects_manager(
    key: *mut c_void,
    name: &str,
    cb: GameDataRegistry_ValueCallFn,
    parent: Node,
    flags: i32,
    ctx: *mut c_void,
    reg: Registry,
) -> u64 {
    add_value_call_core(key, name, cb, parent, flags, ctx, reg)
}
pub fn add_value_c_city_situation_manager_call(
    key: *mut c_void,
    name: &str,
    cb: GameDataRegistry_ValueCallFn,
    parent: Node,
    flags: i32,
    ctx: *mut c_void,
    reg: Registry,
) -> u64 {
    add_value_call_core(key, name, cb, parent, flags, ctx, reg)
}
pub fn add_value_c_my_sim_agent_simulator(
    key: *mut c_void,
    name: &str,
    cb: GameDataRegistry_ValueCallFn,
    parent: Node,
    flags: i32,
    ctx: *mut c_void,
    reg: Registry,
) -> u64 {
    add_value_call_core(key, name, cb, parent, flags, ctx, reg)
}

// ---- AddValue<T> with an exchange callback (VariantInterface&) ----

pub fn add_value_c_automaton(
    key: *mut c_void,
    name: &str,
    cb: GameDataRegistry_ValueExchangeFn,
    parent: Node,
    flags: i32,
    ctx: *mut c_void,
    reg: Registry,
) -> u64 {
    add_value_exchange_core(key, name, cb, parent, flags, ctx, reg)
}
pub fn add_value_c_budget_simulator_exchange(
    key: *mut c_void,
    name: &str,
    cb: GameDataRegistry_ValueExchangeFn,
    parent: Node,
    flags: i32,
    ctx: *mut c_void,
    reg: Registry,
) -> u64 {
    add_value_exchange_core(key, name, cb, parent, flags, ctx, reg)
}
pub fn add_value_c_my_sim_win_proc(
    key: *mut c_void,
    name: &str,
    cb: GameDataRegistry_ValueExchangeFn,
    parent: Node,
    flags: i32,
    ctx: *mut c_void,
    reg: Registry,
) -> u64 {
    add_value_exchange_core(key, name, cb, parent, flags, ctx, reg)
}
pub fn add_value_c_city_situation_manager_exchange(
    key: *mut c_void,
    name: &str,
    cb: GameDataRegistry_ValueExchangeFn,
    parent: Node,
    flags: i32,
    ctx: *mut c_void,
    reg: Registry,
) -> u64 {
    add_value_exchange_core(key, name, cb, parent, flags, ctx, reg)
}
pub fn add_value_c_my_sim(
    key: *mut c_void,
    name: &str,
    cb: GameDataRegistry_ValueExchangeFn,
    parent: Node,
    flags: i32,
    ctx: *mut c_void,
    reg: Registry,
) -> u64 {
    add_value_exchange_core(key, name, cb, parent, flags, ctx, reg)
}

// ---- GenericValueExchnageFunc* (exchange callbacks of a scalar, ctx = pointer to the scalar) ----

/// When the third argument is false (the set path), writes `*ctx` into the variant via `SetValFloat32` and returns true.
/// Otherwise returns the result of `GetValFloat32`, reading the value into `*ctx`.
pub fn generic_value_exchnage_func_float32(
    ctx: *mut c_void,
    var: &dyn VariantInterface,
    get: bool,
    _reg: &dyn GameDataRegistryInterface,
) -> bool {
    let p = ctx.cast::<f32>();
    if !get {
        // SAFETY: `ctx` is the address of the registered f32 value, as GenericValueExchnageFunc is registered with.
        var.set_val_float32(unsafe { *p });
        return true;
    }
    // SAFETY: `ctx` is the address of the registered f32 value, exclusively used during this call.
    var.get_val_float32(unsafe { &mut *p }).trunc::<u8>() != 0
}

/// Sets the variant's value from `*ctx` via `SetValUint32` and returns true.
/// Otherwise returns the result of `GetValUint32`, reading the value into `*ctx`.
pub fn generic_value_exchnage_func_uint32(
    ctx: *mut c_void,
    var: &dyn VariantInterface,
    get: bool,
    _reg: &dyn GameDataRegistryInterface,
) -> bool {
    let p = ctx.cast::<u32>();
    if !get {
        // SAFETY: `ctx` is the address of the registered u32 value, as GenericValueExchnageFunc is registered with.
        var.set_val_uint32(unsafe { *p });
        return true;
    }
    // SAFETY: `ctx` is the address of the registered u32 value, exclusively used during this call.
    var.get_val_uint32(unsafe { &mut *p }).trunc::<u8>() != 0
}

/// Sets the variant's value from `*ctx` via `SetValUint8` and returns true.
/// Otherwise returns the result of `GetValUint8`, reading the value into `*ctx`.
pub fn generic_value_exchnage_func_uint8(
    ctx: *mut c_void,
    var: &dyn VariantInterface,
    get: bool,
    _reg: &dyn GameDataRegistryInterface,
) -> bool {
    let p = ctx.cast::<u8>();
    if !get {
        // SAFETY: `ctx` is the address of the registered u8 value, as GenericValueExchnageFunc is registered with.
        var.set_val_uint8(unsafe { *p });
        return true;
    }
    // SAFETY: `ctx` is the address of the registered u8 value, exclusively used during this call.
    var.get_val_uint8(unsafe { &mut *p }).trunc::<u8>() != 0
}
