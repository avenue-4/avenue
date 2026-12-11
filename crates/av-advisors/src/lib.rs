//! `Advisors`: port of the original game module (sc4plan --prepare).

/// The three `MySim` tools (`ChangeHouse`, `ChangeJob`, `MoveIn`) provide their own `Object` and input-control faces. They override the same slots (Init, Shutdown, `ShouldStack`, `OnKeyDown`, `OnMouseDownL`, `OnMouseMove`, `OnMouseExit`), which dispatch to each tool's own methods. All other slots fall through to the shared base view-input control (`base`).
/// The interface lookup and the reference count are inherited from that base. `FinalRelease` calls the virtual Shutdown, which resolves to the tool's override.
macro_rules! my_sim_tool_view_input_control {
    ($ty:ty) => {
        impl $ty {
            /// The control as a COM object: in its `Rc`, which interface lookup hands out.
            pub fn into_rc(self) -> std::rc::Rc<Self> {
                let rc = std::rc::Rc::new(self);
                rc.me.set(&rc);
                rc
            }
        }

        impl av_iface::Object for $ty {
            // The interface lookup is inherited from the base view-input control and serves the `Object` and input-control faces.
            // `AddRef` is a clone of the `Rc` the face holds.
            framework::interfaces! { $ty {
                dyn av_iface::Object,
                dyn av_iface::ViewInputControlInterface,
            } }
            // AddRef / Release / RefCount: the count is behaviour (its last Release acts)
            fn count_op(&self, op: framework::refcount::Op) -> u32 {
                match op {
                    // Adds a reference by delegating to the base view-input control.
                    framework::refcount::Op::AddRef => self.base.add_ref(),
                    // Releases a reference, inherited from the base view-input control.
                    framework::refcount::Op::Release => {
                        self.base.release_with(|| self.base.final_release_with(|| <$ty>::shutdown(self)))
                    }
                    framework::refcount::Op::Get => self.base.ref_count.get(),
                }
            }
        }

        impl av_iface::ViewInputControlInterface for $ty {
            #[doc = "`Init()`"]
            fn init(&self) -> bool {
                <$ty>::init(self)
            }
            #[doc = "`Shutdown()`"]
            fn shutdown(&self) -> bool {
                <$ty>::shutdown(self)
            }
            fn get_id(&self) -> u32 {
                av_iface::ViewInputControlInterface::get_id(&self.base)
            }
            fn set_id(&self, id: u32) {
                av_iface::ViewInputControlInterface::set_id(&self.base, id)
            }
            fn get_cursor(&self) -> Option<std::rc::Rc<dyn av_iface::CursorInterface>> {
                av_iface::ViewInputControlInterface::get_cursor(&self.base)
            }
            fn set_cursor(&self, cursor: Option<&std::rc::Rc<dyn av_iface::CursorInterface>>) {
                av_iface::ViewInputControlInterface::set_cursor(&self.base, cursor)
            }
            fn set_cursor_by_id(&self, cursor_id: u32) {
                av_iface::ViewInputControlInterface::set_cursor_by_id(&self.base, cursor_id)
            }
            fn set_window(&self, window: Option<&std::rc::Rc<dyn av_iface::WinInterface>>) {
                av_iface::ViewInputControlInterface::set_window(&self.base, window)
            }
            fn is_self_scrolling_view(&self) -> bool {
                av_iface::ViewInputControlInterface::is_self_scrolling_view(&self.base)
            }
            #[doc = "`ShouldStack()`"]
            fn should_stack(&self) -> bool {
                <$ty>::should_stack(self)
            }
            fn on_character(&self, ch: i8) -> bool {
                av_iface::ViewInputControlInterface::on_character(&self.base, ch)
            }
            #[doc = "OnKeyDown(unsigned int, unsigned int)"]
            fn on_key_down(&self, vkey: u32, modifiers: u32) -> bool {
                <$ty>::on_key_down(self, vkey, modifiers)
            }
            fn on_key_up(&self, vkey: u32, modifiers: u32) -> bool {
                av_iface::ViewInputControlInterface::on_key_up(&self.base, vkey, modifiers)
            }
            #[doc = "OnMouseDownL(int, int, unsigned int)"]
            fn on_mouse_down_l(&self, x: i32, y: i32, modifiers: u32) -> bool {
                <$ty>::on_mouse_down_l(self, x, y, modifiers)
            }
            fn on_mouse_down_r(&self, x: i32, y: i32, modifiers: u32) -> bool {
                av_iface::ViewInputControlInterface::on_mouse_down_r(&self.base, x, y, modifiers)
            }
            fn on_mouse_up_l(&self, x: i32, y: i32, modifiers: u32) -> bool {
                av_iface::ViewInputControlInterface::on_mouse_up_l(&self.base, x, y, modifiers)
            }
            fn on_mouse_up_r(&self, x: i32, y: i32, modifiers: u32) -> bool {
                av_iface::ViewInputControlInterface::on_mouse_up_r(&self.base, x, y, modifiers)
            }
            #[doc = "OnMouseMove(int, int, unsigned int)"]
            fn on_mouse_move(&self, x: i32, y: i32, modifiers: u32) -> bool {
                <$ty>::on_mouse_move(self, x, y, modifiers)
            }
            fn on_mouse_wheel(&self, x: i32, y: i32, modifiers: u32, wheel_delta: i32) -> bool {
                av_iface::ViewInputControlInterface::on_mouse_wheel(&self.base, x, y, modifiers, wheel_delta)
            }
            #[doc = "`OnMouseExit()`"]
            fn on_mouse_exit(&self) -> bool {
                <$ty>::on_mouse_exit(self)
            }
            fn activate(&self) {
                av_iface::ViewInputControlInterface::activate(&self.base)
            }
            fn deactivate(&self) {
                av_iface::ViewInputControlInterface::deactivate(&self.base)
            }
            fn am_capturing(&self) -> bool {
                av_iface::ViewInputControlInterface::am_capturing(&self.base)
            }
        }
    };
}

#[macro_use]
mod plain_state;
pub mod advice;
pub mod classes;
pub use classes::CLASSES;
pub mod advice_api;
pub mod advice_apiui;
pub mod advice_subject;
pub mod advisor;
pub mod advisor_city_planning;
pub mod advisor_city_situations;
pub mod advisor_finance;
pub mod advisor_hq;
pub mod advisor_safety;
pub mod advisor_system;
pub mod advisor_traffic;
pub mod advisor_ui_advisor_win_proc;
pub mod advisor_ui_image_win_proc;
pub mod advisor_utility;
pub mod advisors_helper;
pub mod catalog_item;
pub mod city_situation_advice;
pub mod generic_dialog_win_proc;
pub mod my_sim;
pub mod my_sim_agent_simulator;
pub mod my_sim_balloon_advice;
pub mod my_sim_balloon_ui;
pub mod my_sim_dispatch;
pub mod my_sim_input_contro_change_house;
pub mod my_sim_input_contro_change_job;
pub mod my_sim_input_control_dispatch;
pub mod my_sim_input_control_move_in;
pub mod my_sim_pool;
pub mod my_street_sim;
pub mod my_street_sim_input_control;
pub mod n_ui;
pub mod persist_resource_key_filter_by_type_and_group;
pub mod reward_advice;
mod thread_state;
pub mod tutorial_system;
pub mod tutorial_task;
pub mod tutorial_ui_win_proc;
pub mod win_callout_box;
pub mod win_catalog_view;
