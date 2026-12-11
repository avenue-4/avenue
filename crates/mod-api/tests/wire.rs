//! The wire layout. The fixed-byte tests are the bytes the rewrite's guest fixtures
//! (`tests/fixtures/{echo,imports}.wat`) read and write; the round trips cover every event and answer type.

use std::borrow::Cow;

use avenue_mod_api::command::{CameraCommand, CheatCommand, EconomyCommand, StorageCommand, UiCommand};
use avenue_mod_api::*;

fn round<T: Wire + PartialEq + std::fmt::Debug>(value: T) {
    let bytes = wire::to_bytes(&value);
    assert_eq!(wire::from_bytes::<T>(&bytes), Ok(value));
}

fn cell(x: i32, z: i32) -> CellXZ {
    CellXZ { x, z }
}

fn date() -> Date {
    Date { day_number: 400, day: 5, month: 2, year: 2001 }
}

#[test]
fn a_number_is_little_endian() {
    // abi_tests: the host sends Money(258) as `2, 1, 0, 0, 0, 0, 0, 0`.
    assert_eq!(wire::to_bytes(&Money(258)), [2, 1, 0, 0, 0, 0, 0, 0]);
    assert_eq!(wire::to_bytes(&0x1234_u16), [0x34, 0x12]);
    assert_eq!(wire::to_bytes(&-1_i32), [0xff; 4]);
    assert_eq!(wire::to_bytes(&1.0_f32), [0, 0, 0x80, 0x3f]);
}

#[test]
fn a_string_is_a_u32_length_and_its_utf8() {
    // imports.wat declares the attachment ("m", "n") as `01 00 00 00 'm' 01 00 00 00 'n'`.
    let mut bytes = Vec::new();
    "m".to_owned().encode(&mut bytes);
    "n".to_owned().encode(&mut bytes);
    assert_eq!(bytes, b"\x01\0\0\0m\x01\0\0\0n");
}

#[test]
fn a_setting_declaration_reads_as_its_fields() {
    // imports.wat: key "k", label "L", kind tag 0 (bool), default true.
    let mut input: &[u8] = b"\x01\0\0\0k\x01\0\0\0L\0\x01";
    assert_eq!(String::decode(&mut input), Ok("k".to_owned()));
    assert_eq!(String::decode(&mut input), Ok("L".to_owned()));
    assert_eq!(u8::decode(&mut input), Ok(0));
    assert_eq!(bool::decode(&mut input), Ok(true));
    assert_eq!(input, []);
}

#[test]
fn a_job_kind_is_its_u32() {
    // imports.wat declares job kind 7 as `07 00 00 00`.
    assert_eq!(wire::from_bytes::<JobKind>(&[7, 0, 0, 0]), Ok(JobKind(7)));
}

#[test]
fn a_command_is_a_tag_byte_and_its_fields() {
    // imports.wat sends Deposit(5) as `06 00 05 00 00 00 00 00 00 00`: the economy group, then the command.
    let bytes = [6, 0, 5, 0, 0, 0, 0, 0, 0, 0];
    assert_eq!(wire::from_bytes::<Command>(&bytes), Ok(Command::Economy(EconomyCommand::Deposit(Money(5)))));
    assert_eq!(wire::to_bytes(&Command::Economy(EconomyCommand::Deposit(Money(5)))), bytes);
    assert_eq!(wire::to_bytes(&Command::Economy(EconomyCommand::Withdraw(Money(5))))[..2], [6, 1]);
}

#[test]
fn a_car_is_twenty_seven_bytes() {
    // imports.wat gives a car of 27 bytes: id 1, x, z, lift, heading (2 floats), style, parked, tint.
    let mut bytes = [0_u8; 27];
    bytes[0] = 1;
    let car = wire::from_bytes::<CarInstance>(&bytes).expect("27 bytes are a car");
    assert_eq!(car.id, 1);
    assert_eq!((car.style, car.parked, car.tint), (0, false, 0));
    assert_eq!(wire::to_bytes(&car), bytes);
}

#[test]
fn an_option_is_a_tag_byte() {
    assert_eq!(wire::to_bytes(&None::<u32>), [0]);
    assert_eq!(wire::to_bytes(&Some(3_u32)), [1, 3, 0, 0, 0]);
}

#[test]
fn a_flow_and_an_edge_are_one_byte() {
    assert_eq!(wire::to_bytes(&Flow::Cancel), [1]);
    assert_eq!(wire::to_bytes(&Edge::South), [3]);
}

#[test]
fn a_date_is_its_fields_in_order() {
    assert_eq!(wire::to_bytes(&date()), [0x90, 1, 0, 0, 5, 2, 0xd1, 7, 0, 0]);
}

#[test]
fn bad_bytes_are_errors() {
    assert_eq!(wire::from_bytes::<u32>(&[1, 2]), Err(WireError::Truncated));
    assert_eq!(wire::from_bytes::<bool>(&[2]), Err(WireError::BadTag(2)));
    assert_eq!(wire::from_bytes::<Flow>(&[9]), Err(WireError::BadTag(9)));
    assert_eq!(wire::from_bytes::<u8>(&[1, 2]), Err(WireError::Trailing));
    assert_eq!(wire::from_bytes::<String>(&[1, 0, 0, 0, 0xff]), Err(WireError::BadUtf8));
    // A count that the bytes cannot hold is truncation, not an allocation.
    assert_eq!(wire::from_bytes::<Vec<u32>>(&[0xff, 0xff, 0xff, 0xff]), Err(WireError::Truncated));
}

#[test]
fn primitives_and_containers_round_trip() {
    round(true);
    round(-5_i64);
    round(1.5_f64);
    round(2.5_f32);
    round("héllo".to_owned());
    round(vec![1_u8, 2, 3]);
    round(Some(vec!["a".to_owned()]));
    round((7_u32, 9_u32));
    round((Holder::City, "n".to_owned()));
    round([1.0_f32, 2.0]);
}

#[test]
fn the_plain_values_round_trip() {
    round(Money(-3));
    round(cell(-1, 5));
    round(CellRect { x0: 0, z0: 1, x1: 2, z1: 3 });
    round(date());
    for edge in [Edge::West, Edge::North, Edge::East, Edge::South] {
        round(edge);
    }
    round(Flow::Continue);
    round(Flow::Cancel);
    round(ObjRef::from_raw(99));
    round(VehicleId(1));
    round(LotConfigId(2));
    round(BuildingTypeId(3));
    round(VehicleType(4));
    round(NetworkType(5));
    round(ZoneType(6));
    round(SystemId(7));
    round(JobKind(8));
    round(JobId(9));
    round(AgentAnswer::Done);
    round(AgentAnswer::More);
    round(ReleaseReason::Lifespan);
    round(ReleaseReason::Recall);
    round(ReleaseReason::Offscreen);
    for kind in [
        RoadKind::Street,
        RoadKind::Road,
        RoadKind::OneWay,
        RoadKind::Avenue,
        RoadKind::Highway,
        RoadKind::GroundHighway,
        RoadKind::Ramp,
    ] {
        round(kind);
    }
}

#[test]
fn settings_holders_and_commands_round_trip() {
    round(SettingValue::Bool(true));
    round(SettingValue::Int(-4));
    round(SettingValue::Float(0.25));
    round(SettingValue::Text("t".to_owned()));
    round(Holder::City);
    round(Holder::Lot(ObjRef::from_raw(1)));
    round(Holder::Occupant(ObjRef::from_raw(2)));
    round(Command::Economy(EconomyCommand::Deposit(Money(1))));
    round(Command::Economy(EconomyCommand::Withdraw(Money(2))));
    round(Command::Storage(StorageCommand::SetAttachment {
        holder: Holder::Lot(ObjRef::from_raw(3)),
        name: Cow::Borrowed("note"),
        bytes: vec![1, 2],
    }));
    round(Command::Storage(StorageCommand::ClearAttachment { holder: Holder::City, name: Cow::Borrowed("note") }));
    round(Command::System { system: SystemId(1), command: 2, arguments: vec![3] });
    for hint in [
        RenderHint::VehicleFadeDistance(250.5),
        RenderHint::MaxAutomataVehicles(900),
        RenderHint::TexturePoolMb(1024),
        RenderHint::LabelCacheMb(32),
        RenderHint::PauseSimOnScroll(true),
        RenderHint::ZoomLodBias(-1),
        RenderHint::CasStrength(35),
        RenderHint::Anisotropy(8),
    ] {
        round(Command::Camera(CameraCommand::SetRenderHint(hint)));
    }
}

#[test]
fn a_render_hint_command_is_the_camera_group_then_the_hint() {
    // Camera group 7, command 8, hint tag 2 (texture pool), then 1024 as a little-endian u32.
    let bytes = wire::to_bytes(&Command::Camera(CameraCommand::SetRenderHint(RenderHint::TexturePoolMb(1024))));
    assert_eq!(bytes, [7, 8, 2, 0, 4, 0, 0]);
    assert_eq!(wire::from_bytes::<Command>(&[7, 8, 8]), Err(WireError::BadTag(8)));
}

/// The two hints of API 1.1 are appended at tags 6 (sharpening strength) and 7 (anisotropy), one byte each; the
/// tags of 1.0 keep their numbers.
#[test]
fn the_1_1_render_hints_take_the_next_tags() {
    let hint = |hint| wire::to_bytes(&Command::Camera(CameraCommand::SetRenderHint(hint)));
    assert_eq!(hint(RenderHint::CasStrength(35)), [7, 8, 6, 35]);
    assert_eq!(hint(RenderHint::Anisotropy(16)), [7, 8, 7, 16]);
    assert_eq!(hint(RenderHint::ZoomLodBias(-1)), [7, 8, 5, 0xff]);
    assert_eq!(wire::from_bytes::<Command>(&[7, 8, 7]), Err(WireError::Truncated));
}

/// A guest picks the attachment names it sends, so a name off the wire must not outlive its command: the decoder
/// gives an owned string (dropped with the command) and keeps no table of names. Ten thousand distinct names
/// decode to ten thousand owned strings, none of them shared or `'static`.
#[test]
fn a_record_name_off_the_wire_is_owned_and_never_interned() {
    for n in 0..10_000_u32 {
        let name = format!("guest-chosen-{n}");
        let set = Command::Storage(StorageCommand::SetAttachment {
            holder: Holder::City,
            name: Cow::Owned(name.clone()),
            bytes: vec![],
        });
        let clear =
            Command::Storage(StorageCommand::ClearAttachment { holder: Holder::City, name: Cow::Owned(name.clone()) });
        for bytes in [wire::to_bytes(&set), wire::to_bytes(&clear)] {
            let decoded = match wire::from_bytes::<Command>(&bytes) {
                Ok(Command::Storage(
                    StorageCommand::SetAttachment { name, .. } | StorageCommand::ClearAttachment { name, .. },
                )) => name,
                other => panic!("decodes to an attachment command: {other:?}"),
            };
            assert!(matches!(decoded, Cow::Owned(_)), "{decoded:?} is owned, not interned");
            assert_eq!(decoded, name);
        }
    }
    // The same name decoded twice is two separate allocations: nothing is shared through a table.
    let bytes = wire::to_bytes(&Command::Storage(StorageCommand::ClearAttachment {
        holder: Holder::City,
        name: Cow::Borrowed("once"),
    }));
    let (
        Ok(Command::Storage(StorageCommand::ClearAttachment { name: a, .. })),
        Ok(Command::Storage(StorageCommand::ClearAttachment { name: b, .. })),
    ) = (wire::from_bytes::<Command>(&bytes), wire::from_bytes::<Command>(&bytes))
    else {
        panic!("both decode")
    };
    assert_eq!(a, b);
    assert!(!std::ptr::eq(a.as_ptr(), b.as_ptr()));
}

#[test]
fn every_event_round_trips() {
    round(RoadTile { cell: cell(1, 2), kind: RoadKind::Ramp, turns: [1, 2, 4, 8], elevated: true });
    round(CarInstance { id: 3, x: 1.5, z: -2.0, lift: 0.5, heading: [0.0, 1.0], style: 2, parked: true, tint: 3 });
    round(TickEvent { date: date(), speed: 3 });
    round(DayEvent { date: date() });
    round(MonthEvent { date: date() });
    round(PlaceLotEvent { lot: LotConfigId(1), cell: cell(2, 3), zone: ZoneType(4) });
    round(VehicleSpawnEvent { cell: cell(1, 1), layer: 2, path_type: 1, edge: Edge::East, lane: 1, density: 0.5 });
    round(VehiclePathEvent {
        vehicle: VehicleId(5),
        cell: cell(1, 1),
        path_type: 1,
        entry: Edge::North,
        key: 0x0100_0100,
    });
    round(VehicleReleaseEvent {
        vehicle: VehicleId(5),
        cell: cell(1, 1),
        layer: 2,
        path_type: 1,
        reason: ReleaseReason::Recall,
    });
    round(VehicleDespawnEvent { vehicle: VehicleId(5), cell: cell(1, 1), path_type: 1, immediate: true });
    round(CommuteTripEvent {
        origin: cell(0, 0),
        destination: cell(3, 3),
        found: true,
        route: vec![cell(0, 0), cell(1, 1)],
        modes: vec![0, 1],
        commuters: 4,
        cost: 12.5,
    });
    round(TripGoalCostEvent {
        origin: cell(0, 0),
        destination: cell(3, 3),
        route: vec![cell(0, 0)],
        modes: vec![1],
        commuters: 2,
        cost: 7.0,
    });
    round(EdgeDensityEvent { cell: cell(2, 2), from: Edge::West, to: Edge::East, travel: 1, both: false });
    round(TrafficNetworkEvent {
        cells: (64, 64),
        tiles: vec![RoadTile { cell: cell(1, 2), kind: RoadKind::Street, turns: [0, 5, 0, 5], elevated: false }],
        connections: vec![cell(0, 10)],
    });
    round(TrafficFrameEvent { seconds: 0.016, view: CellRect { x0: 0, z0: 0, x1: 9, z1: 9 } });
    round(TrafficDrawEvent { view: CellRect { x0: 0, z0: 0, x1: 9, z1: 9 } });
    round(ScriptCommandEvent { name: "go".to_owned(), arguments: vec!["a".to_owned(), "b".to_owned()] });
    round(JobDoneEvent { job: JobId(1), kind: JobKind(7), output: b"out".to_vec(), late_ticks: 2 });
    round(SystemStepEvent { system: SystemId(1), date: date() });
    round(SystemAgentEvent { system: SystemId(1), agent: 9 });
    round(SystemMessageEvent { system: SystemId(1), message: 3 });
    round(CameraInputEvent { seconds: 0.016, paused: true, scope: Scope::Region });
    round(KeyEvent { code: 0x41, modifiers: 0b0101, pressed: true, held: false, repeat: true, scope: Scope::City });
    round(KeyEvent { code: 0x57, modifiers: 0, pressed: true, held: true, repeat: false, scope: Scope::City });
    round(UiActionEvent {
        action: 7,
        id: "dash/on".to_owned(),
        value: Some(SettingValue::Bool(true)),
        scope: Scope::City,
    });
    round(UiActionEvent { action: ui::action_id("go"), id: "go".to_owned(), value: None, scope: Scope::Region });
    round(CheatCodeEvent { code: "orbit".to_owned(), args: "fast 2".to_owned() });
    for button in [None, Some(MouseButton::Left), Some(MouseButton::Right), Some(MouseButton::Middle)] {
        for action in [MouseAction::Down, MouseAction::Up, MouseAction::Move, MouseAction::Wheel] {
            round(MouseInputEvent {
                button,
                action,
                x: 10.5,
                y: 20.25,
                dx: -1.0,
                dy: 2.0,
                wheel_delta: -3.0,
                modifiers: 0b1010,
                scope: Scope::City,
            });
        }
    }
    round(MouseInputEvent {
        button: Some(MouseButton::X2),
        action: MouseAction::Down,
        x: 0.0,
        y: 0.0,
        dx: 0.0,
        dy: 0.0,
        wheel_delta: 0.0,
        modifiers: 0,
        scope: Scope::City,
    });
}

/// This exists only in Avenue (the mod API): `KeyEvent` keeps its original fields first and appends `held` and
/// `repeat`; a mouse event is its
/// fields in order (button option tag, action tag, six f32, modifiers byte); `EventAction` is one byte like `Flow`.
#[test]
fn input_events_have_a_fixed_layout() {
    let key = KeyEvent { code: 1, modifiers: 2, pressed: true, held: true, repeat: false, scope: Scope::City };
    assert_eq!(wire::to_bytes(&key), [1, 0, 0, 0, 2, 0, 0, 0, 1, 1, 0, 0]);
    let mouse = MouseInputEvent {
        button: Some(MouseButton::Middle),
        action: MouseAction::Move,
        x: 0.0,
        y: 0.0,
        dx: 0.0,
        dy: 0.0,
        wheel_delta: 0.0,
        modifiers: 9,
        scope: Scope::City,
    };
    let bytes = wire::to_bytes(&mouse);
    assert_eq!(bytes.len(), 2 + 1 + 5 * 4 + 1 + 1);
    assert_eq!(bytes[..3], [1, 2, 2]);
    assert_eq!(bytes[bytes.len() - 2], 9);
    assert_eq!(wire::to_bytes(&EventAction::Consume), wire::to_bytes(&Flow::Cancel));
    assert_eq!(wire::to_bytes(&EventAction::Pass), wire::to_bytes(&Flow::Continue));
    assert_eq!(Flow::from(EventAction::Consume), Flow::Cancel);
    assert_eq!(EventAction::from(Flow::Continue), EventAction::Pass);
    assert_eq!(wire::from_bytes::<MouseButton>(&[5]), Err(WireError::BadTag(5)));
    assert_eq!(wire::from_bytes::<MouseAction>(&[4]), Err(WireError::BadTag(4)));
}

/// This exists only in Avenue (the mod API): the sim-write commands keep their fields and tags
/// across the wire.
#[test]
fn the_sim_write_commands_round_trip() {
    round(Command::Economy(EconomyCommand::SetTaxRate { zone: 1, wealth: 3, rate: 9.5 }));
    round(Command::Economy(EconomyCommand::SetFunding { department: 0x2000, pct: 120 }));
    round(Command::Economy(EconomyCommand::SetOrdinance { id: 0x8a, enabled: true }));
    assert_eq!(
        wire::to_bytes(&Command::Economy(EconomyCommand::SetOrdinance { id: 1, enabled: false })),
        [6, 4, 1, 0, 0, 0, 0]
    );
    assert_eq!(wire::to_bytes(&Command::Economy(EconomyCommand::SetFunding { department: 2, pct: 3 }))[..2], [6, 3]);
    assert_eq!(
        wire::to_bytes(&Command::Economy(EconomyCommand::SetTaxRate { zone: 0, wealth: 1, rate: 0.0 }))[..2],
        [6, 2]
    );
}

/// This exists only in Avenue (the mod API): the camera and shader commands keep their fields and tags across the
/// wire, NaN included (the
/// host, not the codec, drops values that are not numbers), and a short or unknown tag does not decode.
#[test]
fn the_camera_and_shader_commands_round_trip() {
    let pose = CameraPose {
        target: [1.0, -2.0, 3.5],
        distance: 400.0,
        yaw: 0.25,
        pitch: 0.75,
        roll: -0.1,
        zoom_stage: None,
        zoom_mult: 1.0,
    };
    let staged = CameraPose { zoom_stage: Some(3), zoom_mult: 0.5, ..pose };
    round(Command::Camera(CameraCommand::SetMode(CameraMode::Classic)));
    round(Command::Camera(CameraCommand::SetMode(CameraMode::Free)));
    round(Command::Camera(CameraCommand::SetMode(CameraMode::Orthographic)));
    round(Command::Camera(CameraCommand::SetPose(pose)));
    round(Command::Camera(CameraCommand::SetPose(staged)));
    round(Command::Camera(CameraCommand::SetLens(CameraLens { fov_y_deg: 45.0, near: 1.0, far: 16384.0 })));
    let limits = CameraLimits {
        pitch_min_deg: 15.0,
        pitch_max_deg: 80.0,
        dist_min: 20.0,
        dist_max: 2400.0,
        target_bounds: None,
    };
    round(Command::Camera(CameraCommand::SetLimits(limits)));
    round(Command::Camera(CameraCommand::SetLimits(CameraLimits {
        target_bounds: Some([0.0, 0.0, 4096.0, 4096.0]),
        ..limits
    })));
    round(Command::Camera(CameraCommand::AnimateTo { pose, seconds: 2.5 }));
    round(Command::Camera(CameraCommand::AnimateTo { pose: staged, seconds: 2.5 }));
    round(Command::Camera(CameraCommand::SetShaderParam { slot: 5, index: 15, value: [0.0, 1.0, -1.0, 0.5] }));
    assert_eq!(wire::to_bytes(&Command::Camera(CameraCommand::SetMode(CameraMode::Free))), [7, 0, 1]);
    assert_eq!(wire::to_bytes(&Command::Camera(CameraCommand::SetMode(CameraMode::Orthographic))), [7, 0, 2]);
    // target + distance + yaw + pitch + roll (7 f32), the zoom stage option (1 tag byte), zoom_mult (1 f32).
    assert_eq!(wire::to_bytes(&Command::Camera(CameraCommand::SetPose(pose))).len(), 2 + 7 * 4 + 1 + 4);
    assert_eq!(wire::to_bytes(&Command::Camera(CameraCommand::SetPose(staged))).len(), 2 + 7 * 4 + 2 + 4);
    assert_eq!(wire::to_bytes(&Command::Camera(CameraCommand::SetLimits(limits))).len(), 2 + 4 * 4 + 1);
    let zoom_nan = wire::to_bytes(&Command::Camera(CameraCommand::SetPose(CameraPose { zoom_mult: f32::NAN, ..pose })));
    match wire::from_bytes::<Command>(&zoom_nan) {
        Ok(Command::Camera(CameraCommand::SetPose(back))) => {
            assert!(back.zoom_mult.is_nan() && back.clamped().is_none());
        }
        other => panic!("{other:?}"),
    }
    let bounds_nan = CameraLimits { target_bounds: Some([0.0, f32::NAN, 1.0, 1.0]), ..limits };
    match wire::from_bytes::<Command>(&wire::to_bytes(&Command::Camera(CameraCommand::SetLimits(bounds_nan)))) {
        Ok(Command::Camera(CameraCommand::SetLimits(back))) => assert!(!back.is_finite()),
        other => panic!("{other:?}"),
    }
    assert_eq!(
        wire::to_bytes(&Command::Camera(CameraCommand::SetShaderParam { slot: 1, index: 2, value: [0.0; 4] }))[..4],
        [7, 5, 1, 2]
    );
    let nan = wire::to_bytes(&Command::Camera(CameraCommand::SetPose(CameraPose { yaw: f32::NAN, ..pose })));
    match wire::from_bytes::<Command>(&nan) {
        Ok(Command::Camera(CameraCommand::SetPose(back))) => assert!(back.yaw.is_nan() && !back.is_finite()),
        other => panic!("{other:?}"),
    }
    assert_eq!(wire::from_bytes::<Command>(&[9, 5]), Err(WireError::BadTag(5)));
    assert_eq!(wire::from_bytes::<Command>(&[13, 0, 0]), Err(WireError::Truncated));
    assert_eq!(wire::from_bytes::<Command>(&[46]), Err(WireError::BadTag(46)));
}

fn panel() -> PanelSpec {
    PanelSpec {
        id: "dash".to_owned(),
        title: "Dashboard".to_owned(),
        tabs: vec![TabSpec {
            id: "main".to_owned(),
            title: "Main".to_owned(),
            widgets: vec![
                UiWidget::Label { id: "funds".to_owned(), text: "§0".to_owned() },
                UiWidget::Button { id: "go".to_owned(), label: "Go".to_owned() },
                UiWidget::Separator,
                UiWidget::Row(vec![
                    UiWidget::Toggle { id: "on".to_owned(), label: "On".to_owned(), value: true },
                    UiWidget::Slider {
                        id: "speed".to_owned(),
                        label: "Speed".to_owned(),
                        min: 0.0,
                        max: 2.0,
                        step: 0.1,
                        value: 1.0,
                    },
                ]),
            ],
        }],
        width: 320,
        height: 240,
        open: false,
    }
}

/// This exists only in Avenue (the mod API): the input, cheat and UI commands keep their fields across the
/// wire.
#[test]
fn the_input_and_ui_commands_round_trip() {
    let commands = [
        Command::Camera(CameraCommand::SetCursorCapture(true)),
        Command::Cheat(CheatCommand::Register { code: "orbit".to_owned(), help: "Spin the camera".to_owned() }),
        Command::Ui(UiCommand::RegisterPanel(panel())),
        Command::Ui(UiCommand::RegisterHud(HudSpec {
            id: "trend".to_owned(),
            anchor: HudAnchor::BottomRight,
            widgets: vec![UiWidget::Label { id: "t".to_owned(), text: "+3%".to_owned() }],
        })),
        Command::Ui(UiCommand::RegisterToolbarButton(ToolbarButtonSpec {
            id: "cam".to_owned(),
            label: "Camera".to_owned(),
            tooltip: "Toggle the free camera".to_owned(),
            icon_tgi: Some((0x856d_dbac, 0x4626_0000, 0x1234)),
        })),
        Command::Ui(UiCommand::RegisterKeybinding(KeybindingSpec {
            id: "forward".to_owned(),
            key: 0x57,
            modifiers: 0,
            label: "Forward".to_owned(),
        })),
        Command::Ui(UiCommand::SetPanelOpen { id: "dash".to_owned(), open: true }),
        Command::Ui(UiCommand::SetValue {
            panel_id: "dash".to_owned(),
            widget_id: "speed".to_owned(),
            value: SettingValue::Float(1.5),
        }),
        Command::Ui(UiCommand::ShowToast { text: "Saved".to_owned(), seconds: 2.0 }),
        Command::Ui(UiCommand::SetSetting { key: "speed".to_owned(), value: SettingValue::Int(3) }),
    ];
    for command in commands {
        round(command);
    }
    assert_eq!(wire::to_bytes(&Command::Camera(CameraCommand::SetCursorCapture(false))), [7, 7, 0]);
}

/// This exists only in Avenue (the mod API): `Row`s nested past `ui::MAX_DEPTH` do not decode, so a guest cannot
/// make the host recurse
/// without bound; a nesting within the cap does.
#[test]
fn deep_rows_do_not_decode() {
    let mut ok = UiWidget::Separator;
    for _ in 0..ui::MAX_DEPTH {
        ok = UiWidget::Row(vec![ok]);
    }
    round(ok.clone());
    let deep = UiWidget::Row(vec![ok]);
    assert_eq!(wire::from_bytes::<UiWidget>(&wire::to_bytes(&deep)), Err(WireError::TooLarge));
    // A forged run of 100k row tags with one child each is refused at the cap, not on the stack.
    let mut forged = Vec::new();
    for _ in 0..100_000 {
        forged.extend_from_slice(&[5, 1, 0, 0, 0]);
    }
    assert_eq!(wire::from_bytes::<UiWidget>(&forged), Err(WireError::TooLarge));
}

/// This exists only in Avenue (the mod API): a map read crosses as its header and its values, and
/// reads back the same.
#[test]
fn a_grid_round_trips() {
    for map in GridMap::ALL {
        round(map);
    }
    let grid = GridData::new(3, 2, 1, GridValueKind::I16, (0..12).collect()).unwrap();
    round(grid.clone());
    round(Some(grid));
    round::<Option<GridData>>(None);
    round((GridMap::Crime, CellRect { x0: 1, z0: 2, x1: 30, z1: 40 }));
}

/// This exists only in Avenue (the mod API): a grid whose header passes the cap, or does not match its bytes,
/// never decodes, and the
/// check comes before any copy.
#[test]
fn a_grid_over_the_cap_or_off_its_header_does_not_decode() {
    let mut bytes = Vec::new();
    1000_u32.encode(&mut bytes);
    1000_u32.encode(&mut bytes);
    0_u8.encode(&mut bytes);
    GridValueKind::I16.encode(&mut bytes);
    // A length past the cap: refused before `take`, whatever follows.
    u32::MAX.encode(&mut bytes);
    assert_eq!(wire::from_bytes::<GridData>(&bytes), Err(WireError::TooLarge));

    // A length within the cap that disagrees with the header.
    let mut bytes = Vec::new();
    2_u32.encode(&mut bytes);
    2_u32.encode(&mut bytes);
    0_u8.encode(&mut bytes);
    GridValueKind::U8.encode(&mut bytes);
    3_u32.encode(&mut bytes);
    bytes.extend_from_slice(&[1, 2, 3]);
    assert_eq!(wire::from_bytes::<GridData>(&bytes), Err(WireError::TooLarge));

    // A header that fits the cap but whose bytes end early.
    let mut bytes = Vec::new();
    2_u32.encode(&mut bytes);
    2_u32.encode(&mut bytes);
    0_u8.encode(&mut bytes);
    GridValueKind::U8.encode(&mut bytes);
    4_u32.encode(&mut bytes);
    bytes.extend_from_slice(&[1, 2]);
    assert_eq!(wire::from_bytes::<GridData>(&bytes), Err(WireError::Truncated));

    // A bad kind tag.
    let mut bytes = Vec::new();
    1_u32.encode(&mut bytes);
    1_u32.encode(&mut bytes);
    0_u8.encode(&mut bytes);
    9_u8.encode(&mut bytes);
    assert_eq!(wire::from_bytes::<GridData>(&bytes), Err(WireError::BadTag(9)));
}
