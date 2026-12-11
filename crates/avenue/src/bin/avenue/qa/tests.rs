use std::cell::{Cell, RefCell};
use std::sync::mpsc::{Receiver, Sender, channel};

use av_win::platform::{Gesture, GesturePhase};

use super::json::{self, Value};
use super::*;

/// A game that records what the scheduler asks of it. Injected input counts as applied at once
/// unless `hold_inputs` is set.
#[derive(Default)]
struct FakeHost {
    mode: Cell<Option<Mode>>,
    inputs: RefCell<Vec<Input>>,
    gestures: RefCell<Vec<Gesture>>,
    applied: Cell<u64>,
    hold_inputs: Cell<bool>,
    entered: Cell<Option<usize>>,
    shots: RefCell<Vec<String>>,
    quit: Cell<bool>,
    zoom: Cell<i32>,
    modal: Cell<bool>,
    /// The HTML HUD's elements; None for a game without the HUD.
    hud: RefCell<Option<Vec<HudNode>>>,
}

impl Host for FakeHost {
    fn mode(&self) -> Mode {
        self.mode.get().unwrap_or(Mode::City)
    }
    fn screenshot(&self, path: &str) -> Result<(u32, u32), String> {
        if path.is_empty() {
            return Err("no path".into());
        }
        self.shots.borrow_mut().push(path.to_owned());
        Ok((1024, 768))
    }
    fn cities(&self) -> Vec<CityEntry> {
        ["Alpha", "", "Bravo Town"]
            .iter()
            .enumerate()
            .map(|(index, n)| CityEntry { index, name: (*n).to_owned(), established: !n.is_empty() })
            .collect()
    }
    fn enter_city(&self, index: usize) -> Result<(), String> {
        self.entered.set(Some(index));
        Ok(())
    }
    fn inject(&self, input: Input) {
        self.inputs.borrow_mut().push(input);
        if !self.hold_inputs.get() {
            self.applied.set(self.applied.get() + 1);
        }
    }
    fn injected(&self) -> u64 {
        self.applied.get()
    }
    fn gesture(&self, gesture: Gesture) {
        if let Gesture::Zoom { steps, .. } = gesture {
            self.zoom.set(self.zoom.get() + steps);
        }
        self.gestures.borrow_mut().push(gesture);
    }
    fn view_center(&self) -> Result<(i32, i32), String> {
        if self.modal.get() {
            return Err("a modal dialog is open".into());
        }
        (self.mode() == Mode::City).then_some((512, 384)).ok_or_else(|| "no city view".into())
    }
    fn ui(&self) -> Vec<UiNode> {
        vec![node(1, "window", "", 0), node(0x1234, "button", "Mods", 1)]
    }
    fn city(&self) -> Option<CityInfo> {
        (self.mode() == Mode::City).then(|| CityInfo {
            name: "Alpha".into(),
            funds: 123_456,
            population: 789,
            date: (2001, 3, 9),
            speed: 2,
            zoom: self.zoom.get(),
            camera_pos: [1.5, 2.0, 3.0],
            camera_mode: "classic".into(),
            active_mods: vec!["demo.mod".into()],
            ..CityInfo::default()
        })
    }
    fn hud(&self, selector: &str) -> Result<HudInfo, String> {
        let nodes = self.hud.borrow().clone().ok_or("the HTML HUD is not up")?;
        let nodes = nodes.into_iter().filter(|n| selector == "*" || selector.trim_start_matches('.') == n.class);
        Ok(HudInfo {
            theme: "modern-l".into(),
            backend: "blitz".into(),
            size: (1024, 768),
            scale: 1,
            renders: 7,
            errors: Vec::new(),
            nodes: nodes.collect(),
            ..HudInfo::default()
        })
    }
    fn quit(&self) {
        self.quit.set(true);
    }
}

fn node(id: u32, kind: &str, text: &str, depth: u32) -> UiNode {
    UiNode {
        id,
        kind: kind.into(),
        text: text.into(),
        tip: String::new(),
        rect: [10, 20, 110, 52],
        visible: true,
        enabled: true,
        depth,
    }
}

fn setup() -> (Qa, Sender<Request>, FakeHost) {
    setup_idle(None)
}

fn setup_idle(idle: Option<std::time::Duration>) -> (Qa, Sender<Request>, FakeHost) {
    let (tx, rx) = channel();
    let host = FakeHost::default();
    host.zoom.set(3);
    (Qa::new(rx, idle), tx, host)
}

fn send(tx: &Sender<Request>, line: &str) -> Receiver<String> {
    let (reply, answer) = channel();
    tx.send(Request { command: parse_command(line).unwrap(), reply }).unwrap();
    answer
}

/// Runs frames until the command answers; the answer and the frames it took.
fn run(qa: &Qa, host: &FakeHost, answer: &Receiver<String>) -> (Value, u32) {
    for frames in 1..=2000 {
        qa.on_frame(host);
        if let Ok(line) = answer.try_recv() {
            return (json::parse(&line).unwrap(), frames);
        }
    }
    panic!("no answer in 2000 frames");
}

fn ok(v: &Value) -> bool {
    v.get("ok").and_then(Value::as_bool) == Some(true)
}

/// Behaviour: every command of the protocol header parses into its command, with the defaults it documents.
/// Why: port-only tooling (the QA socket of av_qa's live mode); the client is written against the header.
#[test]
fn every_command_of_the_protocol_parses() {
    assert_eq!(parse_command(r#"{"cmd":"ping"}"#), Ok(Command::Ping));
    assert_eq!(parse_command(r#"{"cmd":"enter_city","index":21}"#), Ok(Command::EnterCity(CityRef::Index(21))));
    assert_eq!(
        parse_command(r#"{"cmd":"enter_city","name":"Bravo Town"}"#),
        Ok(Command::EnterCity(CityRef::Name("Bravo Town".into())))
    );
    assert_eq!(parse_command(r#"{"cmd":"wait_frames","count":10}"#), Ok(Command::WaitFrames(10)));
    assert_eq!(
        parse_command(r#"{"cmd":"screenshot","path":"/tmp/shot.png"}"#),
        Ok(Command::Screenshot("/tmp/shot.png".into()))
    );
    assert_eq!(
        parse_command(r#"{"cmd":"click","x":400,"y":300}"#),
        Ok(Command::Click { x: 400, y: 300, button: Button::Left })
    );
    assert_eq!(
        parse_command(r#"{"cmd":"click","x":400,"y":300,"button":"right"}"#),
        Ok(Command::Click { x: 400, y: 300, button: Button::Right })
    );
    assert_eq!(
        parse_command(r#"{"cmd":"drag","x1":400,"y1":300,"x2":520,"y2":300,"steps":8,"button":"left"}"#),
        Ok(Command::Drag { from: (400, 300), to: (520, 300), steps: 8, button: Button::Left })
    );
    assert_eq!(
        parse_command(r#"{"cmd":"drag","x1":1,"y1":2,"x2":3,"y2":4}"#),
        Ok(Command::Drag { from: (1, 2), to: (3, 4), steps: 8, button: Button::Left })
    );
    assert_eq!(parse_command(r#"{"cmd":"zoom","delta":-1}"#), Ok(Command::Zoom(-1)));
    assert_eq!(parse_command(r#"{"cmd":"zoom_to","level":3}"#), Ok(Command::ZoomTo(3)));
    assert_eq!(parse_command(r#"{"cmd":"pan","dx":100,"dy":0}"#), Ok(Command::Pan { dx: 100, dy: 0 }));
    assert_eq!(parse_command(r#"{"cmd":"rotate","dir":"cw"}"#), Ok(Command::Rotate(1)));
    assert_eq!(parse_command(r#"{"cmd":"rotate","dir":"ccw"}"#), Ok(Command::Rotate(-1)));
    assert_eq!(parse_command(r#"{"cmd":"inspect_ui"}"#), Ok(Command::InspectUi));
    assert_eq!(parse_command(r#"{"cmd":"inspect_city"}"#), Ok(Command::InspectCity));
    assert_eq!(parse_command(r#"{"cmd":"list_cities"}"#), Ok(Command::ListCities));
    assert_eq!(parse_command(r#"{"cmd":"quit"}"#), Ok(Command::Quit));
    assert!(matches!(parse_command(r#"{"cmd":"key","key":"Alt+R"}"#), Ok(Command::Key(_))));
}

/// Behaviour: a line that is not a command is answered with an error naming what is wrong.
/// Why: port-only tooling; an agent fixes its script from the error alone.
#[test]
fn a_bad_command_says_what_is_wrong() {
    for (line, part) in [
        ("not json", "unexpected"),
        ("{}", "cmd"),
        (r#"{"cmd":"fly"}"#, "unknown command"),
        (r#"{"cmd":"click","x":1}"#, "\"y\""),
        (r#"{"cmd":"click","x":1.5,"y":2}"#, "whole number"),
        (r#"{"cmd":"click","x":1,"y":2,"button":"middle"}"#, "button"),
        (r#"{"cmd":"enter_city"}"#, "index"),
        (r#"{"cmd":"enter_city","index":-1}"#, "negative"),
        (r#"{"cmd":"zoom_to","level":9}"#, "level"),
        (r#"{"cmd":"rotate","dir":"up"}"#, "dir"),
        (r#"{"cmd":"key","key":"Hyper+Q"}"#, "modifier"),
        (r#"{"cmd":"screenshot"}"#, "path"),
    ] {
        let e = parse_command(line).expect_err(line);
        assert!(e.contains(part), "{line}: {e}");
    }
}

/// Behaviour: a key spec gives the key's scancode, the modifiers held around it and the text it types.
/// Why: port-only tooling; the keys must reach the game as a real keyboard's (scancodes the input translator takes).
#[test]
fn key_combos_give_scancodes_modifiers_and_text() {
    let combo = |s: &str| parse_key_combo(s).unwrap();
    assert_eq!(combo("Alt+R"), KeyCombo { modifiers: vec![226], key: 21, text: Some("r".into()) });
    assert_eq!(combo("r").text.as_deref(), Some("r"));
    assert_eq!(combo("Shift+a"), KeyCombo { modifiers: vec![225], key: 4, text: Some("A".into()) });
    // No text with Ctrl or Meta held, as a keyboard sends none.
    assert_eq!(combo("ctrl+shift+S"), KeyCombo { modifiers: vec![224, 225], key: 22, text: None });
    assert_eq!(combo("Meta+q"), KeyCombo { modifiers: vec![227], key: 20, text: None });
    assert_eq!(combo("Escape"), KeyCombo { modifiers: vec![], key: 41, text: None });
    assert_eq!(combo("Enter").key, 40);
    assert_eq!(combo("Space"), KeyCombo { modifiers: vec![], key: 44, text: Some(" ".into()) });
    assert_eq!((combo("F1").key, combo("F12").key), (58, 69));
    assert_eq!((combo("Plus").key, combo("Minus").key, combo("+").key, combo("Ctrl++").key), (87, 86, 87, 87));
    assert_eq!((combo("1").key, combo("6").key, combo("0").key), (30, 35, 39));
    assert_eq!((combo("a").key, combo("z").key), (4, 29));
    assert_eq!((combo("Up").key, combo("Down").key, combo("Left").key, combo("Right").key), (82, 81, 80, 79));
    for bad in ["", "Alt+", "F13", "Shift+Alt", "Bogus", "Alt+Bogus"] {
        assert!(parse_key_combo(bad).is_err(), "{bad:?}");
    }
}

/// Behaviour: `inspect_ui` lists one JSON object a window, quotes escaped, and the text parses back.
/// Why: port-only tooling; the client reads the window tree as JSON.
#[test]
fn the_ui_tree_serializes_one_object_a_window() {
    let mut button = node(0x1234, "button", "Mods \"beta\"", 1);
    button.tip = "Open the mods".into();
    button.enabled = false;
    let v = ui_json(&[node(1, "window", "", 0), button]);
    let Value::Arr(items) = &v else { panic!("an array") };
    assert_eq!(items.len(), 2);
    assert_eq!(
        items[1].to_string(),
        r#"{"id":4660,"kind":"button","text":"Mods \"beta\"","tip":"Open the mods","rect":[10,20,110,52],"visible":true,"enabled":false,"depth":1}"#
    );
    assert_eq!(json::parse(&v.to_string()).unwrap(), v);
}

/// Behaviour: `ping` answers at the next frame with the screen shown, the frame and the fps.
/// Why: port-only tooling; the client waits for the game this way.
#[test]
fn ping_answers_at_the_next_frame_with_the_screen() {
    let (qa, tx, host) = setup();
    host.mode.set(Some(Mode::Region));
    let answer = send(&tx, r#"{"cmd":"ping"}"#);
    let (v, frames) = run(&qa, &host, &answer);
    assert!(ok(&v));
    assert_eq!(frames, 1);
    assert_eq!(v.get("mode").and_then(Value::as_str), Some("region"));
    assert_eq!(v.get("frame").and_then(Value::as_i64), Some(1));
    assert!(v.get("fps").is_some());
}

/// Behaviour: `wait_frames` answers after that many frames.
/// Why: port-only tooling; a client lets the game draw before a screenshot.
#[test]
fn wait_frames_takes_that_many_frames() {
    let (qa, tx, host) = setup();
    let answer = send(&tx, r#"{"cmd":"wait_frames","count":10}"#);
    let (v, frames) = run(&qa, &host, &answer);
    assert!(ok(&v));
    assert_eq!(frames, 11);
}

/// Behaviour: a click is a move, a press and a release, each given frames for the game's pump to read it before the next.
/// Why: port-only tooling; the game reads input once a frame, as it does a real mouse's.
#[test]
fn a_click_is_a_move_a_press_and_a_release_each_seen_by_the_game_before_the_next() {
    let (qa, tx, host) = setup();
    let answer = send(&tx, r#"{"cmd":"click","x":400,"y":300,"button":"right"}"#);
    let (v, frames) = run(&qa, &host, &answer);
    assert!(ok(&v));
    assert_eq!(
        *host.inputs.borrow(),
        [
            Input::Move(400, 300),
            Input::Button { button: Button::Right, down: true },
            Input::Button { button: Button::Right, down: false },
        ]
    );
    // Each event waits for the frames that let the game's pump read it.
    assert!(frames >= 6, "{frames}");
}

/// Behaviour: the next input waits until the window thread applied the one before.
/// Why: port-only tooling; input enters through the window thread's translator, as the operating system's does.
#[test]
fn input_waits_until_the_window_thread_applied_it() {
    let (qa, tx, host) = setup();
    host.hold_inputs.set(true);
    let answer = send(&tx, r#"{"cmd":"click","x":1,"y":2}"#);
    for _ in 0..50 {
        qa.on_frame(&host);
    }
    assert_eq!(host.inputs.borrow().len(), 1, "the press must not go out before the move was applied");
    assert!(answer.try_recv().is_err());
    host.hold_inputs.set(false);
    host.applied.set(1);
    let (v, _) = run(&qa, &host, &answer);
    assert!(ok(&v));
    assert_eq!(host.inputs.borrow().len(), 3);
}

/// Behaviour: a drag presses at the start, moves in steps ending exactly on the end point, then releases.
/// Why: port-only tooling; the game's tools follow a drag move by move, as with a real mouse.
#[test]
fn a_drag_presses_moves_in_steps_to_the_end_point_and_releases() {
    let (qa, tx, host) = setup();
    let answer = send(&tx, r#"{"cmd":"drag","x1":400,"y1":300,"x2":520,"y2":260,"steps":4}"#);
    assert!(ok(&run(&qa, &host, &answer).0));
    assert_eq!(
        *host.inputs.borrow(),
        [
            Input::Move(400, 300),
            Input::Button { button: Button::Left, down: true },
            Input::Move(430, 290),
            Input::Move(460, 280),
            Input::Move(490, 270),
            Input::Move(520, 260),
            Input::Button { button: Button::Left, down: false },
        ]
    );
}

/// Behaviour: a key combo presses its modifiers, then the key, and releases them in reverse order.
/// Why: port-only tooling; the game reads the modifiers held while the key goes down.
#[test]
fn a_key_combo_holds_its_modifiers_around_the_key() {
    let (qa, tx, host) = setup();
    let answer = send(&tx, r#"{"cmd":"key","key":"Ctrl+Shift+S"}"#);
    assert!(ok(&run(&qa, &host, &answer).0));
    let key = |scancode, down| Input::Key { scancode, down, text: None };
    assert_eq!(
        *host.inputs.borrow(),
        [key(224, true), key(225, true), key(22, true), key(22, false), key(225, false), key(224, false)]
    );
}

/// Behaviour: `zoom_to` makes one zoom gesture a level at the city view's center and answers the new zoom.
/// Why: port-only tooling; the view takes a pinch one level at a time.
#[test]
fn zoom_to_steps_one_level_a_gesture_at_the_view_center() {
    let (qa, tx, host) = setup();
    let answer = send(&tx, r#"{"cmd":"zoom_to","level":5}"#);
    let (v, _) = run(&qa, &host, &answer);
    assert!(ok(&v));
    assert_eq!(*host.gestures.borrow(), vec![Gesture::Zoom { x: 512, y: 384, steps: 1 }; 2]);
    assert_eq!(v.get("zoom").and_then(Value::as_i64), Some(5));
    host.gestures.borrow_mut().clear();
    let answer = send(&tx, r#"{"cmd":"zoom","delta":-1}"#);
    assert_eq!(run(&qa, &host, &answer).0.get("zoom").and_then(Value::as_i64), Some(4));
    assert_eq!(*host.gestures.borrow(), [Gesture::Zoom { x: 512, y: 384, steps: -1 }]);
}

/// Behaviour: `pan` is a scroll gesture moving the ground against the view, `rotate` a rotate gesture, both at the view's center.
/// Why: port-only tooling; the camera moves as with a trackpad.
#[test]
fn pan_and_rotate_are_camera_gestures() {
    let (qa, tx, host) = setup();
    let answer = send(&tx, r#"{"cmd":"pan","dx":100,"dy":-20}"#);
    assert!(ok(&run(&qa, &host, &answer).0));
    let scroll = |dx, dy, phase| Gesture::Scroll { x: 512, y: 384, key_flags: 0, dx, dy, phase };
    // The view moves right by 100: the ground moves left under it.
    assert_eq!(
        *host.gestures.borrow(),
        [
            scroll(0.0, 0.0, GesturePhase::Started),
            scroll(-100.0, 20.0, GesturePhase::Moved),
            scroll(0.0, 0.0, GesturePhase::Ended)
        ]
    );
    host.gestures.borrow_mut().clear();
    let answer = send(&tx, r#"{"cmd":"rotate","dir":"cw"}"#);
    assert!(ok(&run(&qa, &host, &answer).0));
    assert_eq!(*host.gestures.borrow(), [Gesture::Rotate { x: 512, y: 384, steps: -1 }]);
}

/// Behaviour: a camera command without a city view is answered with an error.
/// Why: port-only tooling; nothing would move, so the client is told rather than answered ok.
#[test]
fn camera_commands_need_a_city() {
    let (qa, tx, host) = setup();
    host.mode.set(Some(Mode::Region));
    for line in [r#"{"cmd":"zoom","delta":1}"#, r#"{"cmd":"pan","dx":1,"dy":1}"#, r#"{"cmd":"inspect_city"}"#] {
        let answer = send(&tx, line);
        let (v, _) = run(&qa, &host, &answer);
        assert!(!ok(&v), "{line}");
        assert!(v.get("error").and_then(Value::as_str).is_some_and(|e| e.contains("city")), "{line}");
    }
    assert!(host.gestures.borrow().is_empty());
}

/// Behaviour: a camera command under a modal dialog is refused and sends no gesture.
/// Why: port-only tooling; the gesture would do nothing in the game, so the command says so instead of answering ok with an unchanged camera.
#[test]
fn camera_commands_are_refused_while_the_view_takes_no_gesture() {
    let (qa, tx, host) = setup();
    host.modal.set(true);
    let answer = send(&tx, r#"{"cmd":"rotate","dir":"ccw"}"#);
    let (v, _) = run(&qa, &host, &answer);
    assert!(v.get("error").and_then(Value::as_str).is_some_and(|e| e.contains("modal")));
    assert!(host.gestures.borrow().is_empty());
}

/// Behaviour: `enter_city` waits for the region screen, enters the city, and answers once the city view stayed up a few frames.
/// Why: port-only tooling; a load takes many frames and the client needs the city ready.
#[test]
fn enter_city_waits_for_the_region_then_for_the_city_view() {
    let (qa, tx, host) = setup();
    host.mode.set(Some(Mode::Boot));
    let answer = send(&tx, r#"{"cmd":"enter_city","name":"bravo town"}"#);
    for _ in 0..30 {
        qa.on_frame(&host);
    }
    assert_eq!(host.entered.get(), None, "nothing is clicked before the region screen is up");
    host.mode.set(Some(Mode::Region));
    for _ in 0..30 {
        qa.on_frame(&host);
    }
    assert_eq!(host.entered.get(), Some(2));
    assert!(answer.try_recv().is_err(), "the answer waits for the city view");
    host.mode.set(Some(Mode::City));
    let (v, frames) = run(&qa, &host, &answer);
    assert!(ok(&v));
    assert!(frames >= 10, "the city view must be up for a few frames: {frames}");
    assert_eq!(v.get("mode").and_then(Value::as_str), Some("city"));
}

/// Behaviour: `enter_city` refuses a city the region does not have and a call while a city is open.
/// Why: port-only tooling; the client gets an error instead of a hang.
#[test]
fn enter_city_refuses_an_unknown_city_or_a_second_city() {
    let (qa, tx, host) = setup();
    host.mode.set(Some(Mode::Region));
    for line in [r#"{"cmd":"enter_city","index":3}"#, r#"{"cmd":"enter_city","name":"Nowhere"}"#] {
        let answer = send(&tx, line);
        let (v, _) = run(&qa, &host, &answer);
        assert!(v.get("error").and_then(Value::as_str).is_some_and(|e| e.contains("no such city")), "{line}");
    }
    assert_eq!(host.entered.get(), None);
    host.mode.set(Some(Mode::City));
    let answer = send(&tx, r#"{"cmd":"enter_city","index":0}"#);
    assert!(run(&qa, &host, &answer).0.get("error").and_then(Value::as_str).is_some_and(|e| e.contains("already")));
}

/// Behaviour: `screenshot`, `inspect_city` and `quit` answer with their data, and `quit` asks the game to quit.
/// Why: port-only tooling; what the client reads back.
#[test]
fn screenshot_inspect_and_quit_answer_with_their_data() {
    let (qa, tx, host) = setup();
    let answer = send(&tx, r#"{"cmd":"screenshot","path":"/tmp/x.png"}"#);
    let (v, _) = run(&qa, &host, &answer);
    assert_eq!(v.to_string(), r#"{"ok":true,"path":"/tmp/x.png","width":1024,"height":768}"#);
    assert_eq!(*host.shots.borrow(), ["/tmp/x.png"]);
    let answer = send(&tx, r#"{"cmd":"screenshot","path":""}"#);
    assert!(!ok(&run(&qa, &host, &answer).0));

    let answer = send(&tx, r#"{"cmd":"inspect_ui"}"#);
    let (v, _) = run(&qa, &host, &answer);
    assert!(matches!(v.get("windows"), Some(Value::Arr(w)) if w.len() == 2));

    let answer = send(&tx, r#"{"cmd":"inspect_city"}"#);
    let (v, _) = run(&qa, &host, &answer);
    assert_eq!(
        v.to_string(),
        r#"{"ok":true,"name":"Alpha","funds":123456,"population":789,"date":"2001-03-09","speed":2,"paused":false,"zoom":3,"rotation":0,"camera_pos":[1.5,2,3],"camera_mode":"classic","active_mods":["demo.mod"]}"#
    );

    let answer = send(&tx, r#"{"cmd":"quit"}"#);
    assert!(!host.quit.get());
    assert!(ok(&run(&qa, &host, &answer).0));
    assert!(host.quit.get());
}

/// Behaviour: commands are answered in order, and a connection gone before its answer does not stall the next command.
/// Why: port-only tooling; a client that dies must not block the next one.
#[test]
fn commands_are_answered_in_order_and_a_closed_connection_does_not_stall_the_next() {
    let (qa, tx, host) = setup();
    let gone = send(&tx, r#"{"cmd":"wait_frames","count":3}"#);
    drop(gone);
    let first = send(&tx, r#"{"cmd":"wait_frames","count":2}"#);
    let second = send(&tx, r#"{"cmd":"ping"}"#);
    let (_, frames) = run(&qa, &host, &second);
    assert!(first.try_recv().is_ok(), "the earlier command answered first");
    assert!(frames >= 5, "{frames}");
}

/// Behaviour: the window thread's queue gives each event once, in order, and counts it as applied.
/// Why: port-only tooling; the scheduler waits on that count.
#[test]
fn queued_inputs_reach_the_window_thread_once_and_in_order() {
    let before = inputs_applied();
    push_input(Input::Move(1, 2));
    push_input(Input::Button { button: Button::Left, down: true });
    let mut seen = Vec::new();
    apply_pending_inputs(|i| seen.push(i.clone()));
    assert_eq!(seen, [Input::Move(1, 2), Input::Button { button: Button::Left, down: true }]);
    assert_eq!(inputs_applied(), before + 2);
    apply_pending_inputs(|_| panic!("nothing is pending"));
}

/// Behaviour: with no command for the idle time, the game is asked to quit once, as `quit` does.
/// Why: port-only tooling (`AVENUE_QA_IDLE_S`); a hidden game its client forgot must not run on.
#[test]
fn an_idle_game_quits_once() {
    let (qa, _tx, host) = setup_idle(Some(std::time::Duration::ZERO));
    qa.on_frame(&host);
    assert!(host.quit.get());
    host.quit.set(false);
    qa.on_frame(&host);
    assert!(!host.quit.get(), "the quit is asked once");
}

/// Behaviour: a running command and a recent one keep the game up; without an idle time it never quits.
/// Why: port-only tooling; only a game nobody drives quits on its own.
#[test]
fn a_driven_game_does_not_quit_for_idleness() {
    let (qa, tx, host) = setup_idle(Some(std::time::Duration::from_secs(3600)));
    let answer = send(&tx, r#"{"cmd":"wait_frames","count":5}"#);
    assert!(ok(&run(&qa, &host, &answer).0));
    for _ in 0..20 {
        qa.on_frame(&host);
    }
    assert!(!host.quit.get());
    let (never, _tx, host) = setup();
    for _ in 0..20 {
        never.on_frame(&host);
    }
    assert!(!host.quit.get());
}

fn hud_node(class: &str, rect: [i32; 4]) -> HudNode {
    HudNode {
        tag: "button".into(),
        class: class.into(),
        rect,
        actions: vec![r#"click={"Call":{"SimSetSpeed":0}}"#.into()],
        ..HudNode::default()
    }
}

/// `hud_query` lists the HTML HUD's elements matching a selector with their screen rectangles and actions, next to
/// the HUD's status (theme, engine, render count), so a tool can find a button and see what it does.
#[test]
fn hud_query_lists_the_matching_elements_and_the_status() {
    assert_eq!(parse_command(r#"{"cmd":"hud_query","selector":".av-spd"}"#), Ok(Command::HudQuery(".av-spd".into())));
    assert_eq!(parse_command(r#"{"cmd":"hud_click","selector":".av-spd"}"#), Ok(Command::HudClick(".av-spd".into())));
    assert!(parse_command(r#"{"cmd":"hud_query"}"#).is_err());
    assert!(parse_command(r#"{"cmd":"hud_click","selector":" "}"#).is_err());

    let (qa, tx, host) = setup();
    *host.hud.borrow_mut() = Some(vec![hud_node("av-spd", [100, 700, 130, 730]), hud_node("av-mode", [0, 0, 40, 40])]);
    let (v, _) = run(&qa, &host, &send(&tx, r#"{"cmd":"hud_query","selector":".av-spd"}"#));
    assert!(ok(&v), "{v}");
    assert_eq!(v.get("theme").and_then(Value::as_str), Some("modern-l"));
    assert_eq!(v.get("renders").and_then(Value::as_i64), Some(7));
    let Some(Value::Arr(nodes)) = v.get("nodes") else { panic!("{v}") };
    assert_eq!(nodes.len(), 1);
    assert_eq!(nodes[0].get("class").and_then(Value::as_str), Some("av-spd"));
    let Some(Value::Arr(rect)) = nodes[0].get("rect") else { panic!("{v}") };
    assert_eq!(rect.iter().filter_map(Value::as_i64).collect::<Vec<_>>(), [100, 700, 130, 730]);
}

/// `hud_click` is a real left click in the middle of the first matching element that has an area: a move, a press
/// and a release through the game's input queue, so the window manager's hit test decides who gets it, as for a
/// player. A selector that matches nothing, and a game without the HUD, answer with an error and send no input.
#[test]
fn hud_click_is_real_input_at_the_elements_middle() {
    let (qa, tx, host) = setup();
    *host.hud.borrow_mut() = Some(vec![hud_node("av-spd", [0, 0, 0, 0]), hud_node("av-spd", [100, 700, 130, 730])]);
    let (v, _) = run(&qa, &host, &send(&tx, r#"{"cmd":"hud_click","selector":".av-spd"}"#));
    assert!(ok(&v), "{v}");
    assert_eq!(
        *host.inputs.borrow(),
        [
            Input::Move(115, 715),
            Input::Button { button: Button::Left, down: true },
            Input::Button { button: Button::Left, down: false }
        ]
    );
    host.inputs.borrow_mut().clear();
    let (v, _) = run(&qa, &host, &send(&tx, r#"{"cmd":"hud_click","selector":".nothing"}"#));
    assert!(!ok(&v) && host.inputs.borrow().is_empty(), "{v}");
    *host.hud.borrow_mut() = None;
    let (v, _) = run(&qa, &host, &send(&tx, r#"{"cmd":"hud_query","selector":"*"}"#));
    assert!(!ok(&v), "{v}");
    assert!(v.get("error").and_then(Value::as_str).is_some_and(|e| e.contains("not up")), "{v}");
}
