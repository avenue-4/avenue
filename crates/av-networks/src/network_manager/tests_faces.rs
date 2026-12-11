//! etapa A3: `GetNetworkTool` hands out the NetworkTool face, the crews are kept as the
//! NetworkConstructionCrew face, and `FindPipe`*Occupant hand out their primary bases.
use super::*;
use framework::message2::MessageTarget2Interface;
use framework::object::RoleLookup;

#[test]
fn get_network_tool_hands_out_the_tool_face() {
    let m = NetworkManager::blank();
    // Out of range (`cmp $0xc`): null, created or not.
    assert!(m.get_network_tool(NetworkManager_eNetworkType(13), true).is_none());
    assert!(m.get_network_tool(NetworkManager_eNetworkType(13), false).is_none());
    // Not created and none stored: null.
    assert!(m.get_network_tool(NetworkManager_eNetworkType(0), false).is_none());
    // Created: `new NetworkTool(type)` for the generic types, the face reaches the class.
    let t = m.get_network_tool(NetworkManager_eNetworkType(3), true).expect("new cSC4NetworkTool(3)");
    let class = t.role::<dyn crate::network_tool::NetworkToolClass>().expect("cSC4NetworkTool");
    assert_eq!(class.tool_base().network_type(), 3);
    assert!(class.underground().is_none());
    // 4 is PipeTool, 5 PowerLineTool, 7 SubwayTool.
    let p = m.get_network_tool(NetworkManager_eNetworkType(4), true).unwrap();
    let pipe = p.role::<dyn crate::network_tool::NetworkToolClass>().expect("cSC4PipeTool");
    assert_eq!(pipe.tool_base().network_type(), 4);
    assert!(pipe.underground().is_some());
    let s = m.get_network_tool(NetworkManager_eNetworkType(7), true).unwrap();
    let subway = s.role::<dyn crate::network_tool::NetworkToolClass>().expect("cSC4SubwayTool");
    assert_eq!(subway.tool_base().network_type(), 7);
    assert!(subway.underground().is_some());
    // Stored: the same object comes back without create.
    m.tools.borrow_mut()[3] = Some(t.clone());
    let again = m.get_network_tool(NetworkManager_eNetworkType(3), false).unwrap();
    assert!(Rc::ptr_eq(&again, &t));
}

#[test]
fn remove_or_replace_occupant_takes_the_base_tool_through_the_face() {
    let m = NetworkManager::blank();
    let tool = crate::network_tool::NetworkTool::blank_rc();
    let mut replaced = false;
    // A null occupant: false and `replaced` untouched (the face's static_cast worked).
    assert!(!NetworkManagerInterface::remove_or_replace_occupant(&*m, &*tool, None, &mut replaced));
    assert!(!replaced);
}

/// A derived tool (the pipe tool) is a NetworkTool too: the original's `static_cast` of a
/// PipeTool* reaches its base, as the concrete face does.
#[test]
fn remove_or_replace_occupant_takes_a_derived_tool_as_its_base() {
    let m = NetworkManager::blank();
    let pipe = crate::pipe_tool::PipeTool::new_rc();
    let mut replaced = false;
    assert!(!NetworkManagerInterface::remove_or_replace_occupant(&*m, &*pipe, None, &mut replaced));
    assert!(!replaced);
}

/// A crew whose Shutdown (slot 5) unregisters from the manager, as the real one does through
/// `SL::NetworkManager()`.
struct Crew {
    me: Weak<Crew>,
    manager: Rc<NetworkManager>,
    log: Rc<RefCell<Vec<u32>>>,
    id: u32,
}
impl Object for Crew {}
impl MessageTarget2Interface for Crew {
    fn do_message(&self, _msg: &MessageRef) -> bool {
        true
    }
}
impl av_iface::NetworkConstructionCrewInterface for Crew {
    fn init(&self, _: u32, _: f32, _: f32, _: u32, _: u32, _: PathInfoPathType) -> bool {
        true
    }
    fn shutdown(&self) -> bool {
        self.log.borrow_mut().push(self.id);
        let me = self.me.upgrade().map(|c| c as Rc<NetworkConstructionCrew>);
        self.manager.unregister_construction_crew(me.as_ref());
        true
    }
    fn static_init(&self) -> bool {
        true
    }
    fn static_shutdown(&self) -> bool {
        true
    }
}

fn crew(m: &Rc<NetworkManager>, log: &Rc<RefCell<Vec<u32>>>, id: u32) -> Rc<NetworkConstructionCrew> {
    Rc::new_cyclic(|w| Crew { me: w.clone(), manager: m.clone(), log: log.clone(), id }) as Rc<NetworkConstructionCrew>
}

#[test]
fn crews_register_unregister_and_shutdown_in_order() {
    let m = NetworkManager::blank();
    let log = Rc::new(RefCell::new(Vec::new()));
    let (a, b, c) = (crew(&m, &log, 1), crew(&m, &log, 2), crew(&m, &log, 3));
    m.register_construction_crew(Some(&a));
    m.register_construction_crew(Some(&b));
    m.register_construction_crew(Some(&c));
    assert_eq!(m.crews.borrow().len(), 3);
    // Unregister erases the first equal pointer only.
    m.unregister_construction_crew(Some(&b));
    assert_eq!(m.crews.borrow().len(), 2);
    assert!(Rc::ptr_eq(&m.crews.borrow()[1], &c));
    // A pointer not in the vector: nothing.
    let other = crew(&m, &log, 9);
    m.unregister_construction_crew(Some(&other));
    m.unregister_construction_crew(None);
    assert_eq!(m.crews.borrow().len(), 2);
    // DoMessage 651370178: front()->Shutdown() until empty.
    m.shutdown_crews();
    assert!(m.crews.borrow().is_empty());
    assert_eq!(*log.borrow(), vec![1, 3]);
}

#[test]
fn the_real_crew_registers_its_face() {
    // Register keeps the crew's own allocation (Unregister compares addresses).
    let m = NetworkManager::blank();
    let real = crate::network_construction_crew::NetworkConstructionCrew::new_rc();
    let face: Rc<NetworkConstructionCrew> = real.clone();
    m.register_construction_crew(Some(&face));
    assert_eq!(Rc::as_ptr(&m.crews.borrow()[0]).cast::<u8>(), Rc::as_ptr(&real).cast::<u8>());
    m.unregister_construction_crew(Some(&face));
    assert!(m.crews.borrow().is_empty());
}
