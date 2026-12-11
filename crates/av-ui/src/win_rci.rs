//! The R/C/I demand bar.

use av_iface::msg::{self, MessageId, Subscriptions, match_msg, subscriptions};
use av_iface::prelude::ctx;
use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

use av_iface::*;
use av_win::types::Rect;
use av_win::win::{WinInterface, WinRef, Window};
use framework::message2::{MessageRef, MessageServer2Interface, MessageTarget2Interface};

/// Message type the bar subscribes to on the message server: the demand changed. data1 is the demand id.
/// The messages the bar listens to.
const SUBSCRIPTIONS: Subscriptions = subscriptions![msg::DemandChanged];
pub const MSG_DEMAND_CHANGED: u32 = <msg::DemandChanged as MessageId>::ID;
/// Region argument passed to the demand simulator's `GetDemand` when the bar is rethought.
pub const DEMAND_SIM_REGION: u32 = 0x20000;

fn sl_ms2() -> Option<Rc<dyn MessageServer2Interface>> {
    ctx().try_ms2()
}

use framework::cast::*;
pub(crate) use framework::x86::cvttsd2si;
pub(crate) use framework::x86::cvttss2si;

pub struct WinRCI {
    pub base: Window,
    pub me: Weak<Self>,
    /// Unlike the original game, the types are copied without a limit into a fixed array of 16 entries.
    /// With more than 16 types, the copy writes over the fields that follow it, starting with the count.
    /// Here it is a list of the requested size.
    pub demand_types: RefCell<Vec<u32>>,
    pub count: Cell<i32>,
    /// The sum of the minimum values of the active demands.
    pub demand_min: Cell<i32>,
    /// The sum of the maximum values of the active demands.
    pub demand_max: Cell<i32>,
    /// The sum of the current values of the active demands.
    pub demand_value: Cell<i32>,
    /// The bar's native shade.
    pub color: Cell<u32>,
}

thread_local! {
    /// The demand meters this crate created, kept typed next to the window handles they are held through.
    static RCI_METERS: av_iface::concrete_slot::ConcreteSlot<WinRCI> =
        const { av_iface::concrete_slot::ConcreteSlot::new() };
}

impl WinRCI {
    /// Constructor: zeroes the demand-type storage and the `count` and `demand_value` fields.
    /// The `demand_min` and `demand_max` fields and the color keep their freshly allocated values, which are zero.
    pub fn new() -> Rc<Self> {
        let rc = Rc::new_cyclic(|me| Self {
            base: Window::new(),
            me: me.clone(),
            demand_types: RefCell::new(Vec::new()),
            count: Cell::new(0),
            demand_min: Cell::new(0),
            demand_max: Cell::new(0),
            demand_value: Cell::new(0),
            color: Cell::new(0),
        });
        let w: WinRef = rc.clone();
        Window::attach(&w);
        RCI_METERS.with(|s| s.publish(&rc));
        rc
    }

    /// The demand meter behind a window handle, read from this crate's typed slot. None for a window
    /// this crate did not create.
    pub fn concrete<I: ?Sized>(handle: &Rc<I>) -> Option<Rc<WinRCI>> {
        RCI_METERS.with(|s| s.get(handle))
    }

    fn target(&self) -> Option<Rc<dyn MessageTarget2Interface>> {
        self.me.upgrade().map(|r| r as Rc<dyn MessageTarget2Interface>)
    }

    fn demand_type(&self, i: usize) -> u32 {
        self.demand_types.borrow().get(i).copied().unwrap_or(0)
    }

    /// Returns false if there is no demand simulator. Otherwise zeroes the min, max and value sums and, for each type greater than zero (treated as signed) that gives demand in `DEMAND_SIM_REGION`, adds that demand in f32 and truncates it into the sums. Returns true if any sum changed.
    pub fn rethink_bar(&self) -> bool {
        let Some(sim) = ctx().try_demand_sim() else { return false };
        let (old_min, old_max, old_value) = (self.demand_min.get(), self.demand_max.get(), self.demand_value.get());
        self.demand_min.set(0);
        self.demand_max.set(0);
        self.demand_value.set(0);
        let mut i = 0usize;
        while (i.wrap::<i64>()) < i64::from(self.count.get()) {
            let t = self.demand_type(i);
            if (t.cast_signed()) > 0
                && let Some(d) = sim.get_demand(t, DEMAND_SIM_REGION)
            {
                let v = d.query_active_demand_min();
                self.demand_min.set(cvttss2si(self.demand_min.get().to_f32_lossy() + v));
                let v = d.query_active_demand_max();
                self.demand_max.set(cvttss2si(self.demand_max.get().to_f32_lossy() + v));
                let v = d.query_active_demand_value();
                self.demand_value.set(cvttss2si(self.demand_value.get().to_f32_lossy() + v));
            }
            i += 1;
        }
        old_min != self.demand_min.get() || old_max != self.demand_max.get() || old_value != self.demand_value.get()
    }

    /// The rectangle to paint, or None when the value is 0.
    /// The bar is wider than tall: a horizontal bar from the middle (w/2). It extends right when value > 0, with fraction `ln(v)/ln(max) + v/max`, and left when value < 0, with fraction `ln(-v)/ln(-min) + v/min`. Otherwise it is vertical from h/2.
    /// The math is done in f32 and then in double. `ln` is the x86 libm `logf`.
    pub fn bar_rect(&self, area: &Rect) -> Option<Rect> {
        let w = area.right.wrapping_sub(area.left);
        let h = area.bottom.wrapping_sub(area.top);
        let value = self.demand_value.get();
        if value == 0 {
            return None;
        }
        use framework::x86_libm::logf;
        let frac = || -> f32 {
            if value > 0 {
                let fv = value.to_f32_lossy();
                let fm = self.demand_max.get().to_f32_lossy();
                let q = fv / fm;
                let l1 = logf(fv);
                let l2 = logf(fm);
                l1 / l2 + q
            } else {
                let mn = self.demand_min.get();
                let q = value.to_f32_lossy() / mn.to_f32_lossy();
                let l1 = logf(value.wrapping_neg().to_f32_lossy());
                let l2 = logf(mn.wrapping_neg().to_f32_lossy());
                l1 / l2 + q
            }
        };
        let mut r = Rect::default();
        if w > h {
            let half = w / 2;
            r.bottom = h;
            let f = f64::from(frac());
            if value > 0 {
                let start = half.wrapping_add(1);
                r.right = start;
                r.left = cvttsd2si(f * (f64::from(half) * 0.5) + 0.5 + f64::from(start));
            } else {
                r.right = half;
                let x = f64::from(half);
                r.left = cvttsd2si(x - (f * (x * 0.5) + 0.5));
            }
        } else {
            let half = h / 2;
            r.right = w;
            let f = f64::from(frac());
            if value > 0 {
                r.bottom = half;
                let x = f64::from(half);
                r.top = cvttsd2si(x - (f * (x * 0.5) + 0.5));
            } else {
                let start = half.wrapping_add(1);
                r.top = start;
                r.bottom = cvttsd2si(f * (f64::from(half) * 0.5) + 0.5 + f64::from(start));
            }
        }
        Some(r)
    }
}

impl Object for WinRCI {
    // Interfaces exposed by the interface lookup. AddRef and Release are inherited from the base window with no side effect, so the defaults apply.
    framework::interfaces! { WinRCI {
        dyn WinRCIInterface,
        dyn Object,
        dyn WinInterface,
        dyn MessageTarget2Interface,
        struct WinRCI,
    } }
}

impl WinRCIInterface for WinRCI {
    /// Returns this window as its base window interface, using the `base` pointer.
    fn as_igz_win(&self) -> Option<Rc<dyn WinInterface>> {
        self.me.upgrade().map(|r| r as Rc<dyn WinInterface>)
    }
    /// Stores the color in the `color` field.
    fn set_color(&self, c: u32) {
        self.color.set(c);
    }
    /// Copies the `n` demand types into `demand_types`, records the count, and returns the result of `rethink_bar`.
    fn set_demand_type(&self, types: &[u32], n: i32) -> bool {
        {
            let mut v = self.demand_types.borrow_mut();
            v.clear();
            v.extend_from_slice(&types[..n.max(0).wrap::<usize>()]);
        }
        self.count.set(n);
        self.rethink_bar()
    }
}

impl WinInterface for WinRCI {
    av_win::impl_win_plumbing!(base);
    fn query_interface(&self, iid: u32) -> bool {
        iid == IID_WIN_RCI || av_win::win::base::query_interface(iid)
    }
    /// If already started, returns true. Otherwise initializes the base window, runs a global setup call whose result is ignored, and, if the message server is present, subscribes to the demand-changed message using this window's message-target interface.
    /// Returns true.
    fn init(&self) -> bool {
        if self.get_flag(av_win::flags::INITIALIZED) {
            return true;
        }
        av_win::win::base::init(self);
        if let (Some(ms2), Some(t)) = (sl_ms2(), self.target()) {
            SUBSCRIPTIONS.add(&*ms2, &t);
        }
        true
    }
    /// If not started, returns true. Otherwise removes the demand-changed notification from the message server and shuts down the base window.
    fn shutdown(&self) -> bool {
        if !self.get_flag(av_win::flags::INITIALIZED) {
            return true;
        }
        if let (Some(ms2), Some(t)) = (sl_ms2(), self.target()) {
            SUBSCRIPTIONS.remove(&*ms2, &t);
        }
        av_win::win::base::shutdown(self)
    }
    /// Sets the draw context's color to the bar color and fills the rectangle from `bar_rect` over the area. With value 0, only the color is set. Returns true.
    fn on_paint(&self) -> bool {
        let Some(dc) = self.base.draw_context_ref() else { return true };
        dc.set_color(self.color.get());
        if let Some(r) = self.bar_rect(&self.base.area()) {
            dc.fill(&r);
        }
        true
    }
    /// Only in Avenue (live play): the paint is pure. Hashes everything it reads: the bar colour, the demand
    /// sums (minimum, maximum, value) and the window's area (and the demand types, kept with them).
    fn paint_state(&self, h: &mut std::hash::DefaultHasher) -> bool {
        use av_win::controls::paint_hash;
        use std::hash::Hash;
        (self.color.get(), self.demand_min.get(), self.demand_max.get(), self.demand_value.get()).hash(h);
        (self.count.get(), self.demand_types.borrow().as_slice()).hash(h);
        paint_hash::rect(&self.base.area(), h);
        true
    }
}

impl MessageTarget2Interface for WinRCI {
    /// Handles only the demand-changed message. If its data1 is one of the bar's types and `rethink_bar` reports a change, invalidates this window and its parents. Always returns false.
    fn do_message(&self, msg: &MessageRef) -> bool {
        match_msg!(msg {
            msg::DemandChanged(m) => {
                let id = m.demand_id;
                let n = self.count.get();
                for i in 0..n.max(0).wrap::<usize>() {
                    if self.demand_type(i) == id {
                        if self.rethink_bar() {
                            self.invalidate_self_and_parents();
                        }
                        return false;
                    }
                }
                false
            }
            _ => false,
        })
    }
}
// Nothing beyond the default drop of the base window and fields.

/// The class itself as a face keyed by its CLSID `0xc7a0_e17e` (the C pattern (3) of
/// docs/ARCHITECTURE.md "Type-safe seams"; port-only, the original's interface lookup does not
/// answer a CLSID), for the contract tests that read the WinRCI state the layout made.
impl framework::object::InterfaceId for WinRCI {
    const IID: u32 = 0xc7a0_e17e;
}
framework::role_slot!(WinRCI);
