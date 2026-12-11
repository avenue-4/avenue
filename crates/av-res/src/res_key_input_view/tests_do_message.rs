use super::*;

const TYPE: u32 = 0x6534284a;
const GROUP: u32 = 0xa1b2c3d4;

thread_local! {
    static OUT: RefCell<String> = const { RefCell::new(String::new()) };
}

fn view(instance: u32) -> Rc<ResKeyInputView> {
    ResKeyInputView::new(&PersistResourceKey { type_id: TYPE, group_id: GROUP, instance_id: instance })
}

/// A text-changed notification from control `0xe83b22ee` (-398777618) updates the resource
/// key's instance ID from the instance text edit.
#[test]
fn do_message_updates_instance_id_on_original_edit_id() {
    let (wm, _gs) = av_win::testing::setup(800, 600);
    let v = view(1);
    let inst_edit: WinRef = av_win::controls::text_edit::new_text_edit(0);
    inst_edit.set_id(0xe83b_22ee);
    query_text_edit(&*inst_edit).unwrap().set_text_string("42", false);
    wm.get_main_window().unwrap().child_add(&inst_edit);
    let sp = services::wcm().unwrap().create_spinner(SPINNER_ID, 0, 1, 65535, 1, 1).unwrap();
    v.child_add(&sp);
    let name_edit: WinRef = av_win::controls::text_edit::new_text_edit(0);
    let label: WinRef = av_win::controls::text::new_text();
    *v.instance_edit.borrow_mut() = Some(inst_edit.clone());
    *v.name_edit.borrow_mut() = Some(name_edit);
    *v.file_label.borrow_mut() = Some(label);
    let h = av_win::win::handle_of(Some(&inst_edit));
    let mut msg = Message::new(av_win::controls::text_edit::notify::CHANGED, h, 0, 0);
    assert!(WinInterface::do_message(&*v, &mut msg));
    assert_eq!(v.key.get().instance_id, 42);
    av_win::services::clear_all();
}
