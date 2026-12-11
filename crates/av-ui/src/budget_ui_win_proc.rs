//! Static setup only builds shared header constants (kPercentageZero/OneHundred, `L::k_zero/k_one`) and 22 string constants `kTutorial*`, which are cleaned up at exit.
//! The budget window procedures never read these. The same header constants are already ported in av_advisors.
//! The services the two budget dialogs need from outside the object are also set up here: the UI script used by `create_window_from_script` and the language utility used by `make_money_string`.
//! They are not looked up through the framework on each call. They are installed once by [`set_services`], the same way `win_catalog_view` in av_advisors takes its `LanguageUtility`.

use av_iface::msg::{self, MessageId, MessageServer2Ext as _, Subscriptions, match_msg, subscriptions};
use av_iface::prelude::ctx;
use std::cell::RefCell;
use std::rc::Rc;

use av_iface::*;
use av_win::win::WinRef;

/// The string constants, in construction order, from `kTutorialTaskTableName` through `kTutorialCSIName`.
/// Same header and values as the advisor UI module's static setup.
/// Checked against a recorded init run (the `statics` line of `tests/fixtures/r4_o0_11.expected`).
pub const BUDGET_UI_STATICS: [&str; 22] = [
    "tutorialtasks",
    "instruction_msg",
    "try_again_msg",
    "congratulation_msg",
    "task_action",
    "function_index",
    "startX",
    "startZ",
    "endX",
    "endZ",
    "target_buttons",
    "target_guid",
    "extraData",
    "zoomLevel",
    "cameraX",
    "cameraZ",
    "decal_color",
    "selection_yellow",
    "window_offsetX",
    "window_offsetY",
    "no_edge_scroll",
    "csi",
];

/// Creates the window from the script with key {0, 0x96a006b0, instance} and the given id, then queries it for the window-generator interface (0x5386d516).
/// The window is returned directly as a `WinRef`, and its window interface is itself, so no separate step is needed.
pub(crate) fn create_window_from_script(instance: u32, id: u32) -> Option<WinRef> {
    let key = PersistResourceKey { type_id: 0, group_id: 0x96a0_06b0, instance_id: instance };
    let w = ::av_lib::utility::game_create_window_from_script(&key, None, id)?;
    av_win::controls::r#gen::as_win_gen(&*w)?;
    Some(w)
}

/// Formats a money amount as a string using the installed language utility.
pub(crate) fn make_money_string(value: i64) -> EngineString {
    ::av_lib::utility::make_money_string(value)
}

pub(crate) use framework::x86::cvttss2si64;

pub(crate) use framework::x86::cvttss2si as cvttss2si32;

/// Sends the budget-window message with `data1` as its window id, as the two `DoWinProcMessage`
/// handlers do. The message service is not tested for null.
pub(crate) fn send_budget_message(window_id: u32) {
    let ms2: Rc<dyn framework::message2::MessageServer2Interface> = ctx().ms2();
    ms2.send(&msg::BudgetWindow { window_id });
}

/// Type of the message the dialogs send on closing with the switch button.
pub const MSG_BUDGET_WINDOW: u32 = <msg::BudgetWindow as MessageId>::ID;
/// Message of the ready dialog (0xa2bf8ad5, `DoWinProcMessage`).
pub const WIN_MSG_DIALOG_INIT: u32 = 0xa2bf_8ad5;
/// Message command (3) and the button p1 (0x287259f6).
pub const WIN_MSG_COMMAND: u32 = 3;
pub const WIN_CMD_BUTTON: u64 = 0x2872_59f6;

// Budget dialog window procedure.
// The reference count lives in `ref_count`; the `Rc` owns the memory.
// The dialog's window generator is the `WinRef` itself, which is already the window interface.
// Return values that nothing uses are `()`.

use framework::cast::*;
use std::rc::Weak;

/// Interface query: answers the message-target-2, window-proc and unknown interfaces.
pub const IID_IGZMESSAGETARGET2: u32 = 0x4522_94aa;
pub const IID_IGZWINPROC: u32 = 0x22e8_5d8e;
pub const IID_IGZUNKNOWN: u32 = 0x0000_0001;

/// Group of the balance sheet's cSLStrings (`InitBalanceSheet`, `cSLString(0x6a3ff01c, instance, true)`).
pub const BALANCE_STRING_GROUP: u32 = 0x6a3f_f01c;
/// Balance sheet child windows that receive a caption, in order.
/// The first 14 always; the last 4 only if window 0xaa3ad200 exists.
pub const BALANCE_CAPTION_IDS: [u32; 18] = [
    0xaa3a_c108,
    0xaa3a_c109,
    0xaa3a_c104,
    0xaa3a_c10a,
    0xaa3a_c105,
    0xaa3a_c10b,
    0xaa3a_c106,
    0xaa3a_c10c,
    0xaa3a_c107,
    0xaa3a_c10d,
    0xaa3a_d120,
    0xaa3a_d121,
    0xaa3a_d122,
    0xaa3a_d123,
    0xaa3a_d200,
    0xaa3a_d201,
    0xaa3a_d202,
    0xaa3a_d203,
];
/// Instances of the cSLStrings with `balance_sheet_mode` == 0 (`InitBalanceSheet`, the `v4 ==
/// 0` branch).
pub const BALANCE_STRINGS_0: [u32; 18] = [
    0x0a56_9e48,
    0x0a56_9e48,
    0x4a56_9ef8,
    0x4a56_9ef8,
    0xaa56_90b0,
    0xaa56_90b0,
    0x4a56_9f44,
    0x4a56_9f44,
    0xca56_9fa8,
    0xca56_9fa8,
    0xaa56_90b0,
    0xca56_9b75,
    0x4a56_9f44,
    0xca56_9b75,
    0xaa56_90b0,
    0xca56_9b75,
    0x4a56_9f44,
    0xca56_9b75,
];
/// Instances of the cSLStrings with `balance_sheet_mode` != 0 (`InitBalanceSheet`, the `else`
/// branch).
pub const BALANCE_STRINGS_1: [u32; 18] = [
    0x6a56_9ffd,
    0x6a56_9ffd,
    0x4a56_9ef8,
    0x4a56_9ef8,
    0xaa56_9dcd,
    0xaa56_9dcd,
    0xaa56_a0f8,
    0xaa56_a0f8,
    0x4a56_a15b,
    0x4a56_a15b,
    0xaa56_9dcd,
    0x0a56_9c81,
    0xaa56_a0f8,
    0x0a56_9c81,
    0xaa56_9dcd,
    0x0a56_9c81,
    0xaa56_a0f8,
    0x0a56_9c81,
];
/// Child windows hidden (visibility flag cleared) by `hide_window`, in order.
pub const HIDE_WINDOW_IDS: [u32; 4] = [0xaa3a_c001, 0xaa3a_c000, 0xaa3a_c002, LOAN_WINDOW_ID];
/// Taxes window (`CancelTaxesWindow`) and loan window (`RemoveLoanWindow`).
pub const TAXES_WINDOW_ID: u32 = 0xaa3a_c002;
pub const LOAN_WINDOW_ID: u32 = 0xca4c_332d;
/// Group IDs read from the budget simulator by `calculate_values`.
pub const GROUP_A: u32 = 0xaa36_9059;
pub const GROUP_B: u32 = 0x0a5a_72d1;
pub const GROUP_C1: u32 = 0xea59_7195;
pub const GROUP_C2: u32 = 0xea35_7ecb;
pub const GROUP_D: u32 = 0x4a35_7eaf;
pub const GROUP_E: u32 = 0x6a35_7b96;
pub const GROUP_F: u32 = 0x4a35_7b40;
pub const GROUP_G: u32 = 0x6a35_7b7f;

/// IID of WinTextEditInterface (`GetChildAs` of `DisplayTaxesWindow`, 0x231a1c57).
pub const IID_IGZWINTEXTEDIT: u32 = 0x231a_1c57;

/// Tax rate in tenths, rounded as `display_taxes_window` does: scale by 10, round by adding 12582912.0 and reading the bits, then add 0xb4c00000 (u32).
pub fn tax_rate_tenths(rate: f32) -> u32 {
    let x = rate * 10.0f32 + 12_582_912.0f32;
    x.to_bits().wrapping_add(0xb4c0_0000)
}

/// The 37 64-bit values in `values` (`CalculateValues` writes, `UpdateBalanceSheetInfo` reads).
pub const VALUES_BASE: usize = 0x50;
pub const VALUES_LEN: usize = (0x178 - 0x50) / 8;

/// Plain-data state of the budget dialog (everything except the window and object handles).
#[derive(Clone, Debug, PartialEq)]
pub struct BudgetUiState {
    /// The refcount of the Unknown.
    pub ref_count: u32,
    /// The balance sheet's values (index = (offset - 0x50) / 8).
    pub values: [i64; VALUES_LEN],
    /// The 12 rates shown in the taxes window.
    pub tax_rates: [f32; 12],
    /// The first visible loan row, the loan row count, and the start of the loans taken (loan
    /// window; `TakePendingLoans` uses `loan_count` and `loan_taken_start`).
    pub loan_first_visible: u32,
    pub loan_count: u32,
    pub loan_taken_start: u32,
    /// The value already requested in the loan window (`DisplayLoanWindow` zeroes it).
    pub loan_requested: u32,
    /// The loan spinner's value (`GetBondIncrement` in `DisplayLoanWindow`).
    pub loan_spinner_value: i32,
    /// Whether the expanded balance sheet is open (`UpdateBalanceSheetInfo`: false = the summary one).
    pub balance_sheet_page: bool,
    /// Balance sheet mode (0 or not: `InitBalanceSheet` chooses the captions).
    pub balance_sheet_mode: i32,
    /// Whether the dialog is registered for messages.
    pub notifications_registered: bool,
    /// Whether the dialog is visible (ShowWindow/HideWindow).
    pub visible: bool,
    /// Whether the dialog needs an update (Update/DoMessage).
    pub needs_update: bool,
}

const _: fn() = || {
    fn ok<T: Send + Sync>() {}
    ok::<BudgetUiState>();
};

impl Default for BudgetUiState {
    fn default() -> Self {
        Self {
            ref_count: 0,
            values: [0; VALUES_LEN],
            tax_rates: [0.0; 12],
            loan_first_visible: 0,
            loan_count: 0,
            loan_taken_start: 0,
            loan_requested: 0,
            loan_spinner_value: 0,
            balance_sheet_page: false,
            balance_sheet_mode: 0,
            notifications_registered: false,
            visible: false,
            needs_update: false,
        }
    }
}

/// BudgetUIWinProc.
pub struct BudgetUIWinProc {
    me: Weak<BudgetUIWinProc>,
    /// Plain-data state; never borrowed across a window, simulator or message call.
    pub st: RefCell<BudgetUiState>,
    /// The dialog's window.
    pub win: RefCell<Option<WinRef>>,
    /// The budget simulator.
    pub budget: RefCell<Option<Rc<dyn BudgetSimulatorInterface>>>,
    /// The sub-budget window (`DoSubBudgetWindow`).
    pub sub_budget: RefCell<Option<Rc<crate::sub_budget_window::SubBudgetWindow>>>,
    /// The pending loans (`TakePendingLoans` reads the amount of each).
    pub pending_loans: RefCell<Vec<BudgetSimulator_LoanInfo>>,
}

impl BudgetUIWinProc {
    /// The object with its fields zeroed as the constructor leaves them.
    /// The constructor that builds the script window is handled elsewhere.
    pub fn zeroed() -> Rc<Self> {
        Rc::new_cyclic(|me| Self {
            me: me.clone(),
            st: RefCell::new(BudgetUiState::default()),
            win: RefCell::new(None),
            budget: RefCell::new(None),
            sub_budget: RefCell::new(None),
            pending_loans: RefCell::new(Vec::new()),
        })
    }

    /// The 64-bit value at `this+off` (0x50 <= off < 0x178).
    pub fn value(&self, off: usize) -> i64 {
        self.st.borrow().values[(off - VALUES_BASE) / 8]
    }

    fn set_value(&self, off: usize, v: i64) {
        self.st.borrow_mut().values[(off - VALUES_BASE) / 8] = v;
    }

    /// `v` and `(v << 2) * 3` (monthly and annual) at `off` and `off2`.
    fn set_value12(&self, off: usize, off2: usize, v: i64) {
        self.set_value(off, v);
        self.set_value(off2, (v << 2).wrapping_mul(3));
    }

    /// Interface query by IID.
    pub fn query_interface(&self, iid: u32) -> Option<Rc<Self>> {
        if iid == IID_IGZMESSAGETARGET2 || iid == IID_IGZWINPROC || iid == IID_IGZUNKNOWN {
            self.add_ref();
            return self.me.upgrade();
        }
        None
    }

    /// Increments the reference count.
    pub fn add_ref(&self) -> u32 {
        let v = self.st.borrow().ref_count.wrapping_add(1);
        self.st.borrow_mut().ref_count = v;
        v
    }

    /// Decrements the reference count.
    pub fn release(&self) -> u32 {
        let v = self.st.borrow().ref_count.saturating_sub(1);
        self.st.borrow_mut().ref_count = v;
        v
    }

    /// Whether the dialog is visible: reads the `visible` flag.
    pub fn is_visible(&self) -> bool {
        self.st.borrow().visible
    }

    /// If the `visible` flag is set, sets `needs_update`.
    pub fn update(&self) {
        if self.st.borrow().visible {
            self.st.borrow_mut().needs_update = true;
        }
    }

    /// `f20->AsWin()->GetParentWin()`; the original tests neither of the two.
    fn dialog_parent(&self) -> WinRef {
        let w = self.win.borrow().clone().expect("this+0x20 null (the original does not test)");
        w.get_parent_win().expect("GetParentWin null (the original does not test)")
    }

    /// `GetChildWindowFromIDRecursive(id)` without a null test, as in the original.
    fn child(parent: &WinRef, id: u32) -> WinRef {
        parent.get_child_window_from_id_recursive(id).expect("child null (the original does not test)")
    }

    /// Posts message 15 to the window through the window manager. Unlike the original game,
    /// without a window manager (only in tests) the message is not sent; the original does not test.
    fn post_close(w: &WinRef) {
        if let Some(wm) = av_win::services::wm() {
            wm.win_msg_post(15, w.win().handle(), 0);
        }
    }

    /// Fills in the balance sheet captions, loaded from string resource 0x6a3ff01c for this instance.
    pub fn init_balance_sheet(&self) {
        self.init_balance_sheet_with(&mut |group, instance| {
            ::av_lib::sl_string::SLString::from_ids(group, instance, true).string.as_str().to_string()
        });
    }

    /// Body of `init_balance_sheet` with the string loader passed in; tests pass a stub loader.
    /// Order: find the child, build its string, set its caption.
    /// Only window 0xaa3ad200 is tested; the other children are not.
    pub fn init_balance_sheet_with(&self, load: &mut dyn FnMut(u32, u32) -> String) {
        let parent = self.dialog_parent();
        let strings = if self.st.borrow().balance_sheet_mode == 0 { &BALANCE_STRINGS_0 } else { &BALANCE_STRINGS_1 };
        for i in 0..18 {
            if i == 14 && parent.get_child_window_from_id_recursive(BALANCE_CAPTION_IDS[14]).is_none() {
                return;
            }
            let c = Self::child(&parent, BALANCE_CAPTION_IDS[i]);
            let s = load(BALANCE_STRING_GROUP, strings[i]);
            c.set_caption(&s);
        }
    }

    /// Looks up the child with the given id, searched recursively under the dialog's parent window.
    /// Queries it for the text-control interface (0x212c2a1f) and sets its caption to the money string for `amount`.
    pub fn set_formatted_amount_in_text_control(&self, id: u32, amount: i64) {
        let w = self.win.borrow().clone().expect("this+0x20 null (the original does not test)");
        let Some(parent) = w.get_parent_win() else { return };
        let Some(child) = parent.get_child_window_from_id_recursive(id) else { return };
        if let Some(text) = av_win::controls::text::query_text(&*child) {
            let s = make_money_string(amount);
            text.set_caption(s.as_str());
        }
    }

    /// Writes `a`, the decimal separator from the language utility, and `b` into `out` in the form `%d<sep>%d`.
    /// The utility comes from `language_utility()`; there is no null check.
    pub fn print_percentage_string(&self, a: i32, b: i32, out: &mut EngineString) {
        let lu = av_win::controls::value_support::language_utility()
            .expect("RZ::LM()->GetLanguageUtility(0) null (the original does not test)");
        self.print_percentage_string_with(a, b, out, &mut |s| lu.get_decimal_separator(s));
    }

    /// Body of `print_percentage_string` with the separator source passed in.
    /// The separator is stored in an empty string, then `out` is overwritten with the formatted `a`, separator and `b`.
    /// The separator getter's return value is ignored.
    pub fn print_percentage_string_with(
        &self,
        a: i32,
        b: i32,
        out: &mut EngineString,
        get_decimal_separator: &mut dyn FnMut(&mut EngineString) -> bool,
    ) {
        let mut sep = EngineString::new();
        get_decimal_separator(&mut sep);
        *out = EngineString::from_str(&format!("{}{}{}", a, sep.as_str(), b));
    }

    /// Hides the loan window, posts message 15 to it, clears the loan-window slot and resumes the simulator (hidden resume).
    pub fn remove_loan_window(&self) {
        let parent = self.dialog_parent();
        let w = Self::child(&parent, LOAN_WINDOW_ID);
        w.set_flag(1, false);
        Self::post_close(&w);
        self.pending_loans.borrow_mut().clear();
        ctx().simulator().hidden_resume();
    }

    /// The budget simulator in `budget`; if null: `SL::spCity->GetBudgetSimulator()`, with the
    /// AddRef/Release swap of the AutoRefCount. Returns what ended up in `budget`.
    fn ensure_budget(&self) -> Option<Rc<dyn BudgetSimulatorInterface>> {
        if let Some(b) = self.budget.borrow().clone() {
            return Some(b);
        }
        let city = ctx().city();
        let b = city.get_budget_simulator();
        if b.is_some() {
            *self.budget.borrow_mut() = b.clone();
        }
        b
    }

    /// Issues a bond for each pending loan, passing each loan's 32-bit amount.
    /// Iterates over the loans from `loan_taken_start` up to `loan_count`.
    pub fn take_pending_loans(&self) {
        let end = self.st.borrow().loan_count;
        let start = self.st.borrow().loan_taken_start;
        if end <= start {
            return;
        }
        let b = self.ensure_budget();
        for i in start..end {
            let b = b.as_ref().expect("this+0x28 null (the original does not test)");
            let amount = self.pending_loans.borrow()[i as usize].amount;
            b.issue_bond(amount.trunc::<u32>());
        }
    }

    /// Restores the 12 tax rates from the saved values in `values`, divided by 10.0, and applies each with
    /// `SetTaxRate`.
    /// Then hides the taxes window and posts message 15.
    pub fn cancel_taxes_window(&self) {
        let parent = self.dialog_parent();
        let w = Self::child(&parent, TAXES_WINDOW_ID);
        let rates = self.st.borrow().tax_rates;
        for (i, r) in rates.iter().enumerate() {
            let b = self.budget.borrow().clone().expect("this+0x28 null (the original does not test)");
            b.set_tax_rate(i.trunc::<i32>(), *r / 10.0f32);
        }
        w.set_flag(1, false);
        Self::post_close(&w);
    }

    /// Hides the four budget child windows (clears their visibility flag) and clears `visible`.
    pub fn hide_window(&self) {
        let parent = self.dialog_parent();
        for id in HIDE_WINDOW_IDS {
            Self::child(&parent, id).set_flag(1, false);
        }
        self.st.borrow_mut().visible = false;
    }

    /// Hides one balance sheet and shows the other: clears then sets the visibility flag, and clears flag 0x800 on the shown sheet at the
    /// sheet's 0x220 field.
    /// Updates the balance sheet info, gives focus to the 3D view window, and sets `visible` to 1.
    pub fn show_window(&self) {
        let parent = self.dialog_parent();
        self.show_sheet_of_page(&parent);
        self.update_balance_sheet_info();
        let view_win = view3d_win();
        if let Some(wm) = av_win::services::wm() {
            wm.set_focus(view_win.as_ref());
        }
        self.st.borrow_mut().visible = true;
    }

    /// The sheet choice made by `show_window`: `balance_sheet_page` picks the summary sheet 0xaa3ac000 when it is 0, or the expanded sheet 0xaa3ac001 otherwise; the other is hidden.
    /// Nothing resets this value in `hide_window`. So when the 3D view hides the mayor sub-panel (sub-panel 0) and later replays the remembered sub-panel, the sheet comes back as it
    /// was.
    fn show_sheet_of_page(&self, parent: &WinRef) {
        let (hide, show) =
            if !self.st.borrow().balance_sheet_page { (0xaa3a_c001, 0xaa3a_c000) } else { (0xaa3a_c000, 0xaa3a_c001) };
        Self::child(parent, hide).set_flag(1, false);
        let w = Self::child(parent, show);
        w.set_flag(1, true);
        w.set_flag(0x800, false);
    }

    /// Clears the visibility flag of the taxes window (0xaa3ac002), posts message 15 to it, resumes the simulator (hidden resume) and updates the balance sheet info.
    pub fn remove_taxes_window(&self) {
        let parent = self.dialog_parent();
        let w = Self::child(&parent, TAXES_WINDOW_ID);
        w.set_flag(1, false);
        Self::post_close(&w);
        ctx().simulator().hidden_resume();
        self.update_balance_sheet_info();
    }

    /// When `notifications_registered` is set, unregisters message notification; then ends the
    /// dialog.
    pub fn shutdown(&self) {
        if self.st.borrow().notifications_registered {
            self.register_message_notification(false);
        }
        self.end_dialog();
    }

    /// Takes a reference, detaches the window procedure, and destroys the child windows 0xaa3ac000, 0xaa3ac001, 0xaa3ac002 and 0xca4c332d, then the dialog
    /// itself.
    /// Then releases the three held objects (`win`, `budget`, `sub_budget`), unregisters message notification and releases its own reference.
    /// A missing child is skipped rather than passed to the destroy call, which would do nothing with null.
    pub fn end_dialog(&self) {
        self.add_ref();
        let w = self.win.borrow().clone().expect("this+0x20 null (the original does not test)");
        if let Some(g) = av_win::controls::r#gen::as_win_gen(&*w) {
            g.set_win_proc(None);
        }
        if let Some(wm) = w.get_window_manager() {
            let parent = w.get_parent_win().expect("GetParentWin null (the original does not test)");
            for id in [0xaa3a_c000, 0xaa3a_c001, TAXES_WINDOW_ID, LOAN_WINDOW_ID] {
                if let Some(c) = parent.get_child_window_from_id_recursive(id) {
                    wm.destroy_window(&c);
                }
            }
            wm.destroy_window(&w);
        }
        drop(w);
        drop(self.win.borrow_mut().take());
        drop(self.budget.borrow_mut().take());
        drop(self.sub_budget.borrow_mut().take());
        self.register_message_notification(false);
        self.release();
    }

    /// Fills the taxes controls for each of the 12 rates, with the percentage-printing function passed in.
    /// For each i, the spinner 0x200 + i of the taxes window (found recursively, IID 0x612ce0c3) receives the rate in tenths, and the float in `tax_rates` at index i receives
    /// the same value.
    /// The text 0x100 + i of the parent receives the formatted percentage of v / 10 and v % 10, then edit flags 0x8000 and 0x400 are set.
    /// Without the spinner, nothing is done for that i. Checked by the taxes tests.
    pub fn fill_taxes_controls_with(
        &self,
        parent: &WinRef,
        taxes: &WinRef,
        print_pct: &mut dyn FnMut(&Self, i32, i32, &mut EngineString),
    ) {
        for i in 0..12i32 {
            let Some(sw) = taxes.get_child_as_recursive(0x200 + i.cast_unsigned(), IID_IGZWINSPINNER) else { continue };
            let b = self.budget.borrow().clone().expect("this+0x28 null (the original does not test)");
            let r = b.get_tax_rate(i);
            let rate_tenths = tax_rate_tenths(r);
            let mut rates = self.st.borrow().tax_rates;
            rates[i.wrap::<usize>()] = i64::from(rate_tenths).to_f32_lossy();
            self.st.borrow_mut().tax_rates = rates;
            Self::as_spinner(&sw).set_value(rate_tenths.cast_signed());
            let mut s = EngineString::new();
            print_pct(
                self,
                (rate_tenths / 10).cast_signed(),
                rate_tenths.wrapping_sub((rate_tenths / 10).wrapping_mul(10)).cast_signed(),
                &mut s,
            );
            if let Some(tw) = parent.get_child_as_recursive(0x100 + i.cast_unsigned(), IID_IGZWINTEXTEDIT) {
                let te = av_win::controls::text_edit::query_text_edit(&*tw).expect("cIGZWinTextEdit");
                te.set_text_string(s.as_str(), false);
                te.set_edit_flag(0x8000);
                te.set_edit_flag(0x400);
            }
        }
    }

    /// Shows the taxes window (0xaa3ac002) with the 12 rates.
    /// Each rate from `get_tax_rate(i)` is multiplied by 10 using the rounding of `tax_rate_tenths` and goes to spinner 0x200 + i and, as a float, to
    /// `tax_rates` at index i.
    /// The text 0x100 + i of the parent gets the percentage string for v / 10 and v % 10, with edit flags 0x8000 and 0x400 set.
    /// Then it applies the taxes, shows the window and brings it to the front, pauses the simulator, restores the place and runs the modal loop.
    /// If the window is still visible afterwards, it cancels and removes the taxes window.
    /// Finally it gives focus to the 3D view and saves the place.
    pub fn display_taxes_window(&self) {
        let parent = self.dialog_parent();
        let taxes = Self::child(&parent, TAXES_WINDOW_ID);
        self.ensure_budget();
        self.fill_taxes_controls_with(&parent, &taxes, &mut |me, a, b, out| me.print_percentage_string(a, b, out));
        self.set_taxes();
        taxes.set_flag(1, true);
        taxes.set_flag(0x800, true);
        taxes.pull_to_front();
        taxes.set_flag(0x800, false);
        ctx().simulator().hidden_pause();
        let saver = ctx().win_location_saver();
        saver.restore_window_location(Some(&taxes), true);
        av_win::services::wm().expect("RZ::WM()").do_modal_win(&taxes);
        if Self::child(&parent, TAXES_WINDOW_ID).get_flag(1) {
            self.cancel_taxes_window();
            self.remove_taxes_window();
        }
        let v = view3d_win();
        av_win::services::wm().expect("RZ::WM()").set_focus(v.as_ref());
        saver.save_window_location(Some(&taxes));
    }

    /// If a sub-budget window is already open, does nothing.
    /// Otherwise creates a sub-budget window in `sub_budget` with the given id and rate, and if that succeeds: shows it, sets flag 0x800 on, brings it to front, clears flag 0x800, sets flag 0x100, and turns on window-generator flags 0x1000, 0x2000 and 0x4000 (via the query for
    /// 0x5386d516).
    /// Then it restores the place, runs the modal loop, gives focus to the 3D view and saves the place.
    /// Always: destroys the sub-budget window, releases the held window and updates the balance sheet info.
    pub fn do_sub_budget_window(&self, a: u32) {
        if self.sub_budget.borrow().is_some() {
            return;
        }
        let sub = crate::sub_budget_window::SubBudgetWindow::new();
        *self.sub_budget.borrow_mut() = Some(sub.clone());
        let mut win: Option<WinRef> = None;
        let proc_: Rc<dyn av_win::win::WinProcInterface> = sub.clone();
        let sheet_mode = self.st.borrow().balance_sheet_mode.cast_unsigned();
        if sub.create_sub_budget_window(&mut win, a, sheet_mode, 0, Some(proc_)) {
            let w = win.expect("CreateSubBudgetWindow without window");
            w.show_window();
            w.set_flag(0x800, true);
            w.pull_to_front();
            w.set_flag(0x800, false);
            w.set_flag(0x100, true);
            if let Some(g) = av_win::controls::r#gen::as_win_gen(&*w) {
                g.set_win_gen_flag(0x1000, true);
                g.set_win_gen_flag(0x2000, true);
                g.set_win_gen_flag(0x4000, true);
            }
            let saver = ctx().win_location_saver();
            saver.restore_window_location(Some(&w), true);
            av_win::services::wm().expect("RZ::WM()").do_modal_win(&w);
            let v = view3d_win();
            av_win::services::wm().expect("RZ::WM()").set_focus(v.as_ref());
            saver.save_window_location(Some(&w));
        }
        sub.destroy_sub_budget_window();
        drop(self.sub_budget.borrow_mut().take());
        self.update_balance_sheet_info();
    }

    /// Fills the totals (offsets 0x50..0x178) with the budget's totals, the ordinances', the neighbors' and the groups' values.
    /// With no budget, zeroes everything.
    pub fn calculate_values(&self) {
        let Some(b) = self.ensure_budget() else {
            self.st.borrow_mut().values = [0; VALUES_LEN];
            return;
        };
        self.set_value(0x50, b.get_total_funds());
        self.set_value(0x58, b.get_total_monthly_income());
        self.set_value(0x60, b.get_est_income());
        self.set_value(0x68, b.get_total_monthly_expense());
        self.set_value(0x70, b.get_est_expenses());
        let t0 = b.get_tax_income_by_type(0);
        let t1 = b.get_tax_income_by_type(1);
        let t2 = b.get_tax_income_by_type(2);
        self.set_value12(0x78, 0x80, t2.wrapping_add(t1.wrapping_add(t0)));
        let t3 = b.get_tax_income_by_type(3);
        let t4 = b.get_tax_income_by_type(4);
        let t6 = b.get_tax_income_by_type(6);
        let t5 = b.get_tax_income_by_type(5);
        let t7 = b.get_tax_income_by_type(7);
        self.set_value12(0x88, 0x90, t7.wrapping_add(t5.wrapping_add(t6.wrapping_add(t4.wrapping_add(t3)))));
        let t8 = b.get_tax_income_by_type(8);
        let t9 = b.get_tax_income_by_type(9);
        let t10 = b.get_tax_income_by_type(10);
        let t11 = b.get_tax_income_by_type(11);
        self.set_value12(0x98, 0xa0, t11.wrapping_add(t10.wrapping_add(t9.wrapping_add(t8))));

        // Gatehouses: income and expense, with the current monthly income truncated
        // to 32 bits (sign-flipped before the widening on the expense).
        self.set_value(0xa8, 0);
        self.set_value(0xb8, 0);
        let ord = ctx().ordinance_sim();
        let mut count = ord.get_ordinance_available_count().cast_unsigned();
        let mut ids = vec![0u32; count as usize];
        ord.get_ordinance_available_array(&mut ids, &mut count);
        let mut i = 0usize;
        while (i.trunc::<u32>()) < count {
            let o = ord.get_ordinance_by_id(ids[i]).expect("GetOrdinanceByID null (the original does not test)");
            let income = o.get_current_monthly_income().trunc::<i32>();
            if ord.is_ordinance_on(ids[i]) {
                if income < 0 {
                    self.set_value(0xb8, self.value(0xb8).wrapping_add(i64::from(income.wrapping_neg())));
                } else {
                    self.set_value(0xa8, self.value(0xa8).wrapping_add(i64::from(income)));
                }
            }
            i += 1;
        }
        self.set_value(0xb0, (self.value(0xa8) << 2).wrapping_mul(3));
        self.set_value(0xc0, (self.value(0xb8) << 2).wrapping_mul(3));
        let nb = ctx().neighbors_sim();
        let v = nb.get_total_monthly_neighbor_deal_income();
        self.set_value(0xc8, v);
        self.set_value(0xd8, (v << 2).wrapping_mul(3));
        let v = nb.get_total_monthly_neighbor_deal_expense();
        self.set_value(0xd0, v);
        self.set_value(0xe0, (v << 2).wrapping_mul(3));

        // Groups (GetAllGroups): expense and income fields. The group fields that
        // are not present stay as they were.
        let b = self.budget.borrow().clone().expect("this+0x28");
        let mut groups = Vec::new();
        b.get_all_groups(&mut groups);
        for g in &groups {
            let (exp, inc) = (g.total_expenses, g.total_income);
            match g.id {
                GROUP_A => {
                    self.set_value12(0xf8, 0x100, inc);
                    self.set_value12(0x108, 0x110, exp);
                }
                GROUP_B => self.set_value12(0xe8, 0xf0, inc),
                GROUP_C1 | GROUP_C2 => self.set_value12(0x158, 0x160, exp),
                GROUP_D => self.set_value12(0x138, 0x140, exp),
                GROUP_E => self.set_value12(0x148, 0x150, exp),
                GROUP_F => self.set_value12(0x118, 0x120, exp),
                GROUP_G => self.set_value12(0x128, 0x130, exp),
                _ => {}
            }
        }
        self.set_value12(0x168, 0x170, b.get_total_monthly_bond_payments());
    }
}

// ---------------------------------------------------------------------------------------------
// Ficha R8-O0-32: ctor, RegisterMessageNotification, SetTaxes, UpdateBalanceSheetInfo,
// UpdateLoanDisplay, DisplayLoanWindow and Init.

/// IID of WinTextInterface (`GetChildAs` of `UpdateBalanceSheetInfo`, 0x212cdc1f).
pub const IID_IGZWINTEXT: u32 = 0x212c_dc1f;
/// IID of WinSpinnerInterface (0x612ce0c3) and of WinBtnInterface (0x8810).
pub const IID_IGZWINSPINNER: u32 = 0x612c_e0c3;
pub const IID_IGZWINBTN: u32 = 0x8810;
/// Script resource group of the dialog's window script; the constructor loads it with instance 0xcbc3c2b9 and window id 0xaa3ac000.
pub const SCRIPT_GROUP: u32 = 0x96a0_06b0;
pub const SCRIPT_INSTANCE: u32 = 0xcbc3_c2b9;
pub const DIALOG_ID: u32 = 0xaa3a_c000;
/// IID of the WinGenInterface requested by the ctor's `CreateWindowFromScript`.
pub const IID_IGZWINGEN: u32 = 0x5386_d516;
/// Message IDs subscribed to on MS2 and on the animation tick manager.
pub const MS2_NOTIFICATIONS: Subscriptions =
    subscriptions![msg::NeededFundingChanged, msg::FundingPercentageChanged, msg::AnimationTick];
pub const ATM_NOTIFICATION: u32 = 192;
/// First row of the loan table: date, value, balance, installment (+ row, 4 rows).
pub const LOAN_ROW_DATE: u32 = 0x4a4c_33ad;
pub const LOAN_ROW_AMOUNT: u32 = 0x8a4c_33d0;
pub const LOAN_ROW_BALANCE: u32 = 0x0a4c_3405;
pub const LOAN_ROW_PAYMENT: u32 = 0xca4c_3426;
pub const LOAN_SPINNER: u32 = 0x8a4c_34d4;
pub const LOAN_ACCEPT_BUTTON: u32 = 0xaa4c_33e6;
pub const LOAN_SCROLL_UP: u32 = 0x2a4c_33a6;
pub const LOAN_SCROLL_DOWN: u32 = 0xaa4c_339c;
pub const LOAN_TOTAL_PAYMENT: u32 = 0x6a4c_3494;
/// "years/months" format of the loan dates (cSLString 0x6a3ff01c/0xea569d4b).
pub const LOAN_DATE_FORMAT: u32 = 0xea56_9d4b;
/// Children that Init links to the dialog (`SetWindowNotificationTarget`), in order.
pub const INIT_NOTIFY_IDS: [u32; 42] = [
    0xaa3ac40e, 0xaa3ac50e, 0x4a8879cb, 0xaa3ac40f, 0xaa3ac50f, 0x4a8879db, 0x4a8879cc, 0x4a8879cd, 0x4a8879dc,
    0x4a8879dd, 0xaa3ac400, 0xaa3ac401, 0xaa3ac402, 0xaa3ac403, 0xaa3ac404, 0xaa3ac405, 0xaa3ac406, 0xaa3ac407,
    0xaa3ac408, 0xaa3ac409, 0xaa3ac40a, 0xaa3ac40b, 0xaa3ac40c, 0xaa3ac40d, 0xaa3ac500, 0xaa3ac501, 0xaa3ac502,
    0xaa3ac503, 0xaa3ac504, 0xaa3ac505, 0xaa3ac506, 0xaa3ac507, 0xaa3ac508, 0xaa3ac509, 0xaa3ac50a, 0xaa3ac50b,
    0xaa3ac50c, 0xaa3ac50d, 0x6a5bb0fb, 0x4a5bb1b5, 0xaa4c353b, 0xca4c352f,
];
/// The ones at the end of Init (after the taxes window loop).
pub const INIT_NOTIFY_IDS_2: [u32; 5] =
    [0x0a4c3354, LOAN_ACCEPT_BUTTON, LOAN_SPINNER, LOAN_SCROLL_UP, LOAN_SCROLL_DOWN];

/// `cSLString(group, instance, true)` as text.
fn sl_text(group: u32, instance: u32) -> String {
    ::av_lib::sl_string::SLString::from_ids(group, instance, true).string.as_str().to_string()
}

/// Formats printf-style directives. Supports only `%d`, `%i`, `%u` (flags `-`, `0`, `+`, space and width) and `%%`, with every argument an `int`.
/// A full printf is unnecessary because the formats come from the game's data files.
fn sprintf_ints(fmt: &str, args: &[i32]) -> String {
    let b = fmt.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    let mut a = 0;
    while i < b.len() {
        if b[i] != b'%' {
            out.push(b[i]);
            i += 1;
            continue;
        }
        i += 1;
        let (mut left, mut zero, mut plus, mut space) = (false, false, false, false);
        while i < b.len() && matches!(b[i], b'-' | b'0' | b'+' | b' ') {
            match b[i] {
                b'-' => left = true,
                b'0' => zero = true,
                b'+' => plus = true,
                _ => space = true,
            }
            i += 1;
        }
        let mut width = 0usize;
        while i < b.len() && b[i].is_ascii_digit() {
            width = width * 10 + (b[i] - b'0') as usize;
            i += 1;
        }
        if i >= b.len() {
            break;
        }
        let c = b[i];
        i += 1;
        let body = match c {
            b'%' => {
                out.push(b'%');
                continue;
            }
            b'd' | b'i' | b'u' => {
                let v = args.get(a).copied().unwrap_or(0);
                a += 1;
                if c == b'u' {
                    (String::new(), (v.cast_unsigned()).to_string())
                } else {
                    let sign = if v < 0 {
                        "-"
                    } else if plus {
                        "+"
                    } else if space {
                        " "
                    } else {
                        ""
                    };
                    (sign.to_string(), i64::from(v).unsigned_abs().to_string())
                }
            }
            _ => (String::new(), String::new()),
        };
        let (sign, digits) = body;
        let len = sign.len() + digits.len();
        let pad = width.saturating_sub(len);
        if left {
            out.extend_from_slice(sign.as_bytes());
            out.extend_from_slice(digits.as_bytes());
            out.extend(std::iter::repeat_n(b' ', pad));
        } else if zero {
            out.extend_from_slice(sign.as_bytes());
            out.extend(std::iter::repeat_n(b'0', pad));
            out.extend_from_slice(digits.as_bytes());
        } else {
            out.extend(std::iter::repeat_n(b' ', pad));
            out.extend_from_slice(sign.as_bytes());
            out.extend_from_slice(digits.as_bytes());
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// The 3D view's window, obtained as its window interface from `ctx().try_view3d`.
fn view3d_win() -> Option<WinRef> {
    ctx().try_view3d().and_then(|v| v.as_igz_win())
}

/// Gets the animation tick manager and adds (add) or removes the target for the given message type.
/// No null check is made on the manager.
fn atm_notification(target: &framework::message2::TargetRef, add: bool, msg_type: u32) {
    let atm =
        ::av_lib::sl_accessor::atm_typed().expect("SL::ATM() is null (RegisterMessageNotification does not check)");
    if add {
        atm.add_tickable_object(Some(target), msg_type);
    } else {
        atm.remove_tickable_object(Some(target), msg_type);
    }
}

/// The spMS2 as MessageServer2Interface (the original does not test null).
fn ms2() -> Rc<dyn framework::message2::MessageServer2Interface> {
    ctx().ms2()
}

impl BudgetUIWinProc {
    /// Builds the dialog from its window script (group 0x96a006b0, instance 0xcbc3c2b9, id 0xaa3ac000) as a child of the 3D
    /// view.
    /// Aligns the new 3D view windows with it, installs this window proc, removes accept-focus, and sets the captions.
    /// Zeroes the 48-byte rate array in `tax_rates` at the end.
    pub fn new() -> Rc<Self> {
        let me = Self::zeroed();
        let view_win = view3d_win();
        let mut before = ::av_advisors::n_ui::WinSet::new();
        if let Some(v) = &view_win {
            ::av_advisors::n_ui::get_window_children_set(v, &mut before);
        }
        drop(me.win.borrow_mut().take());
        let key = PersistResourceKey { type_id: 0, group_id: SCRIPT_GROUP, instance_id: SCRIPT_INSTANCE };
        let game = ::av_lib::utility::GameServices::get();
        let svc = game.util();
        let w = ::av_lib::utility::create_window_from_script_key(&key, view_win.as_ref(), DIALOG_ID, &svc)
            .filter(|w| av_win::controls::r#gen::as_win_gen(&**w).is_some());
        if let Some(w) = w {
            *me.win.borrow_mut() = Some(w.clone());
            let v = view_win.as_ref().expect("spView3D");
            let mut new_set = ::av_advisors::n_ui::WinSet::new();
            ::av_advisors::n_ui::get_window_children_not_in_set(v, &before, &mut new_set);
            ::av_advisors::n_ui::align_window_set_to_window(&new_set, None);
            let proc_: Rc<dyn av_win::win::WinProcInterface> = me.clone();
            av_win::controls::r#gen::as_win_gen(&*w).expect("cIGZWinGen").set_win_proc(Some(proc_));
            ::av_advisors::n_ui::clear_accept_focus_flag_recursive(&w);
            me.init_balance_sheet();
        }
        me.st.borrow_mut().tax_rates = [0.0; 12];
        me
    }

    /// Subscribes to, or cancels, the message IDs 0x08dac3e8, 0x08dac3e7 and 0x86ad10ee on the spMS2 and ID 192 on the ATM (cancelling uses -1), and tracks in a flag whether the subscription is active.
    pub fn register_message_notification(&self, on: bool) {
        let target: framework::message2::TargetRef = self.me.upgrade().expect("this");
        let ms2 = ms2();
        let was = self.st.borrow().notifications_registered;
        if !on {
            if !was {
                return;
            }
            self.st.borrow_mut().notifications_registered = false;
            MS2_NOTIFICATIONS.remove(&*ms2, &target);
            atm_notification(&target, false, u32::MAX);
        }
        if was {
            return;
        }
        self.st.borrow_mut().notifications_registered = true;
        MS2_NOTIFICATIONS.add(&*ms2, &target);
        atm_notification(&target, true, ATM_NOTIFICATION);
    }

    /// Computes each tax's income from `GetTaxIncome(i)` multiplied by 1 or 12 into slot 0x300 + i, with totals for entries 0..3, 3..8 and 8..12 stored in 0x500, 0x501 and 0x502.
    /// The arithmetic is 32-bit unsigned; the value is zero-extended before being passed to `SetFormatted`.
    pub fn set_taxes(&self) {
        let mult: u32 = if self.st.borrow().balance_sheet_mode == 0 { 1 } else { 12 };
        for (lo, hi, total_id) in [(0, 3, 0x500), (3, 8, 0x501), (8, 12, 0x502)] {
            let mut total = 0u32;
            for i in lo..hi {
                let b = self.budget.borrow().clone().expect("this+0x28 null (the original does not test)");
                let v = (b.get_tax_income_by_type(i).trunc::<u32>()).wrapping_mul(mult);
                self.set_formatted_amount_in_text_control(i.cast_unsigned() + 0x300, i64::from(v));
                total = total.wrapping_add(v);
            }
            self.set_formatted_amount_in_text_control(total_id, i64::from(total));
        }
    }

    /// Gets the child text control with the given id and, if it came back, sets its text color.
    fn color_text(parent: &WinRef, id: u32, color: u32) {
        if let Some(w) = parent.get_child_as_recursive(id, IID_IGZWINTEXT)
            && let Some(t) = av_win::controls::text::query_text(&*w)
        {
            t.set_text_color_idx_native(0, color);
        }
    }

    /// Recalculates the values and fills in the balance sheet. When the mode flag is zero, negative balances are shown in red (119, 0, 0 converted to native) and the rest in (68, 85, 102).
    /// A second flag selects the summary balance sheet (IDs from 0xaa3ac100) or the full one (IDs from 0xaa3ac10e).
    pub fn update_balance_sheet_info(&self) {
        let parent = self.dialog_parent();
        self.calculate_values();
        self.show_balance_sheet(&parent);
    }

    /// The remainder of the balance sheet update after the values are calculated. Used with values already set, so the calculation step is skipped.
    pub fn show_balance_sheet(&self, parent: &WinRef) {
        let parent = parent.clone();
        let gs = av_win::services::gs().expect("RZ::GS()");
        let red = gs.convert_rgb_value_to_native(119, 0, 0);
        let blue = gs.convert_rgb_value_to_native(68, 85, 102);
        let v = |off: usize| self.value(off);
        let set = |k: u32, amount: i64| self.set_formatted_amount_in_text_control(0xaa3a_c100 + k, amount);
        let full = self.st.borrow().balance_sheet_page;
        if self.st.borrow().balance_sheet_mode != 0 {
            if full {
                set(0x0e, v(0x50));
                set(0x0f, v(0x60));
                set(0x10, v(0x70));
                set(0x11, v(0x60).wrapping_add(v(0x50)).wrapping_sub(v(0x70)));
                let rest = [
                    (0x12, 0x80),
                    (0x13, 0x90),
                    (0x14, 0xa0),
                    (0x15, 0xb0),
                    (0x1f, 0xc0),
                    (0x20, 0xd8),
                    (0x21, 0xe0),
                    (0x22, 0xf0),
                    (0x23, 0x100),
                    (0x24, 0x110),
                    (0x25, 0x120),
                    (0x26, 0x130),
                    (0x27, 0x140),
                    (0x28, 0x150),
                    (0x29, 0x160),
                    (0x2a, 0x170),
                ];
                for (k, off) in rest {
                    set(k, v(off));
                }
            } else {
                set(0x00, v(0x50));
                set(0x01, v(0x60));
                set(0x02, v(0x70));
                set(0x03, v(0x60).wrapping_add(v(0x50)).wrapping_sub(v(0x70)));
            }
            return;
        }
        set(0x00, v(0x50));
        set(0x0e, v(0x50));
        let c16 = if v(0x50) < 0 { red } else { blue };
        let net = v(0x58).wrapping_add(v(0x50)).wrapping_sub(v(0x68));
        if full {
            Self::color_text(&parent, 0xaa3a_c10e, c16);
            Self::color_text(&parent, 0xaa3a_c10d, c16);
            set(0x0f, v(0x58));
            set(0x10, v(0x68));
            set(0x11, net);
        } else {
            Self::color_text(&parent, 0xaa3a_c100, c16);
            Self::color_text(&parent, 0xaa3a_c107, c16);
            set(0x01, v(0x58));
            set(0x02, v(0x68));
            set(0x03, net);
        }
        let c29 = if v(0x58).wrapping_add(v(0x50)) < v(0x68) { red } else { blue };
        if full {
            Self::color_text(&parent, 0xaa3a_c111, c29);
            Self::color_text(&parent, 0xaa3a_c10a, c29);
            let rest = [
                (0x12, 0x78),
                (0x13, 0x88),
                (0x14, 0x98),
                (0x15, 0xa8),
                (0x1f, 0xb8),
                (0x20, 0xc8),
                (0x21, 0xd0),
                (0x22, 0xe8),
                (0x23, 0xf8),
                (0x24, 0x108),
                (0x25, 0x118),
                (0x26, 0x128),
                (0x27, 0x138),
                (0x28, 0x148),
                (0x29, 0x158),
                (0x2a, 0x168),
            ];
            for (k, off) in rest {
                set(k, v(off));
            }
        } else {
            Self::color_text(&parent, 0xaa3a_c103, c29);
            Self::color_text(&parent, 0xaa3a_c104, c29);
        }
    }

    /// Empties the 16 captions of the loan table (4 rows × date/value/balance/installment), in the
    /// order of UpdateLoanDisplay/DisplayLoanWindow.
    fn clear_loan_rows(parent: &WinRef) {
        for row in 0..4 {
            for base in [LOAN_ROW_DATE, LOAN_ROW_AMOUNT, LOAN_ROW_BALANCE, LOAN_ROW_PAYMENT] {
                Self::child(parent, base + row).set_caption("");
            }
        }
    }

    /// The loan spinner zeroed: sets its min and max to 0, its value to 0 and the accept button
    /// turned off.
    fn zero_loan_spinner(parent: &WinRef, sp: &dyn av_win::controls::spinner::WinSpinnerInterface) {
        sp.set_min_max(0, 0);
        sp.set_value(0);
        Self::child(parent, LOAN_ACCEPT_BUTTON).set_flag(2, false);
    }

    fn loan_spinner(parent: &WinRef) -> Option<WinRef> {
        parent.get_child_as_recursive(LOAN_SPINNER, IID_IGZWINSPINNER)
    }

    fn as_spinner(w: &WinRef) -> &dyn av_win::controls::spinner::WinSpinnerInterface {
        av_win::controls::spinner::as_spinner(&**w).expect("cIGZWinSpinner")
    }

    /// The common loop of `fill_loan_rows` and the loan window display: the 4 visible rows starting
    /// at the row base (date "years/months", value at offset 0x8, balance at offset 0x10,
    /// installment at offset 0x18 times the multiplier) and the sum of the installments (32-bit
    /// int) in a fixed constant; then the scroll arrows.
    fn fill_loan_rows(&self, parent: &WinRef, mult: u32, up_enabled: bool) {
        let count = self.st.borrow().loan_count;
        let mut total: i32 = 0;
        let mut row: u32 = 0;
        for i in 0..count {
            let loan = self.pending_loans.borrow()[i as usize];
            if row <= 3 && i >= self.st.borrow().loan_first_visible {
                let fmt = sl_text(BALANCE_STRING_GROUP, LOAN_DATE_FORMAT);
                let s = sprintf_ints(&fmt, &[loan.years_left, loan.months_left]);
                Self::child(parent, row.wrapping_add(LOAN_ROW_DATE)).set_caption(&s);
                self.set_formatted_amount_in_text_control(row.wrapping_add(LOAN_ROW_AMOUNT), loan.amount);
                self.set_formatted_amount_in_text_control(row.wrapping_add(LOAN_ROW_BALANCE), loan.amount_copy);
                self.set_formatted_amount_in_text_control(
                    row.wrapping_add(LOAN_ROW_PAYMENT),
                    i64::from(mult).wrapping_mul(loan.monthly_payment),
                );
                row += 1;
            }
            total = total.wrapping_add((loan.monthly_payment.trunc::<i32>()).wrapping_mul(mult.cast_signed()));
        }
        self.set_formatted_amount_in_text_control(LOAN_TOTAL_PAYMENT, i64::from(total));
        Self::child(parent, LOAN_SCROLL_UP).set_flag(1, up_enabled);
        let down =
            self.st.borrow().loan_count >= 5 && self.st.borrow().loan_first_visible < self.st.borrow().loan_count - 4;
        Self::child(parent, LOAN_SCROLL_DOWN).set_flag(1, down);
    }

    /// With as many loans as the limit (`GetCurrentMaxOutstandingBondsLimit` of the
    /// budget of the city's budget simulator), the spinner zeroes.
    fn zero_spinner_at_bond_limit(&self, parent: &WinRef) {
        let len = self.pending_loans.borrow().len() as u64;
        let city = ctx().city();
        let b = city.get_budget_simulator().expect("GetBudgetSimulator null (the original does not test)");
        if len == b.get_current_max_outstanding_bonds_limit().cast_unsigned()
            && let Some(w) = Self::loan_spinner(parent)
        {
            Self::zero_loan_spinner(parent, Self::as_spinner(&w));
        }
    }

    /// Updates the loan window, deducting the amount already requested from the limit.
    pub fn update_loan_display(&self) {
        let parent = self.dialog_parent();
        self.ensure_budget();
        let b = || self.budget.borrow().clone().expect("this+0x28 null (the original does not test)");
        let (sheet_mode, loan_requested, loan_spinner_value) = {
            let st = self.st.borrow();
            (st.balance_sheet_mode, st.loan_requested, st.loan_spinner_value)
        };
        let mult: u32 = if sheet_mode == 0 { 1 } else { 12 };
        Self::clear_loan_rows(&parent);
        if let Some(w) = Self::loan_spinner(&parent) {
            let sp = Self::as_spinner(&w);
            let lim = b().get_current_borrowing_limit().cast_unsigned();
            let tot = b().get_total_borrowed().cast_unsigned();
            if lim.wrapping_sub(tot) == u64::from(loan_requested) {
                Self::zero_loan_spinner(&parent, sp);
            } else {
                let inc = b().get_bond_increment().trunc::<i32>();
                let lim = b().get_current_borrowing_limit().trunc::<u32>();
                let tot = b().get_total_borrowed().trunc::<u32>();
                sp.set_min_max(inc, lim.wrapping_sub(tot).wrapping_sub(loan_requested).cast_signed());
                sp.set_value(loan_spinner_value);
                Self::child(&parent, LOAN_ACCEPT_BUTTON).set_flag(2, true);
            }
        }
        let borrowed = b().get_total_borrowed();
        self.set_formatted_amount_in_text_control(0xca4c_349d, borrowed.wrapping_add(i64::from(loan_requested)));
        self.st.borrow_mut().loan_count = self.pending_loans.borrow().len().trunc::<u32>();
        let scrolled = self.st.borrow().loan_first_visible != 0;
        self.fill_loan_rows(&parent, mult, scrolled);
        self.zero_spinner_at_bond_limit(&parent);
    }

    /// Builds the loan window (spinner, limit, installment, term and the list of loans), centres it on the parent, runs it modally through the window manager, and if it is still visible afterward, removes the loan window.
    pub fn display_loan_window(&self) {
        let parent = self.dialog_parent();
        self.st.borrow_mut().loan_first_visible = 0;
        self.st.borrow_mut().loan_requested = 0;
        self.st.borrow_mut().loan_spinner_value = 0;
        self.ensure_budget();
        let b = || self.budget.borrow().clone().expect("this+0x28 null (the original does not test)");
        let (title, mult) =
            if self.st.borrow().balance_sheet_mode == 0 { (0x8a56_9bd2, 1u32) } else { (0x4a56_9ce4, 12u32) };
        let t = Self::child(&parent, 0x0a4c_34be);
        t.set_caption(&sl_text(BALANCE_STRING_GROUP, title));
        Self::clear_loan_rows(&parent);
        if let Some(w) = Self::loan_spinner(&parent) {
            let sp = Self::as_spinner(&w);
            let lim = b().get_current_borrowing_limit();
            let tot = b().get_total_borrowed();
            if lim == tot {
                Self::zero_loan_spinner(&parent, sp);
            } else {
                let lim = b().get_current_borrowing_limit();
                let tot = b().get_total_borrowed();
                let bond = b().get_current_bond_limit();
                if lim.wrapping_sub(tot) < bond {
                    let inc = b().get_bond_increment().trunc::<i32>();
                    let l = b().get_current_borrowing_limit().trunc::<i32>();
                    let t = b().get_total_borrowed().trunc::<i32>();
                    sp.set_min_max(inc, l.wrapping_sub(t));
                } else {
                    let inc = b().get_bond_increment().trunc::<i32>();
                    let bl = b().get_current_bond_limit().trunc::<i32>();
                    sp.set_min_max(inc, bl);
                }
                let inc = b().get_bond_increment().trunc::<i32>();
                sp.set_value(inc);
                Self::child(&parent, LOAN_ACCEPT_BUTTON).set_flag(2, true);
            }
        }
        self.set_formatted_amount_in_text_control(0xea4c_34a6, b().get_current_borrowing_limit());
        self.set_formatted_amount_in_text_control(0xca4c_349d, b().get_total_borrowed());
        let inc = b().get_bond_increment().trunc::<i32>();
        self.st.borrow_mut().loan_spinner_value = inc;
        let amount = if self.st.borrow().balance_sheet_mode == 0 { inc } else { (inc << 2).wrapping_mul(3) };
        let pay = b().get_monthly_payment_for_loan(i64::from(amount));
        self.set_formatted_amount_in_text_control(0xca4c_34e2, pay);
        let m1 = b().get_loan_time_in_months().cast_unsigned();
        let m2 = b().get_loan_time_in_months().cast_unsigned();
        let fmt = sl_text(BALANCE_STRING_GROUP, LOAN_DATE_FORMAT);
        let years = m1 / 12;
        let s = sprintf_ints(
            &fmt,
            &[years.cast_signed(), years.wrapping_mul(12).wrapping_neg().wrapping_add(m2).cast_signed()],
        );
        Self::child(&parent, 0x0a4c_34db).set_caption(&s);
        {
            let mut loans = self.pending_loans.borrow_mut();
            loans.clear();
            b().get_all_loans(&mut loans);
        }
        let n = self.pending_loans.borrow().len().trunc::<u32>();
        self.st.borrow_mut().loan_count = n;
        self.st.borrow_mut().loan_taken_start = n;
        self.fill_loan_rows(&parent, mult, false);
        let lw = Self::child(&parent, LOAN_WINDOW_ID);
        lw.set_flag(1, true);
        lw.set_flag(0x800, true);
        lw.pull_to_front();
        lw.set_flag(0x800, false);
        let lp = || lw.get_parent_win().expect("GetParentWin null (the original does not test)");
        lp().get_w();
        let pw = lp().get_w();
        let ww = lw.get_w();
        let ph = lp().get_h();
        let wh = lw.get_h();
        lw.win_move_to(pw.wrapping_sub(ww) / 2, ph.wrapping_sub(wh) / 2);
        let city = ctx().city();
        city.get_budget_simulator().expect("GetBudgetSimulator").get_current_max_outstanding_bonds_limit();
        self.zero_spinner_at_bond_limit(&parent);
        ctx().simulator().hidden_pause();
        let saver = ctx().win_location_saver();
        saver.restore_window_location(Some(&lw), true);
        let wm = av_win::services::wm().expect("RZ::WM()");
        wm.do_modal_win(&lw);
        if lw.get_flag(1) {
            self.remove_loan_window();
        }
        let v = view3d_win();
        av_win::services::wm().expect("RZ::WM()").set_focus(v.as_ref());
        saver.save_window_location(Some(&lw));
    }

    /// Hides the four windows, points the controls' notifications at the dialog (`SetWindowNotificationTarget`), turns on the monthly mode buttons (IDs 0x4a8879cc and 0x4a8879dc) and turns off the annual ones, resets the mode flag to zero, and shows the loan spinner's value in control 0x0a4c3409.
    pub fn init(&self) {
        use av_win::controls::btn::WinBtnInterface;
        use av_win::controls::utils::set_window_notification_target;
        let dialog = self.win.borrow().clone().expect("this+0x20 null (the original does not test)");
        let parent = dialog.get_parent_win().expect("GetParentWin null (the original does not test)");
        let loan_win = Self::child(&parent, 0xaa3a_c001);
        let taxes = Self::child(&parent, TAXES_WINDOW_ID);
        loan_win.set_flag(1, false);
        Self::child(&parent, 0xaa3a_c000).set_flag(1, false);
        Self::child(&parent, TAXES_WINDOW_ID).set_flag(1, false);
        Self::child(&parent, LOAN_WINDOW_ID).set_flag(1, false);
        for id in INIT_NOTIFY_IDS {
            set_window_notification_target(&*parent, id, Some(&dialog));
        }
        for id in 0x100u32..0x10c {
            set_window_notification_target(&*taxes, id + 0x100, Some(&dialog));
            set_window_notification_target(&*taxes, id, Some(&dialog));
        }
        for id in INIT_NOTIFY_IDS_2 {
            set_window_notification_target(&*parent, id, Some(&dialog));
        }
        for (id, on) in [(0x4a88_79cc, true), (0x4a88_79cd, false), (0x4a88_79dc, true), (0x4a88_79dd, false)] {
            let w = parent.get_child_as_recursive(id, IID_IGZWINBTN).expect("cIGZWinBtn (the original does not test)");
            let btn = av_win::controls::btn::as_btn(&*w).expect("cIGZWinBtn");
            if on {
                btn.toggle_on();
            } else {
                btn.toggle_off();
            }
        }
        self.st.borrow_mut().balance_sheet_mode = 0;
        if let Some(w) = Self::loan_spinner(&parent) {
            let v = Self::as_spinner(&w).get_value();
            self.set_formatted_amount_in_text_control(0x0a4c_3409, i64::from(v));
        }
    }
}

/// Maps each tax text (ID 0x100 + i in the taxes window) to its tax type, used by `GetTaxRate` for text that does not parse as a number.
/// The last three entries are zero padding, which lookups may reach without a bounds check.
pub const TAX_TYPE_TABLE: [i32; 12] = [0, 3, 9, 1, 4, 10, 2, 5, 11, 0, 0, 0];

/// The command button (Message p1 of type 3) that `DoWinProcMessage` handles.
pub const WIN_CMD_BUTTON_CLICK: u64 = 0x2872_59f6;
/// WinTextEdit: key (p2 = 13 is Return) and focus loss.
pub const MSG_TEXT_EDIT_KEY: u32 = av_win::controls::text_edit::notify::KEY;
pub const MSG_TEXT_EDIT_KILL_FOCUS: u32 = av_win::controls::text_edit::notify::KILL_FOCUS;
/// WinSpinner: the value changed (p1 = id, p2 = value).
pub const MSG_SPINNER_VALUE_CHANGED: u32 = av_win::controls::spinner::MSG_VALUE_CHANGED;
/// The two monthly/annual buttons of each balance sheet (Init turns on 0x4a8879cc and 0x4a8879dc).
pub const BTN_MONTHLY_1: u32 = 0x4a88_79cc;
pub const BTN_ANNUAL_1: u32 = 0x4a88_79cd;
pub const BTN_MONTHLY_2: u32 = 0x4a88_79dc;
pub const BTN_ANNUAL_2: u32 = 0x4a88_79dd;

/// A tax rate text as a number, if the whole text is one. The decimal mark is '.' on every host
/// (the "C" locale), whatever locale the process runs in.
fn parse_whole_number(text: &[u8]) -> Option<f64> {
    let (d, used) = av_core::cstr::strtod(text);
    (used == text.len()).then_some(d)
}

/// External calls made by the message handler: the show-window call, the tutorial's UI-command filter, the window manager's modal check and focus setting, and the window named by a text notification's first parameter (kept as a handle; see `av_win::message`).
/// The defaults provide the real behaviour; tests can replace them to record the calls.
pub trait BudgetWinProcCalls {
    fn filter_ui_command_message(&mut self, msg: &mut av_win::message::Message) -> bool {
        ::av_advisors::tutorial_system::filter_ui_command_message(msg)
    }
    fn do_sub_budget_window(&mut self, p: &BudgetUIWinProc, a: u32) {
        p.do_sub_budget_window(a);
    }
    fn show_window(&mut self, p: &BudgetUIWinProc) {
        p.show_window();
    }
    fn hide_window(&mut self, p: &BudgetUIWinProc) {
        p.hide_window();
    }
    fn display_loan_window(&mut self, p: &BudgetUIWinProc) {
        p.display_loan_window();
    }
    fn display_taxes_window(&mut self, p: &BudgetUIWinProc) {
        p.display_taxes_window();
    }
    fn update_loan_display(&mut self, p: &BudgetUIWinProc) {
        p.update_loan_display();
    }
    fn remove_loan_window(&mut self, p: &BudgetUIWinProc) {
        p.remove_loan_window();
    }
    fn update_balance_sheet_info(&mut self, p: &BudgetUIWinProc) {
        p.update_balance_sheet_info();
    }
    fn register_message_notification(&mut self, p: &BudgetUIWinProc, on: bool) {
        p.register_message_notification(on);
    }
    fn take_pending_loans(&mut self, p: &BudgetUIWinProc) {
        p.take_pending_loans();
    }
    fn cancel_taxes_window(&mut self, p: &BudgetUIWinProc) {
        p.cancel_taxes_window();
    }
    fn remove_taxes_window(&mut self, p: &BudgetUIWinProc) {
        p.remove_taxes_window();
    }
    fn set_taxes(&mut self, p: &BudgetUIWinProc) {
        p.set_taxes();
    }
    fn set_formatted_amount_in_text_control(&mut self, p: &BudgetUIWinProc, id: u32, amount: i64) {
        p.set_formatted_amount_in_text_control(id, amount);
    }
    fn print_percentage_string(&mut self, p: &BudgetUIWinProc, a: i32, b: i32, out: &mut EngineString) {
        p.print_percentage_string(a, b, out);
    }
    /// Asks the window manager whether the window is modal; the original does not test null.
    fn is_modal(&mut self, win: &dyn av_win::win::WinInterface) -> bool {
        win.get_window_manager().expect("GetWindowManager null (the original does not test)").is_modal()
    }
    /// The window of p1 (a `WinTextEditInterface*` in the original; here the handle), through `WM()`.
    fn window_from_handle(&mut self, h: u64) -> Option<WinRef> {
        av_win::services::wm().and_then(|m| m.window_from_handle(h))
    }
    /// Sets keyboard focus to the given window through the window manager.
    fn wm_set_focus(&mut self, w: &WinRef) {
        av_win::services::wm().expect("RZ::WM()").set_focus(Some(w));
    }
}

/// The real methods (what the game's `DoWinProcMessage` uses).
pub struct RealBudgetWinProcCalls;
impl BudgetWinProcCalls for RealBudgetWinProcCalls {}

impl BudgetUIWinProc {
    /// The four monthly/annual buttons: finds each child button by id under the dialog's
    /// parent, then turns it on or off in the given order; the original does not test null.
    fn toggle_period_buttons(&self, on: [bool; 4]) {
        use av_win::controls::btn::WinBtnInterface;
        let ids = [BTN_MONTHLY_1, BTN_ANNUAL_1, BTN_MONTHLY_2, BTN_ANNUAL_2];
        for (id, on) in ids.into_iter().zip(on) {
            let parent = self.dialog_parent();
            let w = parent.get_child_as_recursive(id, IID_IGZWINBTN).expect("cIGZWinBtn (the original does not test)");
            let btn = av_win::controls::btn::as_btn(&*w).expect("cIGZWinBtn");
            if on {
                btn.toggle_on();
            } else {
                btn.toggle_off();
            }
        }
    }

    /// The message handler body, with external calls routed through `c`.
    pub fn do_win_proc_message_with(
        &self,
        win: &dyn av_win::win::WinInterface,
        msg: &mut av_win::message::Message,
        c: &mut dyn BudgetWinProcCalls,
    ) -> bool {
        let dialog = self.win.borrow().clone().expect("this+0x20 null (the original does not test)");
        if dialog.win().handle() != win.win().handle() {
            return false;
        }
        match msg.msg_type {
            WIN_MSG_COMMAND => {
                if !c.filter_ui_command_message(msg) {
                    return true;
                }
                if msg.p1 == WIN_CMD_BUTTON_CLICK {
                    self.do_command(msg.p2, c);
                }
                false
            }
            WIN_MSG_DIALOG_INIT => {
                c.register_message_notification(self, true);
                false
            }
            0xa2bf_8ad6 => {
                if self.st.borrow().notifications_registered {
                    c.register_message_notification(self, false);
                }
                false
            }
            5 => c.is_modal(win),
            MSG_TEXT_EDIT_KEY => {
                if msg.p2 == 13 {
                    self.text_edit_return(msg.p1, c);
                }
                false
            }
            MSG_SPINNER_VALUE_CHANGED => {
                self.spinner_value_changed(msg.p1, msg.p2, c);
                false
            }
            MSG_TEXT_EDIT_KILL_FOCUS => {
                self.text_edit_kill_focus(msg.p1, c);
                false
            }
            _ => false,
        }
    }

    /// Handles the button command (message type 3, first parameter 0x287259f6), comparing the second parameter as a 64-bit value.
    fn do_command(&self, id: u64, c: &mut dyn BudgetWinProcCalls) {
        let sub = |c: &mut dyn BudgetWinProcCalls, a: u32| c.do_sub_budget_window(self, a);
        // The two jump tables (0xaa3ac400..0xaa3ac40f and 0xaa3ac500..0xaa3ac50f) are the same.
        let page = |c: &mut dyn BudgetWinProcCalls, k: u64| match k {
            1 | 9 => sub(c, 1),
            4 | 5 => sub(c, 0xaa36_9059),
            2 | 10 => sub(c, 2),
            14 => {
                self.st.borrow_mut().balance_sheet_page = true;
                c.show_window(self);
            }
            15 => {
                self.st.borrow_mut().balance_sheet_page = false;
                c.show_window(self);
            }
            12 => sub(c, 0xea59_7195),
            7 => sub(c, 0x6a35_7b7f),
            8 => sub(c, 0x4a35_7eaf),
            13 => c.display_loan_window(self),
            0 => c.display_taxes_window(self),
            3 => sub(c, 0x0a5a_72d1),
            11 => sub(c, 0x6a35_7b96),
            6 => sub(c, 0x4a35_7b40),
            _ => {}
        };
        if (id.cast_signed()) <= 0xaa3a_c4ff {
            if (id.cast_signed()) > 0x4a88_79dc {
                if id.wrapping_sub(0xaa3a_c400) <= 15 {
                    page(c, id.wrapping_sub(0xaa3a_c400));
                    return;
                }
                if id == 0x6a5b_b0fb {
                    c.hide_window(self);
                    return;
                }
                if id != 0x4a88_79dd {
                    return;
                }
            } else {
                if (id.cast_signed()) <= 0x4a88_79cb {
                    if (id.cast_signed()) <= 0x4a5b_b1b4 {
                        if id == 0x2a4c_33a6 {
                            if self.st.borrow().loan_first_visible != 0 {
                                {
                                    let new_loan_first_visible = self.st.borrow().loan_first_visible.wrapping_sub(2);
                                    self.st.borrow_mut().loan_first_visible = new_loan_first_visible;
                                }
                            }
                            c.update_loan_display(self);
                        } else if id == 0x0a4c_3354 {
                            c.remove_loan_window(self);
                        }
                    } else if id == 0x4a88_79cb {
                        self.st.borrow_mut().balance_sheet_page = true;
                        c.show_window(self);
                    } else if id == 0x4a5b_b1b5 {
                        c.hide_window(self);
                    }
                    return;
                }
                if (id.cast_signed()) <= 0x4a88_79da {
                    if id == 0x4a88_79cc {
                        self.toggle_period_buttons([true, false, true, false]);
                        self.st.borrow_mut().balance_sheet_mode = 0;
                        c.update_balance_sheet_info(self);
                        return;
                    }
                    if id != 0x4a88_79cd {
                        return;
                    }
                } else {
                    if id == 0x4a88_79dc {
                        self.toggle_period_buttons([true, false, true, false]);
                        self.st.borrow_mut().balance_sheet_mode = 0;
                        c.update_balance_sheet_info(self);
                    } else if id == 0x4a88_79db {
                        self.st.borrow_mut().balance_sheet_page = false;
                        c.show_window(self);
                    }
                    return;
                }
            }
            // 0x4a8879cd and 0x4a8879dd: the annual balance.
            self.toggle_period_buttons([false, true, false, true]);
            self.st.borrow_mut().balance_sheet_mode = 1;
            c.update_balance_sheet_info(self);
            return;
        }
        if (id.cast_signed()) <= 0xaa4c_339b {
            if id.wrapping_sub(0xaa3a_c500) <= 15 {
                page(c, id.wrapping_sub(0xaa3a_c500));
            }
        } else if (id.cast_signed()) <= 0xaa4c_353a {
            if id == 0xaa4c_33e6 {
                self.accept_loan(c);
            } else if id == 0xaa4c_339c {
                if self.st.borrow().loan_first_visible < self.st.borrow().loan_count.wrapping_sub(4) {
                    {
                        let new_loan_first_visible = self.st.borrow().loan_first_visible.wrapping_add(2);
                        self.st.borrow_mut().loan_first_visible = new_loan_first_visible;
                    }
                }
                c.update_loan_display(self);
            }
        } else if id == 0xca4c_352f {
            c.cancel_taxes_window(self);
            c.remove_taxes_window(self);
        } else if id == 0xaa4c_353b {
            c.remove_taxes_window(self);
        }
    }

    /// Accepts the loan (button 0xaa4c33e6): builds a `LoanInfo` for the requested amount, with the monthly payment set to the full loan cost divided (unsigned) by the term in months (zero when the term is zero), and the term split into years and months (unsigned), each looked up via the city's budget simulator.
    /// Adds it to the loan list, increases the requested total by the amount and the loan count by one, then updates the loan display, takes pending loans and removes the loan window.
    fn accept_loan(&self, c: &mut dyn BudgetWinProcCalls) {
        let bs = || ctx().city().get_budget_simulator().expect("GetBudgetSimulator null (the original does not test)");
        let amount = self.st.borrow().loan_spinner_value.cast_unsigned();
        let cost = bs().get_full_cost_of_loan(i64::from(amount)).trunc::<u32>();
        let months = bs().get_loan_time_in_months().cast_unsigned();
        // A zero-month term has no monthly instalment.
        let payment = cost.checked_div(months).unwrap_or(0);
        let m = bs().get_loan_time_in_months().cast_unsigned();
        let months_left = m.wrapping_sub((m / 12).wrapping_mul(12));
        let years_left = bs().get_loan_time_in_months().cast_unsigned() / 12;
        self.pending_loans.borrow_mut().push(BudgetSimulator_LoanInfo {
            months_left: months_left.cast_signed(),
            years_left: years_left.cast_signed(),
            amount: i64::from(amount),
            amount_copy: i64::from(amount),
            monthly_payment: i64::from(payment),
        });
        {
            let new_loan_requested =
                self.st.borrow().loan_requested.wrapping_add(self.st.borrow().loan_spinner_value.cast_unsigned());
            self.st.borrow_mut().loan_requested = new_loan_requested;
        }
        {
            let new_loan_count = self.st.borrow().loan_count.wrapping_add(1);
            self.st.borrow_mut().loan_count = new_loan_count;
        }
        c.update_loan_display(self);
        c.take_pending_loans(self);
        c.remove_loan_window(self);
    }

    /// Return key in a tax text (second parameter 13): moves to the next tax text in the taxes window, wrapping within the twelve texts ((id - 255) % 12 + 256, signed division), selects its full text, scrolls it to the start and sets focus to it.
    fn text_edit_return(&self, p1: u64, c: &mut dyn BudgetWinProcCalls) {
        let parent = self.dialog_parent();
        let taxes = Self::child(&parent, TAXES_WINDOW_ID);
        let edit = c.window_from_handle(p1).expect("p1 null (the original does not test)");
        let id = edit.get_id().cast_signed();
        let offset = id.wrapping_sub(255);
        let next = offset.wrapping_sub((offset / 12).wrapping_mul(12)).wrapping_add(256);
        if let Some(w) = taxes.get_child_as_recursive(next.cast_unsigned(), IID_IGZWINTEXTEDIT) {
            let te = av_win::controls::text_edit::query_text_edit(&*w).expect("cIGZWinTextEdit");
            let n = te.get_text_length();
            te.set_selection(0, n);
            te.scroll_to_start();
            c.wm_set_focus(&w);
        }
    }

    /// Spinner value changed (message 0x682876c9). Starts by checking the city handle for null.
    /// The loan spinner (0x8a4c34d4) shows its value in control 0x0a4c3409 and its installment (monthly payment, times 12 in annual mode) in 0xca4c34e2, and stores the value as the requested amount.
    /// Spinners with IDs 0x200..0x20c (first parameter minus 0x200 at most 12, unsigned 64-bit) show the percentage string of the value (second parameter divided by 10, remainder 10) in text 0x100 + i, scroll it to the start, set tax rate i to value / 10 as a float, and recalculate taxes.
    fn spinner_value_changed(&self, p1: u64, p2: u64, c: &mut dyn BudgetWinProcCalls) {
        let mut s = EngineString::new();
        self.ensure_budget();
        if p1 == u64::from(LOAN_SPINNER) {
            c.set_formatted_amount_in_text_control(self, 0x0a4c_3409, p2.cast_signed());
            let city = ctx().city();
            let b = city.get_budget_simulator().expect("GetBudgetSimulator null (the original does not test)");
            let pay = b.get_monthly_payment_for_loan(p2.cast_signed());
            let v = if self.st.borrow().balance_sheet_mode == 0 { pay } else { (pay << 2).wrapping_mul(3) };
            c.set_formatted_amount_in_text_control(self, 0xca4c_34e2, v);
            self.st.borrow_mut().loan_spinner_value = (p2.trunc::<u32>()).cast_signed();
        }
        if p1.wrapping_sub(0x200) <= 12 {
            let q = p2 / 10;
            let a = (q.trunc::<u32>()).cast_signed();
            let b = (p2.trunc::<u32>()).wrapping_sub((q.trunc::<u32>()).wrapping_mul(10)).cast_signed();
            c.print_percentage_string(self, a, b, &mut s);
            let i = (p1.trunc::<u32>()).wrapping_sub(0x200);
            let parent = self.dialog_parent();
            if let Some(w) = parent.get_child_as_recursive(i.wrapping_add(0x100), IID_IGZWINTEXTEDIT) {
                let te = av_win::controls::text_edit::query_text_edit(&*w).expect("cIGZWinTextEdit");
                te.set_text_string(s.as_str(), false);
                te.scroll_to_start();
            }
            let rate = p2.to_f32_lossy() / 10.0f32;
            self.budget
                .borrow()
                .clone()
                .expect("this+0x28 null (the original does not test)")
                .set_tax_rate(i.cast_signed(), rate);
            c.set_taxes(self);
        }
    }

    /// Tax text lost focus: its text is trimmed and parsed as a decimal number. If the whole string is consumed, that becomes the rate as a float; otherwise the current rate for its tax type (via `sTaxTypeTable`) is kept.
    /// The spinner for the text (ID + 256 in the taxes window) is set to the rate in tenths, rounded to the nearest whole tenth, then read back, and the text is redisplayed as a percentage with the tenths digit.
    /// Text is converted as UTF-8 (lossy) because of the port's string type; only ASCII matters for taxes.
    fn text_edit_kill_focus(&self, p1: u64, c: &mut dyn BudgetWinProcCalls) {
        let edit = c.window_from_handle(p1).expect("p1 null (the original does not test)");
        let te = av_win::controls::text_edit::query_text_edit(&*edit).expect("cIGZWinTextEdit");
        let id = edit.get_id().cast_signed();
        let parent = self.dialog_parent();
        let taxes = Self::child(&parent, TAXES_WINDOW_ID);
        let mut s = EngineString::from_str(&String::from_utf8_lossy(&te.get_text()));
        s.trim();
        let Some(sw) = taxes.get_child_as_recursive(id.wrapping_add(256).cast_unsigned(), IID_IGZWINSPINNER) else {
            return;
        };
        let x = if let Some(d) = parse_whole_number(s.to_char().as_bytes()) {
            d.to_f32_lossy()
        } else {
            let b = self.budget.borrow().clone().expect("this+0x28 null (the original does not test)");
            b.get_tax_rate(TAX_TYPE_TABLE[id.wrapping_sub(256).wrap::<usize>()])
        };
        let sp = Self::as_spinner(&sw);
        sp.set_value(tax_rate_tenths(x).cast_signed());
        let v = sp.get_value();
        c.print_percentage_string(self, v / 10, v.wrapping_sub((v / 10).wrapping_mul(10)), &mut s);
        te.set_text_string(s.as_str(), false);
        te.scroll_to_start();
    }
}

impl av_win::win::WinProcInterface for BudgetUIWinProc {
    fn query_interface(&self, iid: u32) -> bool {
        iid == IID_IGZMESSAGETARGET2 || iid == IID_IGZWINPROC || iid == IID_IGZUNKNOWN
    }
    /// Handles messages for the dialog's own window only. Button command (type 3) goes through the tutorial filter (blocked) and handles the buttons; notifications 0xa2bf8ad5 and 0xa2bf8ad6 turn the budget notifications on and off; message 5 returns the window manager's modal state.
    /// The Return key and focus loss of the tax texts and the spinner are handled by the helpers above. Everything else returns false.
    fn do_win_proc_message(&self, win: &dyn av_win::win::WinInterface, msg: &mut av_win::message::Message) -> bool {
        self.do_win_proc_message_with(win, msg, &mut RealBudgetWinProcCalls)
    }
}

impl framework::message2::MessageTarget2Interface for BudgetUIWinProc {
    /// The funding-percentage and needed-funding messages set an internal flag. The animation tick, when that flag is set, clears it and updates balance sheet info. Always returns true.
    fn do_message(&self, msg: &framework::message2::MessageRef) -> bool {
        match_msg!(msg {
            msg::FundingPercentageChanged(_) | msg::NeededFundingChanged(_) => {
                self.st.borrow_mut().needs_update = true;
                true
            }
            msg::AnimationTick(_) if self.st.borrow().needs_update => {
                self.st.borrow_mut().needs_update = false;
                self.update_balance_sheet_info();
                true
            }
            _ => true,
        })
    }
}

impl Drop for BudgetUIWinProc {
    /// Frees the loan list, then releases the three held interface references.
    fn drop(&mut self) {
        self.pending_loans.borrow_mut().clear();
        drop(self.sub_budget.borrow_mut().take());
        drop(self.budget.borrow_mut().take());
        drop(self.win.borrow_mut().take());
    }
}

#[cfg(test)]
mod tests_set_taxes_and_balance_sheet;

#[cfg(test)]
mod tests_do_win_proc_message;

#[cfg(test)]
mod tests_show_hide_window;

#[cfg(test)]
mod tests_parse_whole_number {
    /// Behaviour: "7.5" is read whole and "7,5" is not, whatever the process locale.
    /// Why: the original on an English install reads in the "C" locale; the host `strtod` follows
    /// a Portuguese or German locale.
    #[test]
    fn the_decimal_mark_is_a_point() {
        assert_eq!(super::parse_whole_number(b"7.5"), Some(7.5));
        assert_eq!(super::parse_whole_number(b"7,5"), None);
        assert_eq!(super::parse_whole_number(b"7%"), None);
    }
}

#[cfg(test)]
mod tests_zero_loan_term {
    use super::*;

    struct Budget;
    impl framework::Object for Budget {}
    impl av_iface::FakeBudgetSimulatorInterface for Budget {
        fn get_full_cost_of_loan(&self, _amount: i64) -> i64 {
            5000
        }
        fn get_loan_time_in_months(&self) -> i32 {
            0
        }
    }

    struct City;
    impl framework::Object for City {}
    impl av_iface::FakeCityInterface for City {
        fn get_budget_simulator(&self) -> Option<Rc<dyn av_iface::BudgetSimulatorInterface>> {
            Some(Rc::new(Budget))
        }
    }

    struct Calls;
    impl BudgetWinProcCalls for Calls {
        fn update_loan_display(&mut self, _proc: &BudgetUIWinProc) {}
        fn take_pending_loans(&mut self, _proc: &BudgetUIWinProc) {}
        fn remove_loan_window(&mut self, _proc: &BudgetUIWinProc) {}
    }

    /// A tuning with a zero-month loan term must not divide by zero when a loan is accepted.
    #[test]
    fn accepting_a_loan_with_no_term_does_not_divide_by_zero() {
        ctx().set_city(Some(Rc::new(City) as Rc<dyn av_iface::CityInterface>));
        let proc = BudgetUIWinProc::zeroed();
        proc.st.borrow_mut().loan_spinner_value = 4000;
        proc.accept_loan(&mut Calls);
        let loans = proc.pending_loans.borrow();
        assert_eq!((loans[0].amount, loans[0].monthly_payment), (4000, 0));
        assert_eq!((loans[0].years_left, loans[0].months_left), (0, 0));
        ctx().set_city(None);
    }
}

#[cfg(test)]
mod state_tests {
    use super::*;

    #[test]
    fn state_is_send_sync() {
        fn ok<T: Send + Sync>() {}
        ok::<BudgetUiState>();
    }

    #[test]
    fn zeroed_dialog_has_every_flag_clear() {
        let p = BudgetUIWinProc::zeroed();
        let st = p.st.borrow();
        assert!(!st.visible && !st.needs_update && !st.balance_sheet_page && !st.notifications_registered);
        assert_eq!((st.ref_count, st.loan_count, st.balance_sheet_mode), (0, 0, 0));
        assert!(st.values.iter().all(|&v| v == 0) && st.tax_rates.iter().all(|&r| r == 0.0));
    }

    #[test]
    fn update_only_requests_a_refresh_while_visible() {
        let p = BudgetUIWinProc::zeroed();
        p.update();
        assert!(!p.st.borrow().needs_update);
        p.st.borrow_mut().visible = true;
        p.update();
        assert!(p.st.borrow().needs_update);
    }

    #[test]
    fn set_value12_stores_monthly_and_annual() {
        let p = BudgetUIWinProc::zeroed();
        p.set_value12(VALUES_BASE, VALUES_BASE + 8, 5);
        assert_eq!((p.value(VALUES_BASE), p.value(VALUES_BASE + 8)), (5, 60));
    }
}
