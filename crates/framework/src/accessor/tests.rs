use super::*;

#[test]
fn test_service_descriptor_constants() {
    assert_eq!(SVC_FILE_SYSTEM.service_id, 544416093);
    assert_eq!(SVC_FILE_SYSTEM.iid, 3760207456);
    assert_eq!(SVC_MESSAGE_SERVER2.service_id, 83526747);
    assert_eq!(SVC_LANGUAGE_MGR.service_id, 1142837360);
    assert_eq!(SVC_LANGUAGE_MGR.iid, 5552085);
    assert_eq!(SVC_WIN_MGR.iid, 1444);
}

struct DummyService;
impl ServiceObject for DummyService {}

#[test]
fn test_locator_register_get() {
    let mut loc = ServiceLocator::new();
    loc.register(SVC_FILE_SYSTEM, DummyService);
    assert!(loc.get(&SVC_FILE_SYSTEM).is_some());
    assert!(loc.get(&SVC_GRAPHIC_SYSTEM).is_none());
}

#[test]
fn test_locator_dirs() {
    let mut loc = ServiceLocator::new();
    loc.set_app_dir("/Applications/SimCity 4");
    loc.set_data_dir("/Users/test/SimCity 4");
    assert_eq!(loc.app_dir().to_str().unwrap(), "/Applications/SimCity 4");
    assert_eq!(loc.data_dir().to_str().unwrap(), "/Users/test/SimCity 4");
}
