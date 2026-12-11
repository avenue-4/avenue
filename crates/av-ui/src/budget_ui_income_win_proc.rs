//! The budget's income dialog: three tax spinners (R/C/I, IDs 1281..1283), the monthly/annual values by type, the ordinance income and the totals.
//! The reference count is kept in `ref_count`; the memory belongs to the `Rc`, so dropping the last `Rc` is what destroys the object.
//! These functions return no value; nothing reads one, so they return `()`.

use av_iface::prelude::ctx;
use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

use av_iface::*;
use av_win::controls::spinner::{WinSpinnerInterface, as_spinner};
use av_win::controls::text::query_text;
use av_win::message::Message;
use av_win::win::{WinInterface, WinProcInterface, WinRef};
use framework::cast::*;

use crate::budget_ui_win_proc::{
    WIN_CMD_BUTTON, WIN_MSG_COMMAND, WIN_MSG_DIALOG_INIT, create_window_from_script, cvttss2si64, make_money_string,
    send_budget_message,
};

/// Answers interface queries for the message-target and window-proc interfaces.
pub const IID_IGZMESSAGETARGET2: u32 = 0x4522_94aa;
pub const IID_IGZWINPROC: u32 = 0x22e8_5d8e;
pub const IID_IGZUNKNOWN: u32 = 0x0000_0001;
/// Script instance ID of the dialog, also used as the window's ID.
pub const SCRIPT_INSTANCE: u32 = 0xe91a_0fa3;
pub const WINDOW_ID: u32 = 0x1000_0000;
/// Message of the changed spinner (0x682876c9).
pub const WIN_MSG_SPINNER_CHANGED: u32 = 0x6828_76c9;
/// Tax spinners: 1281 + index.
pub const SPINNER_FIRST: u32 = 1281;
/// Tax types by index: {1, 4, 10}.
pub const TAX_TYPES: [i32; 3] = [1, 4, 10];
/// Window IDs of the annual text controls, by index.
pub const YEARLY_TEXT_IDS: [u32; 3] = [22, 24, 32];
/// `DoWinProcMessage` buttons: 257 (sends the message 0x892230f2 and closes) and 263 (closes).
pub const BUTTON_SWITCH: u64 = 257;
pub const BUTTON_CLOSE: u64 = 263;
pub const SWITCH_DATA1: u32 = 0x8922_30f2;
/// Child hidden at init (SetFlag(2, false), ID 258).
pub const HIDDEN_CHILD_ID: u32 = 258;

/// BudgetUIIncomeWinProc (sizeof 0x78).
pub struct BudgetUIIncomeWinProc {
    me: Weak<BudgetUIIncomeWinProc>,
    /// Reference count of the object.
    pub ref_count: Cell<u32>,
    /// Set to 1 in the constructor; nothing reads it.
    pub f20: Cell<u8>,
    /// The dialog window.
    pub win: RefCell<Option<WinRef>>,
    /// The budget simulator.
    pub budget: RefCell<Option<Rc<dyn BudgetSimulatorInterface>>>,
    /// Monthly income from the ordinances, and the annual one.
    pub ordinance_income_monthly: Cell<i64>,
    pub ordinance_income_yearly: Cell<i64>,
    /// Residential monthly and annual, commercial monthly and annual, industrial monthly and
    /// annual.
    pub residential_monthly: Cell<i64>,
    pub residential_yearly: Cell<i64>,
    pub commercial_monthly: Cell<i64>,
    pub commercial_yearly: Cell<i64>,
    pub industrial_monthly: Cell<i64>,
    pub industrial_yearly: Cell<i64>,
}

impl BudgetUIIncomeWinProc {
    /// Zeroes the state fields and sets the reference count to 1. Creates the script window and, if that succeeds, registers the object as its window proc.
    pub fn new() -> Rc<Self> {
        let me = Rc::new_cyclic(|me| Self {
            me: me.clone(),
            ref_count: Cell::new(0),
            f20: Cell::new(1),
            win: RefCell::new(None),
            budget: RefCell::new(None),
            ordinance_income_monthly: Cell::new(0),
            ordinance_income_yearly: Cell::new(0),
            residential_monthly: Cell::new(0),
            residential_yearly: Cell::new(0),
            commercial_monthly: Cell::new(0),
            commercial_yearly: Cell::new(0),
            industrial_monthly: Cell::new(0),
            industrial_yearly: Cell::new(0),
        });
        let w = create_window_from_script(SCRIPT_INSTANCE, WINDOW_ID);
        *me.win.borrow_mut() = w.clone();
        if let Some(w) = w {
            let proc_: Rc<dyn WinProcInterface> = me.clone();
            av_win::controls::r#gen::as_win_gen(&*w).expect("cIGZWinGen").set_win_proc(Some(proc_));
        }
        me
    }

    /// Releases the two held references, the first one before the second.
    pub fn destroy(&self) {
        drop(self.budget.borrow_mut().take());
        drop(self.win.borrow_mut().take());
    }

    /// Returns this object with an added reference for the message-target-2 IID `0x452294aa`, the window-proc IID `0x22e85d8e`, and the base unknown interface (ID 1). Each successful answer adds a reference.
    pub fn query_interface(&self, iid: u32) -> Option<Rc<Self>> {
        if iid == IID_IGZMESSAGETARGET2 || iid == IID_IGZWINPROC || iid == IID_IGZUNKNOWN {
            self.add_ref();
            return self.me.upgrade();
        }
        None
    }

    /// Increments the reference count.
    pub fn add_ref(&self) -> u32 {
        let v = self.ref_count.get().wrapping_add(1);
        self.ref_count.set(v);
        v
    }

    /// Decrements the reference count; the memory is freed by the `Rc`, not here.
    pub fn release(&self) -> u32 {
        let v = self.ref_count.get().saturating_sub(1);
        self.ref_count.set(v);
        v
    }

    /// Reports every message as handled by returning `true`.
    pub fn do_message(&self, _msg: &framework::message2::MessageRef) -> bool {
        true
    }

    fn dialog_win(&self) -> WinRef {
        self.win.borrow().clone().expect("this+0x28 null (the original does not test)")
    }

    fn budget_or_panic(&self) -> Rc<dyn BudgetSimulatorInterface> {
        self.budget.borrow().clone().expect("this+0x30 null (the original does not test)")
    }

    /// Looks up the child window with the given ID, and if it is a text control, sets its caption to the money-formatted `amount`.
    pub fn set_formatted_amount_in_text_control(&self, id: u32, amount: i64) {
        let w = self.dialog_win();
        let Some(child) = w.get_child_window_from_id(id) else { return };
        if let Some(text) = query_text(&*child) {
            let s = make_money_string(amount);
            text.set_caption(s.as_str());
        }
    }

    pub fn recalculate_totals(&self) {
        let budget = self.budget.borrow().clone();
        let monthly = self
            .residential_monthly
            .get()
            .wrapping_add(self.ordinance_income_monthly.get())
            .wrapping_add(self.commercial_monthly.get())
            .wrapping_add(self.industrial_monthly.get());
        if let Some(b) = &budget {
            b.set_total_monthly_income(monthly);
        }
        self.set_formatted_amount_in_text_control(50, monthly);
        let yearly = (monthly << 2).wrapping_mul(3);
        let budget = self.budget.borrow().clone();
        if let Some(b) = &budget {
            b.set_total_yearly_income(yearly);
        }
        self.set_formatted_amount_in_text_control(51, yearly);
        let budget = self.budget.borrow().clone();
        let monthly_net = budget.as_ref().map_or(0, |b| {
            let inc = b.get_total_monthly_income();
            inc.wrapping_sub(b.get_total_monthly_expense())
        });
        self.set_formatted_amount_in_text_control(54, monthly_net);
        let budget = self.budget.borrow().clone();
        let yearly_net = budget.as_ref().map_or(0, |b| {
            let inc = b.get_total_yearly_income();
            inc.wrapping_sub(b.get_total_yearly_expense())
        });
        self.set_formatted_amount_in_text_control(55, yearly_net);
        let budget = self.budget.borrow().clone();
        let total_net_funds = budget.as_ref().map_or(0, |b| b.get_total_funds().wrapping_add(yearly_net));
        self.set_formatted_amount_in_text_control(57, total_net_funds);
    }

    pub fn set_info_per_tax_type(&self, tax_type: i32) {
        let (yearly_id, spinner_id, monthly_id) = match tax_type {
            4 => (24u32, 1282u32, 23u32),
            10 => (32, 1283, 25),
            1 => (22, 1281, 21),
            _ => return,
        };
        let w = self.dialog_win();
        let budget = self.budget_or_panic();
        let rate = budget.get_tax_rate(tax_type);
        if let Some(child) = w.get_child_window_from_id(spinner_id)
            && let Some(sp) = as_spinner(&*child)
        {
            // cvttss2si %rsi: 64 bits, SetValue(int) reads esi.
            WinSpinnerInterface::set_value(sp, cvttss2si64(rate).trunc::<i32>());
        }
        let wa = budget.get_weighted_assessed_tax_value(tax_type);
        self.set_formatted_amount_in_text_control(monthly_id, cvttss2si64(wa.to_f32_lossy() * rate / 100.0f32));
        let wa = self.budget_or_panic().get_weighted_assessed_tax_value(tax_type);
        self.set_formatted_amount_in_text_control(
            yearly_id,
            cvttss2si64(wa.to_f32_lossy() * rate / 100.0f32 * 12.0f32),
        );
        self.recalculate_totals();
    }

    pub fn init_dialog(&self) {
        for c in [
            &self.industrial_yearly,
            &self.industrial_monthly,
            &self.commercial_yearly,
            &self.commercial_monthly,
            &self.residential_yearly,
            &self.residential_monthly,
            &self.ordinance_income_yearly,
            &self.ordinance_income_monthly,
        ] {
            c.set(0);
        }
        self.set_info_per_tax_type(1);
        self.set_info_per_tax_type(4);
        self.set_info_per_tax_type(10);
        let budget = self.budget.borrow().clone();
        let yearly_expense = match &budget {
            None => {
                self.set_formatted_amount_in_text_control(56, 0);
                self.set_formatted_amount_in_text_control(52, 0);
                0
            }
            Some(b) => {
                self.set_formatted_amount_in_text_control(56, b.get_total_funds());
                self.set_formatted_amount_in_text_control(52, b.get_total_monthly_expense());
                b.get_total_yearly_expense()
            }
        };
        self.set_formatted_amount_in_text_control(53, yearly_expense);
        if let Some(ord) = ctx().try_ordinance_sim() {
            let ordinance_monthly = ord.get_ordinance_monthly_income();
            self.ordinance_income_monthly.set(ordinance_monthly);
            self.ordinance_income_yearly.set((ordinance_monthly << 2).wrapping_mul(3));
        }
        self.set_formatted_amount_in_text_control(33, self.ordinance_income_monthly.get());
        self.set_formatted_amount_in_text_control(34, self.ordinance_income_yearly.get());
        self.recalculate_totals();
    }

    /// Takes a temporary reference, asks the window manager to destroy this dialog's window, then releases the two held references and its own temporary reference.
    pub fn end_dialog(&self) {
        self.add_ref();
        let w = self.dialog_win();
        if let Some(wm) = w.get_window_manager() {
            wm.destroy_window(&w);
        }
        drop(self.budget.borrow_mut().take());
        drop(self.win.borrow_mut().take());
        self.release();
    }

    pub fn set_info_per_spinner(&self, id: u32) {
        let w = self.dialog_win();
        let child = w.get_child_window_from_id(id).expect("GetChildWindowFromID null (the original does not test)");
        let Some(sp) = as_spinner(&*child) else { return };
        // movl %eax, %r13d: the unsigned value, zero-extended.
        let value = i64::from(WinSpinnerInterface::get_value(sp).cast_unsigned());
        let idx = id.wrapping_sub(SPINNER_FIRST);
        if idx >= 3 {
            return;
        }
        let idx = idx as usize;
        let tax_type = TAX_TYPES[idx];
        let budget = self.budget_or_panic();
        budget.set_tax_rate(tax_type, value.to_f32_lossy());
        let wa = self.budget_or_panic().get_weighted_assessed_tax_value(tax_type);
        let monthly = wa.wrapping_mul(value) / 1200;
        [&self.residential_monthly, &self.commercial_monthly, &self.industrial_monthly][idx].set(monthly);
        self.set_formatted_amount_in_text_control((idx.trunc::<u32>()) * 2 + 21, monthly);
        let wa = self.budget_or_panic().get_weighted_assessed_tax_value(tax_type);
        let yearly = wa.wrapping_mul(value) / 100;
        [&self.residential_yearly, &self.commercial_yearly, &self.industrial_yearly][idx].set(yearly);
        self.set_formatted_amount_in_text_control(YEARLY_TEXT_IDS[idx], yearly);
        self.recalculate_totals();
    }
}

impl WinProcInterface for BudgetUIIncomeWinProc {
    fn query_interface(&self, iid: u32) -> bool {
        iid == IID_IGZMESSAGETARGET2 || iid == IID_IGZWINPROC || iid == IID_IGZUNKNOWN
    }

    fn do_win_proc_message(&self, win: &dyn WinInterface, msg: &mut Message) -> bool {
        let w = self.dialog_win();
        if !av_win::win::same(&w, win) {
            return false;
        }
        match msg.msg_type {
            WIN_MSG_DIALOG_INIT => {
                let child =
                    w.get_child_window_from_id(HIDDEN_CHILD_ID).expect("child 258 (the original does not test)");
                child.set_flag(2, false);
                let city = ctx().city();
                let b = city.get_budget_simulator();
                *self.budget.borrow_mut() = b;
                self.init_dialog();
                false
            }
            WIN_MSG_COMMAND => {
                if msg.p1 != WIN_CMD_BUTTON {
                    return false;
                }
                if msg.p2 == BUTTON_SWITCH {
                    send_budget_message(SWITCH_DATA1);
                } else if msg.p2 != BUTTON_CLOSE {
                    return false;
                }
                self.end_dialog();
                true
            }
            WIN_MSG_SPINNER_CHANGED => {
                if msg.p1.wrapping_sub(u64::from(SPINNER_FIRST)) <= 2 {
                    self.set_info_per_spinner(msg.p1.trunc::<u32>());
                }
                false
            }
            _ => false,
        }
    }
}

impl Drop for BudgetUIIncomeWinProc {
    /// Releases the first held reference before the second.
    fn drop(&mut self) {
        self.destroy();
    }
}
