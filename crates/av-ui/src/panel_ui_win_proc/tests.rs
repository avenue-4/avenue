use super::*;
use ::av_automata::view_input_control_player_drive::CommandServerExecute;
use av_iface::View3DWinInterface;
use std::cell::RefCell;

use ::av_networks::fakes::FakeView3DWinInterface;

struct FakeCs(RefCell<Vec<u32>>);
impl CommandServerExecute for FakeCs {
    fn execute_command_id(&self, command: u32) -> bool {
        self.0.borrow_mut().push(command);
        true
    }
    fn unregister_commands(&self, _: &[(u32, &str)]) {
        unreachable!()
    }
    fn convert_command_to_string(
        &self,
        _: u32,
        _: &dyn av_iface::CommandParameterSetInterface,
        _: &mut av_iface::EngineString,
    ) -> bool {
        unreachable!()
    }
    fn create_command_parameter_set(&self) -> Rc<dyn av_iface::CommandParameterSetInterface> {
        unreachable!()
    }
    fn enumerate_commands(&self, _: &mut Vec<u32>) {
        unreachable!()
    }
    fn execute_command(
        &self,
        _: &str,
        _: u32,
        _: Option<&std::rc::Rc<dyn av_iface::CommandParameterSetInterface>>,
    ) -> i32 {
        unreachable!()
    }
    fn execute_command_formatted(
        &self,
        _: &str,
        _: Option<&std::rc::Rc<dyn av_iface::CommandParameterSetInterface>>,
        _: &[i32],
    ) -> i32 {
        unreachable!()
    }
    fn execute_command_params(
        &self,
        _: u32,
        _: Option<Rc<dyn av_iface::CommandParameterSetInterface>>,
        _: Option<Rc<dyn av_iface::CommandParameterSetInterface>>,
    ) -> i32 {
        unreachable!()
    }
    fn get_command_dispatcher(&self) -> Option<Rc<dyn av_iface::sl::CommandDispatcher>> {
        unreachable!()
    }
    fn get_command_id(&self, _: &av_iface::EngineString) -> u32 {
        unreachable!()
    }
    fn get_command_info(&self, _: u32, _: &mut av_iface::EngineString, _: Option<&mut av_iface::EngineString>) -> bool {
        unreachable!()
    }
    fn register_command(&self, _: u32, _: &str, _: Option<&str>) -> bool {
        unreachable!()
    }
    fn register_command_generator(&self, _: Option<Rc<dyn av_iface::sl::CommandGeneratorInterface>>) -> bool {
        unreachable!()
    }
    fn register_command_parameter_info(&self, _: u32, _: Option<&str>) -> bool {
        unreachable!()
    }
    fn register_commands(&self, _: &[(u32, &str, Option<&str>)], _: u32) -> bool {
        unreachable!()
    }
    fn set_command_dispatcher(&self, _: Option<Rc<dyn av_iface::sl::CommandDispatcher>>) -> bool {
        unreachable!()
    }
    fn unregister_command(&self, _: u32) -> bool {
        unreachable!()
    }
    fn unregister_command_generator(&self, _: Option<Rc<dyn av_iface::sl::CommandGeneratorInterface>>) -> bool {
        unreachable!()
    }
}

/// A message of type `3` whose `p1` equals `0x287259f6` (678582774) dispatches the button's command.
#[test]
fn do_win_proc_message_accepts_original_button_p1() {
    let view = FakeView3DWinInterface::new("v");
    ctx().set_view3d(Some(view as Rc<dyn View3DWinInterface>));
    let cs = Rc::new(FakeCs(RefCell::new(Vec::new())));
    ctx().set_command_server(Some(cs.clone() as Rc<dyn CommandServerExecute>));
    let proc = PanelUIWinProc::new();
    let win = av_win::win::new_gzwin();
    let mut bad = Message::new(3, 0x2872_0ff6, 2_317_198_933, 0);
    assert!(!proc.do_win_proc_message(&*win, &mut bad));
    assert!(cs.0.borrow().is_empty());
    let mut good = Message::new(3, 0x2872_59f6, 2_317_198_933, 0);
    assert!(proc.do_win_proc_message(&*win, &mut good));
    assert_eq!(*cs.0.borrow(), vec![1_788_042_827]);
    ctx().set_command_server(None);
    ctx().set_view3d(None);
    let _ = ::av_networks::fakes::log_take();
}

/// Behaviour: the panel procedure answers none of the generic window's paint messages (`PAINT_BEGIN`, `PAINT`,
/// `PAINT_END`) through either message method and runs no command for them, even with the 3D view set and a button
/// id in the message; it declares its paint pure without hashing anything. Why: the side panels (0xc991eda8 and the
/// others the city view adds) carry this procedure only for their buttons' commands, so their pixels are the generic
/// window's default paint and the redraw skip may skip them when clean.
#[test]
fn the_panel_procedure_leaves_the_paint_messages_alone_and_declares_a_pure_paint() {
    use std::hash::Hasher;
    let view = FakeView3DWinInterface::new("v");
    ctx().set_view3d(Some(view as Rc<dyn View3DWinInterface>));
    let cs = Rc::new(FakeCs(RefCell::new(Vec::new())));
    ctx().set_command_server(Some(cs.clone() as Rc<dyn CommandServerExecute>));
    let proc = PanelUIWinProc::new();
    let win = av_win::win::new_gzwin();
    use av_win::controls::r#gen::msg_type::{PAINT, PAINT_BEGIN, PAINT_END};
    for t in [PAINT_BEGIN, PAINT, PAINT_END] {
        let mut m = Message::new(t, MSG_BUTTON_P1, 2_317_198_933, 0);
        assert!(!proc.do_win_proc_message(&*win, &mut m), "{t:#x} not answered");
        assert!(!proc.do_win_msg(&*win, t, MSG_BUTTON_P1, 2_317_198_933, 0, None), "{t:#x} not answered");
    }
    assert!(cs.0.borrow().is_empty(), "no command ran");
    let mut h = std::hash::DefaultHasher::new();
    let before = h.finish();
    assert!(proc.paint_state(&mut h), "a pure paint");
    assert_eq!(h.finish(), before, "nothing of its own to hash");
    ctx().set_command_server(None);
    ctx().set_view3d(None);
    let _ = ::av_networks::fakes::log_take();
}
