use super::*;

#[test]
fn test_parameter_set_basic() {
    let mut ps = CommandParameterSet::new();
    assert!(ps.is_empty());

    ps.append(VariantValue::from(42i32));
    ps.append(VariantValue::from(3.14f64));
    ps.append(VariantValue::from(true));

    assert_eq!(ps.count(), 3);
    assert_eq!(ps.get(0).and_then(super::super::variant::VariantValue::as_i64), Some(42));
    assert!(!ps.is_empty());
}

#[test]
fn test_parameter_set_modify() {
    let mut ps = CommandParameterSet::new();
    ps.append(VariantValue::from(1i32));
    ps.append(VariantValue::from(2i32));
    ps.append(VariantValue::from(3i32));

    ps.set(1, VariantValue::from(20i32));
    assert_eq!(ps.get(1).and_then(super::super::variant::VariantValue::as_i64), Some(20i64));

    ps.remove(0);
    assert_eq!(ps.count(), 2);
    assert_eq!(ps.get(0).and_then(super::super::variant::VariantValue::as_i64), Some(20i64));
}

#[test]
fn test_command_server_register_send() {
    let mut server = CommandServerImpl::new();

    let called = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let called_clone = called.clone();

    server.register_command_fn("TestCmd", move |name, params| {
        assert_eq!(name, "TestCmd");
        assert_eq!(params.count(), 1);
        called_clone.store(true, std::sync::atomic::Ordering::SeqCst);
        true
    });

    assert!(server.has_command("testcmd"));
    assert_eq!(server.command_count(), 1);

    let mut params = CommandParameterSet::new();
    params.append(VariantValue::from(42i32));

    assert!(server.send_command("TestCmd", &params));
    assert!(called.load(std::sync::atomic::Ordering::SeqCst));
}

#[test]
fn test_command_server_unknown() {
    let server = CommandServerImpl::new();
    let params = CommandParameterSet::new();
    assert!(!server.send_command("Unknown", &params));
}

#[test]
fn test_command_server_unregister() {
    let mut server = CommandServerImpl::new();
    server.register_command_fn("cmd", |_, _| true);
    assert!(server.has_command("cmd"));
    assert!(server.unregister_command("cmd"));
    assert!(!server.has_command("cmd"));
}

#[test]
fn test_duplicate_register_fails() {
    let mut server = CommandServerImpl::new();
    assert!(server.register_command_fn("cmd", |_, _| true));
    assert!(!server.register_command_fn("cmd", |_, _| false));
}
