//! The rows of the services table and the record of the writes.

use std::cell::{Cell, RefCell};

/// The three scopes of the SL globals (what the `SL::OnApp*`, `SL::OnCity*` and `SL::OnView3D*` hooks write), and the static classes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Scope {
    App,
    City,
    View,
    /// The static functions of a class that lives in a higher crate (`ViewUtilities`) are reached through a slot rather than an SL global or an `SL::On*` function. The crate that owns the class stores its implementer at boot (`set_by` is empty), and a lower crate calls them through the slot.
    /// A direct call across crates would be a dependency cycle. The slot is the one indirection, and it makes the same calls in the same order.
    Static,
}

/// The `SL::On*` functions, the only writers of the SL globals.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SlFn {
    /// `SL::OnAppCreate`: stores the app in spSC4.
    AppCreate,
    /// `SL::OnAppInit1()`: the app scope from spSC4 and the framework.
    AppInit1,
    /// `SL::OnAppInit2()`: spWinApp, spWinAppWin.
    AppInit2,
    /// `SL::OnCityCreate`: spCity.
    CityCreate,
    /// `SL::OnCityInit()`: the 52 other city globals.
    CityInit,
    /// `SL::OnCityShutdown()`: zeroes them.
    CityShutdown,
    /// `SL::OnCityDestroy`: spCity, if it is that city.
    CityDestroy,
    /// `SL::OnView3DCreate`: spView3D.
    View3DCreate,
    /// `SL::OnView3DInit()`: the six view globals.
    View3DInit,
    /// `SL::OnView3DShutdown()`: zeroes them.
    View3DShutdown,
}

impl SlFn {
    /// Every `SL::On`* function, in address order.
    pub const ALL: [SlFn; 10] = [
        SlFn::AppCreate,
        SlFn::AppInit1,
        SlFn::AppInit2,
        SlFn::CityCreate,
        SlFn::CityInit,
        SlFn::CityShutdown,
        SlFn::CityDestroy,
        SlFn::View3DCreate,
        SlFn::View3DInit,
        SlFn::View3DShutdown,
    ];

    /// The function's name in the binary.
    pub const fn symbol(self) -> &'static str {
        match self {
            SlFn::AppCreate => "SL::OnAppCreate",
            SlFn::AppInit1 => "SL::OnAppInit1",
            SlFn::AppInit2 => "SL::OnAppInit2",
            SlFn::CityCreate => "SL::OnCityCreate",
            SlFn::CityInit => "SL::OnCityInit",
            SlFn::CityShutdown => "SL::OnCityShutdown",
            SlFn::CityDestroy => "SL::OnCityDestroy",
            SlFn::View3DCreate => "SL::OnView3DCreate",
            SlFn::View3DInit => "SL::OnView3DInit",
            SlFn::View3DShutdown => "SL::OnView3DShutdown",
        }
    }

    /// The scope the function writes.
    pub const fn scope(self) -> Scope {
        match self {
            SlFn::AppCreate | SlFn::AppInit1 | SlFn::AppInit2 => Scope::App,
            SlFn::CityCreate | SlFn::CityInit | SlFn::CityShutdown | SlFn::CityDestroy => Scope::City,
            SlFn::View3DCreate | SlFn::View3DInit | SlFn::View3DShutdown => Scope::View,
        }
    }
}

/// One row of the services table: a slot of the context and the SL global it stands for.
#[derive(Clone, Copy, Debug)]
pub struct SlotInfo {
    /// The context's getter (`lot_manager`).
    pub name: &'static str,
    /// The SL global, without the namespace (`spLotManager`).
    pub sl: &'static str,
    pub scope: Scope,
    /// The `SL::On`* functions that store a value in it.
    pub set_by: &'static [SlFn],
    /// The `SL::On`* functions that zero it (none for the app scope: the original game never runs its
    /// shutdown, the process exits).
    pub reset_by: &'static [SlFn],
}

/// One write of a slot, as [`Recorder`] keeps it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SlotSet {
    /// The SL global (`spLotManager`).
    pub slot: &'static str,
    /// The `SL::On`* function running when it was written; `None` for any other writer (a test, a
    /// port's own initialisation).
    pub by: Option<SlFn>,
    /// An object was stored (false: null).
    pub set: bool,
}

/// Which `SL::On`* function is running and, when asked, every write of a slot in order.
#[derive(Default)]
pub struct Recorder {
    running: Cell<Option<SlFn>>,
    log: RefCell<Option<Vec<SlotSet>>>,
}

impl Recorder {
    /// The `SL::On`* function running now (the innermost).
    pub fn running(&self) -> Option<SlFn> {
        self.running.get()
    }

    /// Marks `f` as running until the guard drops (the previous one comes back, also on a panic).
    pub fn enter(&self, f: SlFn) -> RunningGuard<'_> {
        let prev = self.running.replace(Some(f));
        RunningGuard { rec: self, prev }
    }

    /// A slot was written: kept only while recording.
    pub fn note(&self, slot: &'static str, set: bool) {
        if let Some(log) = self.log.borrow_mut().as_mut() {
            log.push(SlotSet { slot, by: self.running.get(), set });
        }
    }

    /// Starts recording (forgets what was recorded before).
    pub fn start(&self) {
        *self.log.borrow_mut() = Some(Vec::new());
    }

    /// Stops recording; what was recorded.
    pub fn stop(&self) -> Vec<SlotSet> {
        self.log.borrow_mut().take().unwrap_or_default()
    }

    /// What was recorded so far (empty when not recording).
    pub fn sets(&self) -> Vec<SlotSet> {
        self.log.borrow().clone().unwrap_or_default()
    }

    pub fn is_recording(&self) -> bool {
        self.log.borrow().is_some()
    }
}

/// See [`Recorder::enter`].
pub struct RunningGuard<'a> {
    rec: &'a Recorder,
    prev: Option<SlFn>,
}

impl Drop for RunningGuard<'_> {
    fn drop(&mut self) {
        self.rec.running.set(self.prev);
    }
}
