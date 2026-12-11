//! Covers the ambience manager's event dispatch and its system-service interface.
use super::*;
use sound::freshness::player::FreshPlayer;
use sound::gzsound::event::SndEvent;
use std::cell::Cell;

/// A layer that records the master volume it is given.
struct Layer(Cell<u32>);
impl Object for Layer {}
impl AmbienceLayerSlots for Layer {
    fn shutdown(&self) -> bool {
        true
    }
    fn set_score_master_volume(&self, v: u32) {
        self.0.set(v);
    }
    fn handle_occupant(&self, _: Option<&Rc<dyn OccupantInterface>>) -> bool {
        true
    }
    fn pause(&self, _: bool) {}
    fn handle_cell(&self, _: i32, _: i32) -> bool {
        true
    }
    fn begin_update(&self, _: &GridRect<f32>) {}
    fn update(&self, _: u32, _: &mut Vector3, _: &mut Vector3) {}
    fn end_update(&self) {}
}

fn event(id: u32, d1: u32, d2: u32, d3: u32) -> Rc<SndEvent> {
    SndEvent::with_data(id, d1, d2, d3, 0)
}

fn with_player(id: u32, d1: u32, d2: u32) -> (Rc<SndEvent>, Rc<FreshPlayer>) {
    let p = FreshPlayer::new();
    let e = event(id, d1, d2, 0);
    let player: Rc<dyn sound::freshness::FreshPlayerInterface> = p.clone();
    framework::concrete_slot::publish_role(&player);
    e.set_igz_unknown(Some(player));
    (e, p)
}

#[test]
fn master_volume_goes_to_every_layer_and_answers_false() {
    let m = AudioAmbienceManager::new();
    let a = Rc::new(Layer(Cell::new(0)));
    let b = Rc::new(Layer(Cell::new(0)));
    m.layers.borrow_mut().push_back(a.clone());
    m.layers.borrow_mut().push_back(b.clone());
    assert!(!m.do_event(&event(EV_SET_MASTER_VOLUME, 77, 0, 0)));
    assert_eq!((a.0.get(), b.0.get()), (77, 77));
}

#[test]
fn event_without_a_player_answers_false() {
    let m = AudioAmbienceManager::new();
    // No Object on the event.
    assert!(!m.do_event(&event(EV_FRESH_STOP, 0, 0, 0)));
    // An Object that is not a fresh player.
    struct NoQi;
    impl framework::Object for NoQi {}
    let e = event(EV_FRESH_STOP, 0, 0, 0);
    e.set_igz_unknown(Some(Rc::new(NoQi)));
    assert!(!m.do_event(&e));
}

#[test]
fn player_events_answer_true_and_unknown_ids_false() {
    let m = AudioAmbienceManager::new();
    for id in [
        EV_FRESH_FADE_OUT,
        EV_FRESH_SET_PLAY_PERCENT,
        EV_FRESH_SET_VOLUME,
        EV_FRESH_HEAD_RELATIVE_PLAY,
        EV_FRESH_STOP,
        EV_FRESH_MIN_MAX_DISTANCE,
    ] {
        let (e, _p) = with_player(id, 500, 900);
        assert!(m.do_event(&e), "{id:#x}");
    }
    let (e, _p) = with_player(0x1234_5678, 0, 0);
    assert!(!m.do_event(&e));
}

#[test]
fn init_event_answers_true_even_when_the_score_fails_to_load() {
    let m = AudioAmbienceManager::new();
    let (e, p) = with_player(EV_FRESH_INIT, 0x2026_960b, 1);
    e.set_data(2, 2);
    assert!(m.do_event(&e));
    // The score was not found: the player stays uninitialised (the error text is dropped).
    assert!(!sound::freshness::player::FreshPlayerInterface::is_playing(&*p));
}

#[test]
fn service_face_forwards_the_service_slots() {
    use av_base::framework::Service;
    let m = AudioAmbienceManager::new();
    Service::set_service_id(&*m, 0x1234);
    assert_eq!(Service::service_id(&*m), 0x1234);
    assert_eq!(Service::service_priority(&*m), 0);
    assert_eq!(Service::service_tick_priority(&*m), 0);
    assert!(!Service::is_service_running(&*m));
    Service::set_service_running(&*m, true);
    assert!(Service::is_service_running(&*m));
    assert!(Service::on_idle(&*m, 0));
    assert!(Rc::ptr_eq(&m.rc().unwrap(), &m));
}
