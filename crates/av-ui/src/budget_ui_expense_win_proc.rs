//! The budget's expense dialog: one slider per department (7 rows of department info), the monthly and annual values, the ordinance expense and the totals.
//! The department info table is thread-local rather than process-global, since the dialogs only run on the game thread.
//! The reference count is kept in `ref_count`; the memory itself is owned by the `Rc`.
//! Unused return values are omitted, so these functions return `()`.

use av_iface::prelude::ctx;
use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

use av_iface::*;
use av_win::controls::slider::as_slider;
use av_win::controls::text::query_text;
use av_win::message::Message;
use av_win::win::{WinInterface, WinProcInterface, WinRef};
use framework::cast::*;

use crate::budget_ui_win_proc::{
    WIN_CMD_BUTTON, WIN_MSG_COMMAND, WIN_MSG_DIALOG_INIT, create_window_from_script, cvttss2si32, cvttss2si64,
    make_money_string, send_budget_message,
};

/// Answers the same interface IDs as the income dialog.
pub const IID_IGZMESSAGETARGET2: u32 = 0x4522_94aa;
pub const IID_IGZWINPROC: u32 = 0x22e8_5d8e;
pub const IID_IGZUNKNOWN: u32 = 0x0000_0001;
/// Script instance ID, also used as the ID given to the window.
pub const SCRIPT_INSTANCE: u32 = 0x691a_0fb4;
pub const WINDOW_ID: u32 = 0x1000_0000;
/// p1 of the slider command (0x887113a3).
pub const WIN_CMD_SLIDER: u64 = 0x8871_13a3;
/// Buttons: 258 (sends 0xc92230ee and closes) and 273 (closes). Both save first.
pub const BUTTON_SWITCH: u64 = 258;
pub const BUTTON_CLOSE: u64 = 273;
pub const SWITCH_DATA1: u32 = 0xc922_30ee;
/// Child hidden in `InitDialog` (SetFlag(2, false), ID 257).
pub const HIDDEN_CHILD_ID: u32 = 257;

/// One department row, occupying 0x28 (40) bytes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct UIDepartmentInfo {
    /// The department ID in the budget simulator.
    pub department_id: u32,
    /// The ID of the slider.
    pub slider_id: u32,
    /// IDs of the monthly and annual texts.
    pub monthly_text_id: u32,
    pub yearly_text_id: u32,
    /// Percentual (inteiro).
    pub percent: u32,
    /// The monthly value.
    pub amount: i64,
    /// Changed by the slider.
    pub changed: u8,
}

const fn dept(department_id: u32, slider_id: u32, monthly_text_id: u32, yearly_text_id: u32) -> UIDepartmentInfo {
    UIDepartmentInfo { department_id, slider_id, monthly_text_id, yearly_text_id, percent: 0, amount: 0, changed: 0 }
}

/// Initial values for the seven department rows.
pub const DEPARTMENT_INFO_INITIAL: [UIDepartmentInfo; 7] = [
    dept(0x0918_8f4c, 0x301, 0x215, 0x216),
    dept(0x0918_8f42, 0x302, 0x217, 0x218),
    dept(0xa296_3983, 0x303, 0x219, 0x220),
    dept(0x28f5_5a9f, 0x304, 0x221, 0x222),
    dept(0x8910_bc8a, 0x305, 0x223, 0x224),
    dept(0xc921_ceea, 0x306, 0x225, 0x226),
    dept(0xc921_ceeb, 0x307, 0x227, 0x228),
];

thread_local! {
    pub static DEPARTMENT_INFO: RefCell<[UIDepartmentInfo; 7]> = const { RefCell::new(DEPARTMENT_INFO_INITIAL) };
}

fn dept_get(i: usize) -> UIDepartmentInfo {
    DEPARTMENT_INFO.with(|d| d.borrow()[i])
}

fn dept_set(i: usize, v: UIDepartmentInfo) {
    DEPARTMENT_INFO.with(|d| d.borrow_mut()[i] = v);
}

/// BudgetUIExpenseWinProc (sizeof 0x40).
pub struct BudgetUIExpenseWinProc {
    me: Weak<BudgetUIExpenseWinProc>,
    /// The reference count of the base object.
    pub ref_count: Cell<u32>,
    /// The dialog window.
    pub win: RefCell<Option<WinRef>>,
    /// The budget simulator.
    pub budget: RefCell<Option<Rc<dyn BudgetSimulatorInterface>>>,
    /// Set to 1 in the constructor; nothing reads it.
    pub flag_30: Cell<u8>,
    /// Monthly expense of the ordinances.
    pub ordinance_monthly_expense: Cell<i64>,
}

impl BudgetUIExpenseWinProc {
    /// Constructs the window proc and returns it behind an `Rc`.
    pub fn new() -> Rc<Self> {
        let me = Rc::new_cyclic(|me| Self {
            me: me.clone(),
            ref_count: Cell::new(0),
            win: RefCell::new(None),
            budget: RefCell::new(None),
            flag_30: Cell::new(1),
            ordinance_monthly_expense: Cell::new(0),
        });
        let w = create_window_from_script(SCRIPT_INSTANCE, WINDOW_ID);
        *me.win.borrow_mut() = w.clone();
        if let Some(w) = w {
            let proc_: Rc<dyn WinProcInterface> = me.clone();
            av_win::controls::r#gen::as_win_gen(&*w).expect("cIGZWinGen").set_win_proc(Some(proc_));
        }
        me
    }

    /// Releases the two held references, in a fixed order.
    pub fn destroy(&self) {
        drop(self.budget.borrow_mut().take());
        drop(self.win.borrow_mut().take());
    }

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

    /// Decrements the reference count.
    pub fn release(&self) -> u32 {
        let v = self.ref_count.get().saturating_sub(1);
        self.ref_count.set(v);
        v
    }

    /// Always returns `true`.
    pub fn do_message(&self, _msg: &framework::message2::MessageRef) -> bool {
        true
    }

    fn dialog_win(&self) -> WinRef {
        self.win.borrow().clone().expect("this+0x20 null (the original does not test)")
    }

    fn budget_or_panic(&self) -> Rc<dyn BudgetSimulatorInterface> {
        self.budget.borrow().clone().expect("this+0x28 null (the original does not test)")
    }

    /// Sets the text control with the given ID to the formatted amount, using the same logic as the income dialog's version.
    pub fn set_formatted_amount_in_text_control(&self, id: u32, amount: i64) {
        let w = self.dialog_win();
        let Some(child) = w.get_child_window_from_id(id) else { return };
        if let Some(text) = query_text(&*child) {
            let s = make_money_string(amount);
            text.set_caption(s.as_str());
        }
    }

    /// Recalculates the totals shown in the dialog.
    pub fn recalculate_totals(&self) {
        let mut sum: i64 = 0;
        for i in 0..7 {
            sum = sum.wrapping_add(dept_get(i).amount);
        }
        let monthly = sum.wrapping_add(self.ordinance_monthly_expense.get());
        let yearly = monthly.wrapping_mul(4).wrapping_mul(3);
        self.set_formatted_amount_in_text_control(578, monthly);
        self.set_formatted_amount_in_text_control(579, yearly);
        let b = self.budget.borrow().clone();
        let monthly_income_diff = b.as_ref().map_or(0, |b| b.get_total_monthly_income().wrapping_sub(monthly));
        self.set_formatted_amount_in_text_control(580, monthly_income_diff);
        let b = self.budget.borrow().clone();
        let yearly_income_diff = b.as_ref().map_or(0, |b| b.get_total_yearly_income().wrapping_sub(yearly));
        self.set_formatted_amount_in_text_control(581, yearly_income_diff);
        let b = self.budget.borrow().clone();
        let total_funds_after = b.as_ref().map_or(0, |b| b.get_total_funds().wrapping_add(yearly_income_diff));
        self.set_formatted_amount_in_text_control(583, total_funds_after);
    }

    /// Shows the given department's values in the dialog.
    pub fn display_department_info(&self, info: &UIDepartmentInfo) {
        // Asks the budget simulator for the department budget; the result is not used.
        let _ = self.budget_or_panic().get_department_budget(info.department_id);
        let w = self.dialog_win();
        if let Some(child) = w.get_child_window_from_id(info.slider_id)
            && let Some(sl) = as_slider(&*child)
        {
            sl.set_value(info.percent.cast_signed());
        }
        self.set_formatted_amount_in_text_control(info.monthly_text_id, info.amount);
        self.set_formatted_amount_in_text_control(info.yearly_text_id, (info.amount << 2).wrapping_mul(3));
        self.recalculate_totals();
    }

    /// Initialises the dialog's controls when it opens.
    pub fn init_dialog(&self) {
        let city = ctx().city();
        *self.budget.borrow_mut() = city.get_budget_simulator();
        let ord = ctx().ordinance_sim();
        self.ordinance_monthly_expense.set(ord.get_ordinance_monthly_expense());
        for i in 0..7 {
            let mut d = dept_get(i);
            let dep = self
                .budget_or_panic()
                .get_department_budget(d.department_id)
                .expect("GetDepartmentBudget null (the original does not test)");
            let ideal = dep.get_ideal_monthly_funding();
            let pct = dep.get_funding_percentage().0;
            d.changed = 0;
            // Scales the fraction by 100 and truncates it toward zero to a whole number, stored as an unsigned value.
            d.percent = cvttss2si32(pct * 100.0f32).cast_unsigned();
            // cvtsi2ss 64 bits; mulss; cvttss2si 64 bits.
            d.amount = cvttss2si64(ideal.to_f32_lossy() * pct);
            dept_set(i, d);
            self.display_department_info(&d);
        }
        let b = self.budget.borrow().clone();
        let yearly_income = match &b {
            None => {
                self.set_formatted_amount_in_text_control(582, 0);
                self.set_formatted_amount_in_text_control(576, 0);
                0
            }
            Some(b) => {
                self.set_formatted_amount_in_text_control(582, b.get_total_funds());
                self.set_formatted_amount_in_text_control(576, b.get_total_monthly_income());
                b.get_total_yearly_income()
            }
        };
        self.set_formatted_amount_in_text_control(577, yearly_income);
        self.set_formatted_amount_in_text_control(553, self.ordinance_monthly_expense.get());
        self.set_formatted_amount_in_text_control(560, (self.ordinance_monthly_expense.get() << 2).wrapping_mul(3));
        self.recalculate_totals();
        let w = self.dialog_win();
        let child = w.get_child_window_from_id(HIDDEN_CHILD_ID).expect("child 257 (the original does not test)");
        child.set_flag(2, false);
    }

    /// Writes the edited values back.
    pub fn save_changes(&self) {
        let mut sum: i64 = 0;
        for i in 0..7 {
            let d = dept_get(i);
            sum = sum.wrapping_add(d.amount);
            if d.changed != 0
                && let Some(dep) = self.budget_or_panic().get_department_budget(d.department_id)
            {
                // Converts the signed 32-bit percent to a float fraction by multiplying by 0.01.
                let p = Percentage(d.percent.cast_signed().to_f32_lossy() * 0.01f32);
                dep.set_funding_percentage(&p, 0);
            }
        }
        let Some(b) = self.budget.borrow().clone() else { return };
        let total_monthly = sum.wrapping_add(self.ordinance_monthly_expense.get());
        b.set_total_monthly_expense(total_monthly);
        b.set_total_yearly_expense((total_monthly << 2).wrapping_mul(3));
    }

    /// Closes the dialog.
    pub fn end_dialog(&self) {
        self.add_ref();
        let w = self.dialog_win();
        if let Some(wm) = w.get_window_manager() {
            wm.destroy_window(&w);
        }
        drop(self.win.borrow_mut().take());
        drop(self.budget.borrow_mut().take());
        self.release();
    }

    /// Sets the department info for the given slider, using the first of the seven rows bound to that slider.
    pub fn set_info_per_slider(&self, id: u32) {
        let w = self.dialog_win();
        let child = w.get_child_window_from_id(id).expect("GetChildWindowFromID null (the original does not test)");
        let Some(sl) = as_slider(&*child) else { return };
        let value = sl.get_value().cast_unsigned();
        for i in 0..7 {
            let mut d = dept_get(i);
            if d.slider_id != id {
                continue;
            }
            let Some(dep) = self.budget_or_panic().get_department_budget(d.department_id) else { return };
            d.changed = 1;
            d.percent = value;
            dept_set(i, d);
            let ideal = dep.get_ideal_monthly_funding();
            d.amount = ideal.wrapping_mul(i64::from(value)) / 100;
            dept_set(i, d);
            self.set_formatted_amount_in_text_control(d.monthly_text_id, d.amount);
            self.set_formatted_amount_in_text_control(d.yearly_text_id, (d.amount << 2).wrapping_mul(3));
            self.recalculate_totals();
            return;
        }
    }
}

impl WinProcInterface for BudgetUIExpenseWinProc {
    fn query_interface(&self, iid: u32) -> bool {
        iid == IID_IGZMESSAGETARGET2 || iid == IID_IGZWINPROC || iid == IID_IGZUNKNOWN
    }

    /// Handles a window message delivered to this dialog.
    fn do_win_proc_message(&self, win: &dyn WinInterface, msg: &mut Message) -> bool {
        let w = self.dialog_win();
        if !av_win::win::same(&w, win) {
            return false;
        }
        if msg.msg_type == WIN_MSG_DIALOG_INIT {
            self.init_dialog();
            return false;
        }
        if msg.msg_type != WIN_MSG_COMMAND {
            return false;
        }
        if msg.p1 != WIN_CMD_BUTTON {
            if msg.p1 != WIN_CMD_SLIDER {
                return false;
            }
            self.set_info_per_slider(msg.p2.trunc::<u32>());
            return false;
        }
        if msg.p2 == BUTTON_SWITCH {
            send_budget_message(SWITCH_DATA1);
        } else if msg.p2 != BUTTON_CLOSE {
            return false;
        }
        self.save_changes();
        self.end_dialog();
        true
    }
}

impl Drop for BudgetUIExpenseWinProc {
    /// Releases the held references, in the same order as `destroy`.
    fn drop(&mut self) {
        self.destroy();
    }
}
