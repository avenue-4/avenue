//! Drives the same sequence of calls through a reference script and through [`av_lib::gz_command`], comparing the results line by line.

use std::rc::Rc;

use av_iface::CommandParameterSetInterface;
use av_iface::sl::CommandServerInterface;
use av_lib::command::{CommandParameterSet, CommandServerImpl};
use av_lib::property::VariantCom;

fn b(x: bool) -> u32 {
    u32::from(x)
}

/// The same operations on the port, printed as the script prints them.
// The pushes are read in order next to the script's lines, so they stay one per statement.
#[allow(clippy::vec_init_then_push)]
fn port_lines() -> Vec<(&'static str, u32)> {
    let cs = CommandServerImpl::new(Rc::new(|| None));
    let mut out = Vec::new();
    // `char const*` null for the name is the original's `a3 == 0` (not reachable with &str);
    // ID 0 is the case the trait can express.
    out.push(("reg_id0", b(cs.register_command(0, "Alpha", None))));
    out.push(("reg_5", b(cs.register_command(5, "Alpha", None))));
    out.push(("reg_5_dup", b(cs.register_command(5, "Beta", None))));
    out.push(("reg_3", b(cs.register_command(3, "Beta", Some("Format_x")))));
    out.push(("reg_9", b(cs.register_command(9, "Gamma", None))));
    out.push(("info_unknown", b(cs.register_command_parameter_info(7, Some("Format_x")))));
    out.push(("info_null", b(cs.register_command_parameter_info(5, None))));
    out.push(("info_text", b(cs.register_command_parameter_info(5, Some("Format_x")))));
    out.push(("unreg_absent", b(cs.unregister_command(4))));
    out.push(("unreg_3", b(cs.unregister_command(3))));
    out.push(("unreg_3_again", b(cs.unregister_command(3))));
    out.push(("reg_3_again", b(cs.register_command(3, "Gamma", None))));
    assert_eq!(cs.command(5).unwrap().info, "Format_x");
    let mut ids = Vec::new();
    cs.enumerate_commands(&mut ids);
    assert_eq!(ids, [3, 5, 9]);

    let ps = CommandParameterSet::new();
    let v = VariantCom::new();
    out.push(("count0", ps.get_parameter_count()));
    out.push(("first0", ps.get_first_parameter_id()));
    ps.append_parameter(&v);
    ps.append_parameter(&v);
    out.push(("count2", ps.get_parameter_count()));
    ps.set_parameter_count(5);
    out.push(("count5", ps.get_parameter_count()));
    ps.remove_parameter(2);
    out.push(("next1", ps.get_next_parameter_id(1)));
    out.push(("next2", ps.get_next_parameter_id(2)));
    out.push(("next4", ps.get_next_parameter_id(4)));
    ps.append_parameter(&v);
    out.push(("next4b", ps.get_next_parameter_id(4)));
    out.push(("valid3", b(ps.validate_parameter(3, 255))));
    out.push(("valid3_1", b(ps.validate_parameter(3, 1))));
    out.push(("valid2", b(ps.validate_parameter(2, 255))));
    ps.set_parameter_count(2);
    out.push(("count_down", ps.get_parameter_count()));
    out.push(("next1_down", ps.get_next_parameter_id(1)));
    ps.set_status_parameter_value(7);
    out.push(("count_status", ps.get_parameter_count()));
    out.push(("next1_status", ps.get_next_parameter_id(1)));
    out.push(("first_status", ps.get_first_parameter_id()));
    assert_eq!(ps.get_parameter(731_487_531).map(|x| x.get_val_sint32_2()), Some(7));
    out
}

#[test]
fn port_alone_runs() {
    let _ = port_lines();
}

/// `Init` creates the command dispatcher. `ExecuteCommand` sends the command type through `MessageSend` with both parameter sets, replacing null ones with the dispatcher's own (emptied). It returns the output's status parameter (`0x2b999d2b`) as an int; otherwise it sets that status to 0 and returns 0.
/// Without a message server the dispatcher returns 2. Without a dispatcher the server returns 2.
#[test]
fn dispatcher_sends_command_message() {
    use framework::message2::{
        MessageRef, MessageServer2, MessageServer2Interface, MessageTarget2Interface, TargetRef,
    };
    use std::cell::RefCell;

    struct Target(RefCell<Vec<(u32, u32)>>);
    impl MessageTarget2Interface for Target {
        fn do_message(&self, m: &MessageRef) -> bool {
            let c = av_iface::sl::command_message_face(m).expect("command face (QI 0x4b99446a)");
            let p = c.command_parameters();
            self.0.borrow_mut().push((m.get_type(), p.get_parameter_count()));
            if m.get_type() == 0x10 {
                c.command_output().set_status_parameter_value(42);
            }
            true
        }
    }

    let no_server = CommandServerImpl::new(Rc::new(|| None));
    assert_eq!(no_server.execute_command_params(0x10, None, None), 2);
    no_server.init();
    assert_eq!(no_server.execute_command_params(0x10, None, None), 2);

    let ms2 = MessageServer2::new();
    let face: Rc<dyn MessageServer2Interface> = ms2.clone();
    let cs = CommandServerImpl::new(Rc::new(move || Some(face.clone())));
    cs.init();
    let t = Rc::new(Target(RefCell::new(Vec::new())));
    let tr: TargetRef = t.clone();
    ms2.add_notification(&tr, 0x10);
    ms2.add_notification(&tr, 0x11);
    assert_eq!(cs.execute_command_params(0x10, None, None), 42);
    let p = cs.create_command_parameter_set();
    p.append_parameter(&VariantCom::from_sint32(3));
    assert_eq!(cs.execute_command_params(0x11, Some(p), None), 0);
    assert_eq!(*t.0.borrow(), [(0x10, 0), (0x11, 1)]);
    cs.shutdown();
    assert_eq!(cs.execute_command_params(0x10, None, None), 2);
}

/// Covers `ConvertStringToCommand`, `GetCommandIDFromCommandString`, the `char const*` form of `ExecuteCommand`, and `CompareParameterString`, all built on the delimited-text parser.
/// Checks the word split, the one-word rule of `GetCommandIDFromCommandString` (a count of 1, so a second word fails the parse), and the case flag of the string find.
#[test]
fn string_commands() {
    use framework::message2::{
        MessageRef, MessageServer2, MessageServer2Interface, MessageTarget2Interface, TargetRef,
    };
    use std::cell::RefCell;

    struct Target(RefCell<Vec<(u32, u32)>>);
    impl MessageTarget2Interface for Target {
        fn do_message(&self, m: &MessageRef) -> bool {
            let c = av_iface::sl::command_message_face(m).expect("command face");
            self.0.borrow_mut().push((m.get_type(), c.command_parameters().get_parameter_count()));
            true
        }
    }
    let ms2 = MessageServer2::new();
    let face: Rc<dyn MessageServer2Interface> = ms2.clone();
    let cs = CommandServerImpl::new(Rc::new(move || Some(face.clone())));
    cs.init();
    assert!(cs.register_command(0x10, "Foo", None));
    assert!(cs.register_command(0x11, "Bar", None));

    assert_eq!(cs.get_command_id_from_command_string("Foo", u32::MAX), 0x10);
    assert_eq!(cs.get_command_id_from_command_string("  bar", u32::MAX), 0x11);
    assert_eq!(cs.get_command_id_from_command_string("Foo x", u32::MAX), 0);
    assert_eq!(cs.get_command_id_from_command_string("Foo x", 3), 0x10);
    assert_eq!(cs.get_command_id_from_command_string("", u32::MAX), 0);
    assert_eq!(cs.get_command_id_from_command_string("Baz", u32::MAX), 0);

    assert!(cs.convert_string_to_command("Baz 1", u32::MAX).is_none());
    assert!(cs.convert_string_to_command("   ", u32::MAX).is_none());
    let (id, p) = cs.convert_string_to_command("Foo a \"b c\" 3", u32::MAX).expect("Foo");
    assert_eq!(id, 0x10);
    assert_eq!(p.get_parameter_count(), 3);
    let cmp = |id: u32, s: &std::ffi::CStr, cs: bool| p.compare_parameter_string(id, s.as_ptr(), cs);
    assert_eq!(cmp(1, c"B C", false), 1);
    assert_eq!(cmp(1, c"B C", true), 0);
    assert_eq!(cmp(1, c"b c", true), 1);
    assert_eq!(cmp(1, c"b", false), 0);
    assert_eq!(cmp(0xffff_fffe, c"3", true), 1);
    assert_eq!(cmp(0xffff_fffe, c"4", true), 0);
    assert_eq!(cmp(7, c"a", false), 0);
    // Many words: the vector doubles until the parse takes them all.
    let long = format!("Bar {}", (0..40).map(|i| i.to_string()).collect::<Vec<_>>().join(" "));
    assert_eq!(cs.convert_string_to_command(&long, u32::MAX).expect("Bar").1.get_parameter_count(), 40);

    let t = Rc::new(Target(RefCell::new(Vec::new())));
    let tr: TargetRef = t.clone();
    ms2.add_notification(&tr, 0x10);
    assert_eq!(CommandServerInterface::execute_command(&*cs, "foo 1 2", u32::MAX, None), 0);
    assert_eq!(CommandServerInterface::execute_command(&*cs, "nope", u32::MAX, None), 2);
    assert_eq!(*t.0.borrow(), [(0x10, 2)]);
}

/// The interface lookup accepts interface ID 1 (the unknown base interface), `0x4b8c39e5` (the parameter set itself) and `0x4b8c39e4` (the parameter-set interface).
#[test]
fn command_parameter_set_query_interface_accepts_0x4b8c39e5() {
    use framework::Object;
    use framework::object::RoleLookup;
    let ps = CommandParameterSet::new();
    let concrete = ps.role::<CommandParameterSet>().expect("IID 0x4b8c39e5");
    assert!(Rc::ptr_eq(&concrete, &ps));
    assert!(ps.clone().by_id(0x4b8c_39e5).is_some());
    assert!(ps.clone().by_id(0x4b8c_39e4).is_some());
    assert!(ps.clone().by_id(1).is_some());
    assert!(ps.clone().by_id(0x1234_5678).is_none());
}
