//! `SCParticleSimulatorBase` is the base of the particle simulators: a COM-style base with 18 virtual slots that simulators override.
//! The data lives in [`ParticleSimulatorBase`]. The virtual interface is the trait [`ParticleSimulator`], whose provided methods are the base bodies. The base bodies that make virtual calls are also free functions (`simulator_*`), so an override can call the base version.
#![allow(clippy::new_without_default)]

use std::cell::{Cell, RefCell};
use std::sync::{LazyLock, Mutex};

use ::av_lib::lot_base_texture_occupant::{local_now, static_random_seed};
use av_iface::types::Vector3;
use framework::random::Random;

/// The block size, in bytes, of each particle allocation (`0x1c`).
pub const SC_PARTICLE_ALLOCATOR_SIZE: u32 = 0x1c;
/// The salt xored into the seed of the shared particle simulator random source ([`SC_PARTICLE_SIMULATOR_RANDOM`]).
pub const SC_PARTICLE_SIMULATOR_RANDOM_SALT: u32 = 0xcc09_c24e;

/// The shared random source used by particle simulators.
/// It is seeded on first use or by [`global_init`] rather than at image load. The seed is the wall clock either way.
pub static SC_PARTICLE_SIMULATOR_RANDOM: LazyLock<Mutex<Random>> = LazyLock::new(|| {
    Mutex::new(Random::new(static_random_seed(local_now(), SC_PARTICLE_SIMULATOR_RANDOM_SALT)).game_static())
});

/// Module-level setup: the colour and percentage constants (compile-time constants here), the allocator size ([`SC_PARTICLE_ALLOCATOR_SIZE`]) and the shared random source.
/// The random source is seeded with the local time counted as a program-start generator's ([`static_random_seed`]), xored with 0xcc09c24e.
pub fn global_init() {
    LazyLock::force(&SC_PARTICLE_SIMULATOR_RANDOM);
}

// ---------------------------------------------------------------- cSCParticle

/// The particle record, 0x1c bytes ([`SC_PARTICLE_ALLOCATOR_SIZE`]).
/// Offset 0x00 is the live flag, which removing a particle clears. Offset 0x0c holds a 3D vector that the constructor sets to zero. The other bytes are only zeroed.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
#[repr(C)]
pub struct BaseParticle {
    pub alive: u8,
    pub padding_1: [u8; 3],
    pub words_4: [u32; 2],
    pub position_c: Vector3,
    pub word_18: u32,
}

impl BaseParticle {
    /// The constructor writes the zero vector to bytes 0x0c..0x18, then zeroes the whole 0x1c-byte record, so every byte ends up zero.
    pub fn new() -> Self {
        Self::default()
    }
}

/// A particle record a simulator keeps in its list: [`BaseParticle`] or a derived record that starts with one (for example a 0x44-byte particle used by the particles effect).
pub trait ParticleRecord: 'static {
    /// The record as the original's `CreateParticle` leaves it (malloc + cSCParticle ctor).
    fn new_record() -> Self;
    /// The `SCParticle` stored at the start of the record.
    fn particle_mut(&mut self) -> &mut BaseParticle;
}

impl ParticleRecord for BaseParticle {
    fn new_record() -> Self {
        BaseParticle::new()
    }
    fn particle_mut(&mut self) -> &mut BaseParticle {
        self
    }
}

// ---------------------------------------------------------------- cSCParticleSimulatorBase

/// The data of `SCParticleSimulatorBase` (tools/sc4skel.py).
///
/// A list of particle pointers is a `Vec<Box<P>>` in `particles` (docs/reference/av-iface.md:
/// the order is kept); the list size is its `len()`. The refcount is a counter only: the memory
/// belongs to the `Rc` that holds the simulator.
pub struct ParticleSimulatorBase<P: ParticleRecord = BaseParticle> {
    /// Whether init has run.
    pub initialized: Cell<bool>,
    /// Whether the simulator has started.
    pub started: Cell<bool>,
    /// The reference count.
    pub ref_count: Cell<u32>,
    /// Whether the simulator is in a delayed stop.
    pub in_delayed_stop: Cell<bool>,
    /// Set when `Stop(true, true)` asks to shut down and release once the particles are gone.
    pub release_when_stopped: Cell<bool>,
    /// The list of particles.
    pub particles: RefCell<Vec<Box<P>>>,
    /// The number of particles alive (incremented by `AddParticle`, decremented by `Stop`).
    pub particle_count: Cell<i32>,
    /// Zeroed by the constructor.
    pub reserved_38: Cell<u32>,
}

impl<P: ParticleRecord> ParticleSimulatorBase<P> {
    /// The constructor zeroes the flags at 0x08 and 0x10 and the reference count, starts the particle list empty, and zeroes bytes 0x28..0x3c.
    pub fn new() -> Self {
        Self {
            initialized: Cell::new(false),
            started: Cell::new(false),
            ref_count: Cell::new(0),
            in_delayed_stop: Cell::new(false),
            release_when_stopped: Cell::new(false),
            particles: RefCell::new(Vec::new()),
            particle_count: Cell::new(0),
            reserved_38: Cell::new(0),
        }
    }
}

/// The virtual interface of the simulator base.
/// Reference counting is answered by the implementor, which uses [`simulator_add_ref`] and [`simulator_release`]. [`simulator_ref_count`] reads the count. Dropping the `Vec` clears the list, which is all the base destructor does.
/// This is not an `Object` subtrait, so a borrowed face (an effect whose most derived object provides the hooks) can implement it.
pub trait ParticleSimulator {
    type Particle: ParticleRecord;
    fn base(&self) -> &ParticleSimulatorBase<Self::Particle>;
    /// slot 1 `AddRef`.
    fn add_ref(&self) -> u32;
    /// slot 2 Release.
    fn release(&self) -> u32;

    /// Sets the initialised flag and always returns true.
    fn init(&self) -> bool {
        simulator_init(self)
    }
    fn shutdown(&self) {
        simulator_shutdown(self);
    }
    fn start(&self) -> bool {
        simulator_start(self)
    }
    /// Reports whether the simulator is started, by reading the started flag.
    fn is_started(&self) -> bool {
        self.base().started.get()
    }
    fn stop(&self, delayed: bool, release_when_stopped: bool) -> bool {
        simulator_stop(self, delayed, release_when_stopped)
    }
    /// Reports whether a delayed stop is pending.
    fn is_in_delayed_stop(&self) -> bool {
        self.base().in_delayed_stop.get()
    }
    fn final_release(&self) {
        simulator_final_release(self);
    }
    fn add_particle(&self, particle: Box<Self::Particle>) {
        simulator_add_particle(self, particle);
    }
    /// Only clears the particle's live flag. It does not touch the list or free anything.
    fn remove_particle(&self, particle: &mut Self::Particle) {
        particle.particle_mut().alive = 0;
    }
    /// Returns a reference to the particle list.
    fn get_particles(&self) -> &RefCell<Vec<Box<Self::Particle>>> {
        &self.base().particles
    }
    /// Allocates a particle record of [`SC_PARTICLE_ALLOCATOR_SIZE`] bytes and initialises it as the particle constructor does.
    fn create_particle(&self) -> Box<Self::Particle> {
        Box::new(Self::Particle::new_record())
    }
    /// Frees the particle if there is one. A `None` does nothing.
    fn destroy_particle(&self, particle: Option<Box<Self::Particle>>) {
        drop(particle);
    }
}

pub fn simulator_init<T: ParticleSimulator + ?Sized>(this: &T) -> bool {
    let b = this.base();
    if b.initialized.get() {
        return true;
    }
    b.initialized.set(true);
    true
}

/// When initialised, clears both stop flags (with one 16-bit store), calls `stop(false, false)`, and clears the initialised flag.
pub fn simulator_shutdown<T: ParticleSimulator + ?Sized>(this: &T) {
    let b = this.base();
    if !b.initialized.get() {
        return;
    }
    b.in_delayed_stop.set(false);
    b.release_when_stopped.set(false);
    this.stop(false, false);
    this.base().initialized.set(false);
}

/// Refuses to start while the simulator is started and not in a delayed stop, or while a stop-and-release is pending.
pub fn simulator_start<T: ParticleSimulator + ?Sized>(this: &T) -> bool {
    let b = this.base();
    if b.started.get() && !b.in_delayed_stop.get() {
        return false;
    }
    if b.release_when_stopped.get() {
        return false;
    }
    b.in_delayed_stop.set(false);
    b.release_when_stopped.set(false);
    b.started.set(true);
    true
}

/// Stops the simulator.
/// A delayed stop records both flags, takes a reference via `add_ref` when the simulator must release itself afterwards, and returns false.
/// Otherwise it destroys every particle front to back via `destroy_particle`, empties the list and returns true. The list is taken before destruction, so a `destroy_particle` override that looks at the list sees it empty.
pub fn simulator_stop<T: ParticleSimulator + ?Sized>(this: &T, delayed: bool, release_when_stopped: bool) -> bool {
    let b = this.base();
    if !b.started.get() {
        return false;
    }
    b.in_delayed_stop.set(delayed);
    if delayed {
        b.release_when_stopped.set(release_when_stopped);
        if !release_when_stopped {
            return false;
        }
        this.add_ref();
        return false;
    }
    b.started.set(false);
    b.release_when_stopped.set(false);
    let list = std::mem::take(&mut *b.particles.borrow_mut());
    for p in list {
        let b = this.base();
        b.particle_count.set(b.particle_count.get().wrapping_sub(1));
        this.destroy_particle(Some(p));
    }
    true
}

/// Once no particles are left, finishes a pending stop.
/// A delayed stop runs `stop(false, false)`. A stop-and-release runs `shutdown` and then `release`.
/// The reference taken by `stop(true, true)` is not released when the delayed branch runs first.
pub fn simulator_check_for_stop<T: ParticleSimulator + ?Sized>(this: &T) -> bool {
    let b = this.base();
    if b.particle_count.get() != 0 {
        return false;
    }
    if b.in_delayed_stop.get() {
        this.stop(false, false);
        return true;
    }
    if !b.release_when_stopped.get() {
        return false;
    }
    this.shutdown();
    this.release();
    true
}

/// Appends the particle to the list and increments the particle count.
pub fn simulator_add_particle<T: ParticleSimulator + ?Sized>(this: &T, particle: Box<T::Particle>) {
    let b = this.base();
    b.particles.borrow_mut().push(particle);
    b.particle_count.set(b.particle_count.get().wrapping_add(1));
}

/// Shuts the simulator down, then frees it.
/// The memory is owned by the `Rc`, so freeing it means dropping the last `Rc`.
pub fn simulator_final_release<T: ParticleSimulator + ?Sized>(this: &T) {
    this.shutdown();
}

/// Increments the reference count and returns it.
pub fn simulator_add_ref<T: ParticleSimulator + ?Sized>(this: &T) -> u32 {
    let b = this.base();
    let v = b.ref_count.get().wrapping_add(1);
    b.ref_count.set(v);
    v
}

/// A count of 2 or more is decremented and returned. Below 2 the count is left as is, `final_release` runs, and 0 is returned.
pub fn simulator_release<T: ParticleSimulator + ?Sized>(this: &T) -> u32 {
    let b = this.base();
    let v = b.ref_count.get();
    if v >= 2 {
        b.ref_count.set(v - 1);
        return v - 1;
    }
    this.final_release();
    0
}

/// Returns the reference count.
pub fn simulator_ref_count<T: ParticleSimulator + ?Sized>(this: &T) -> u32 {
    this.base().ref_count.get()
}

impl<P: ParticleRecord> ParticleSimulator for ParticleSimulatorBase<P> {
    type Particle = P;
    fn base(&self) -> &ParticleSimulatorBase<P> {
        self
    }
    fn add_ref(&self) -> u32 {
        simulator_add_ref(self)
    }
    fn release(&self) -> u32 {
        simulator_release(self)
    }
}
