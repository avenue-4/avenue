//! The game's objects as the slot objects ([`HObj`]) the audio event handler drives: the messages
//! the servers deliver, the COM objects in their `Object` slot (occupants, network occupants,
//! automata, pylons), the scape manager, the sound events and the modal windows.
//!
//! Unlike the original game, each face maps only the slots the handler calls on that interface.
//! [`HObj::identity`] is the wrapped object's address, so the instance ids the handler derives from
//! a pointer (`id32`) stay the same for the same object across messages, as the original's pointers
//! do.

use super::*;
use av_iface::{
    AudioScapeManagerInterface, AutomatonInterface, NetworkOccupantInterface, OccupantInterface,
    PylonOccupantInterface, Vector3,
};
use framework::Object;
use framework::message2::{Message2, MessageRef};

fn int(args: &[A], i: usize) -> u64 {
    match args.get(i) {
        Some(A::I(v)) => *v,
        _ => 0,
    }
}

fn thin<T: ?Sized>(p: *const T) -> usize {
    p.cast::<()>() as usize
}

fn out3(p: [f32; 3]) -> R {
    R { i: 1, out: [p[0].to_bits(), p[1].to_bits(), p[2].to_bits(), 0], ..Default::default() }
}

/// Message-port slot accessors for any port message: `GetType`/`SetType` for the message type; `GetHasData1`..`GetHasData3` and `GetData1`..`GetData3` for the three data slots; `GetVoid1`/`GetVoid2` for the `Object` objects the sender kept; `SetData1` to set the first data slot; and `GetUnknown` for the message's unknown object.
/// The interface lookup is left to the caller, which knows which face it is.
pub(super) fn message_slots(m: &dyn Message2, off: u16, args: &[A]) -> R {
    let mut r = R::default();
    match off {
        0x8 | 0x10 => r.i = 1,
        0x20 => r.i = u64::from(m.get_type()),
        0x28 => m.set_type(int(args, 0).trunc::<u32>()),
        0x40 => r.i = u64::from(m.get_has_data(1)),
        0x48 => r.i = m.get_data(1),
        0x50 => r.obj = m.get_void_object(1).map(unknown_obj),
        0x58 => m.set_data(1, int(args, 0)),
        0x68 => r.i = u64::from(m.get_has_data(2)),
        0x70 => r.i = m.get_data(2),
        0x78 => r.obj = m.get_void_object(2).map(unknown_obj),
        0x90 => r.i = u64::from(m.get_has_data(3)),
        0x98 => r.i = m.get_data(3),
        0x100 => r.obj = m.get_unknown().map(unknown_obj),
        _ => {}
    }
    r
}

/// The object of a message's Object/void slot: a [`SlotObject`] hands back the slot object it
/// carries, any other COM object its [`UnknownObj`] face.
pub fn unknown_obj(u: Rc<dyn Object>) -> Rc<dyn HObj> {
    if let Some(s) = SlotObject::concrete(&u) {
        return s.obj.clone();
    }
    Rc::new(UnknownObj(u))
}

/// A message delivered by a server to the handler is exposed as the handler's message pointer.
/// The interface lookup for the standard message interface or for the base unknown interface returns the message itself.
pub struct GameMessageObj(pub MessageRef);

impl HObj for GameMessageObj {
    fn identity(&self) -> usize {
        thin(Rc::as_ptr(&self.0))
    }
    fn vcall(&self, off: u16, args: &[A]) -> R {
        if off == 0x0 {
            let iid = int(args, 0).trunc::<u32>();
            let mut r = R::default();
            if iid == IID_IGZ_MESSAGE2_STANDARD || iid == IID_IGZUNKNOWN {
                r.i = 1;
                r.obj = Some(Rc::new(GameMessageObj(self.0.clone())));
            }
            return r;
        }
        message_slots(&*self.0, off, args)
    }
}

/// A COM object of a message's `Object` slot: its interface lookup for the interfaces the
/// handler asks for. Network occupant 0xa821ef94 (`HandleConstructionMessages`), occupant
/// 0x26bb767e (`OccupantInterface`, construction and automata), automaton 0xa9b40f05
/// (`HandleAutomataMessages`), pylon occupant 0xc9b6d7d6 (`HandleDispatchManagerMessages`);
/// any other IID answers false.
pub struct UnknownObj(pub Rc<dyn Object>);

impl HObj for UnknownObj {
    fn unknown(&self) -> Option<Rc<dyn Object>> {
        Some(self.0.clone())
    }
    fn identity(&self) -> usize {
        thin(Rc::as_ptr(&self.0))
    }
    fn vcall(&self, off: u16, args: &[A]) -> R {
        let mut r = R::default();
        match off {
            0x0 => {
                r.obj = match int(args, 0).trunc::<u32>() {
                    IID_OCCUPANT => framework::object::role::<dyn NetworkOccupantInterface, _>(&self.0)
                        .map(|o| Rc::new(NetworkOccupantObj(o)) as Rc<dyn HObj>),
                    IID_POSITIONED => framework::object::role::<dyn OccupantInterface, _>(&self.0)
                        .map(|o| Rc::new(OccupantObj(o)) as Rc<dyn HObj>),
                    IID_AUTOMATON => framework::object::role::<dyn AutomatonInterface, _>(&self.0)
                        .map(|o| Rc::new(AutomatonObj(o)) as Rc<dyn HObj>),
                    IID_DISPATCH_TEST => framework::object::role::<dyn PylonOccupantInterface, _>(&self.0)
                        .map(|o| Rc::new(PylonObj(o)) as Rc<dyn HObj>),
                    _ => None,
                };
                r.i = u64::from(r.obj.is_some());
            }
            0x8 | 0x10 => r.i = 1,
            _ => unreachable!("Object +{off:#x}: the handler only queries a message's object"),
        }
        r
    }
}

/// The occupant's position getter, which fills in the occupant's position.
pub struct OccupantObj(pub Rc<dyn OccupantInterface>);

impl HObj for OccupantObj {
    fn identity(&self) -> usize {
        thin(Rc::as_ptr(&self.0))
    }
    fn vcall(&self, off: u16, _args: &[A]) -> R {
        match off {
            0x8 | 0x10 => R { i: 1, ..Default::default() },
            0x40 => {
                let mut p = [0f32; 3];
                self.0.get_position(&mut p);
                out3(p)
            }
            _ => unreachable!("cISC4Occupant +{off:#x}: the handler only reads the position"),
        }
    }
}

/// Network occupant face: `AsOccupant()` returns the occupant view of the object.
pub struct NetworkOccupantObj(pub Rc<dyn NetworkOccupantInterface>);

impl HObj for NetworkOccupantObj {
    fn identity(&self) -> usize {
        thin(Rc::as_ptr(&self.0))
    }
    fn vcall(&self, off: u16, _args: &[A]) -> R {
        match off {
            0x8 | 0x10 => R { i: 1, ..Default::default() },
            0x180 => {
                R { obj: self.0.as_occupant().map(|o| Rc::new(OccupantObj(o)) as Rc<dyn HObj>), ..Default::default() }
            }
            _ => unreachable!("cISC4NetworkOccupant +{off:#x}: the handler only asks AsOccupant"),
        }
    }
}

/// Automaton face: `GetPosition(float*)` writes the automaton's position.
pub struct AutomatonObj(pub Rc<dyn AutomatonInterface>);

impl HObj for AutomatonObj {
    fn identity(&self) -> usize {
        thin(Rc::as_ptr(&self.0))
    }
    fn vcall(&self, off: u16, _args: &[A]) -> R {
        match off {
            0x8 | 0x10 => R { i: 1, ..Default::default() },
            0x38 => {
                let mut p = [0f32; 3];
                self.0.get_position(&mut p);
                out3(p)
            }
            _ => unreachable!("cISC4Automaton +{off:#x}: the handler only reads the position"),
        }
    }
}

/// PylonOccupantInterface: the dispatch handler only tests the interface lookup and releases it.
pub struct PylonObj(pub Rc<dyn PylonOccupantInterface>);

impl HObj for PylonObj {
    fn identity(&self) -> usize {
        thin(Rc::as_ptr(&self.0))
    }
    fn vcall(&self, off: u16, _args: &[A]) -> R {
        match off {
            0x8 | 0x10 => R { i: 1, ..Default::default() },
            _ => unreachable!("cISC4PylonOccupant +{off:#x}: the handler only queries it"),
        }
    }
}

/// Audio scape manager face: `ClearAllLayers`, `InsertInstance`, `RemoveInstance` and `UpdateInstance` manage the scape layers and instances.
pub struct ScapeManagerObj(pub Rc<dyn AudioScapeManagerInterface>);

impl HObj for ScapeManagerObj {
    fn identity(&self) -> usize {
        thin(Rc::as_ptr(&self.0))
    }
    fn vcall(&self, off: u16, args: &[A]) -> R {
        let get_vec3 = |i: usize| match args.get(i) {
            Some(A::V3(p)) => Vector3 { x: p[0], y: p[1], z: p[2] },
            _ => panic!("cISC4AudioScapeManager +{off:#x}: argument {i} is not a cS3DVector3"),
        };
        let f = |i: usize| match args.get(i) {
            Some(A::F(x)) => *x,
            _ => 0.0,
        };
        let a = |i: usize| int(args, i).trunc::<u32>();
        let ok = match off {
            0x8 | 0x10 => true,
            0x40 => self.0.clear_all_layers(a(0), int(args, 1).trunc::<u8>() != 0),
            0x60 => self.0.insert_instance(a(0), a(1), &get_vec3(2), f(3)),
            0x70 => self.0.remove_instance(a(0), a(1)),
            0x78 => self.0.update_instance(a(0), a(1), &get_vec3(2), f(3)),
            _ => unreachable!("cISC4AudioScapeManager +{off:#x}: not called by cSC4AudioEventHandler"),
        };
        R { i: u64::from(ok), ..Default::default() }
    }
}

/// A sound event is exposed through the handler's sound event interface.
/// `GetEventId` returns the event's id, and `AsMessage2Standard` returns the event as a message, wrapped in [`SndEventMessageObj`].
pub struct SndEventObj(pub Rc<sound::gzsound::event::SndEvent>);

impl HObj for SndEventObj {
    fn identity(&self) -> usize {
        thin(Rc::as_ptr(&self.0))
    }
    fn snd_event(&self) -> Option<Rc<sound::gzsound::event::SndEvent>> {
        Some(self.0.clone())
    }
    fn vcall(&self, off: u16, _args: &[A]) -> R {
        match off {
            0x8 | 0x10 => R { i: 1, ..Default::default() },
            0x20 => R { i: u64::from(self.0.event_id()), ..Default::default() },
            0x30 => R { obj: Some(Rc::new(SndEventMessageObj(self.0.clone()))), ..Default::default() },
            _ => unreachable!("cIGZSndEventStd +{off:#x}: the handler reads only the id and the message"),
        }
    }
}

/// The standard message view of the sound event: reads the event's Data1 to Data3.
pub struct SndEventMessageObj(pub Rc<sound::gzsound::event::SndEvent>);

impl HObj for SndEventMessageObj {
    fn identity(&self) -> usize {
        thin(Rc::as_ptr(&self.0))
    }
    fn vcall(&self, off: u16, _args: &[A]) -> R {
        let i = match off {
            0x8 | 0x10 => 1,
            0x48 => self.0.data(0),
            0x70 => self.0.data(1),
            0x98 => self.0.data(2),
            _ => unreachable!("cGZSndEventStd message +{off:#x}: the handler reads only Data1..3"),
        };
        R { i, ..Default::default() }
    }
}

/// The window of a modal begin or end message. The port's message carries the window's handle,
/// `av_win::message`. `HandleModalMessages` only takes and releases a reference to it. Its area is
/// read by `HandleMouseMessagesForModalWindow`, which the port never reaches: the mouse notification
/// it needs is never turned on (see [`super::AudioEventHandler::do_message_gz`]).
pub struct WinHandleObj(pub u64);

impl HObj for WinHandleObj {
    fn identity(&self) -> usize {
        self.0.wrap::<usize>()
    }
    fn vcall(&self, off: u16, _args: &[A]) -> R {
        match off {
            0x8 | 0x10 => R { i: 1, ..Default::default() },
            _ => unreachable!("cIGZWin +{off:#x}: the modal window list only holds the windows"),
        }
    }
}
