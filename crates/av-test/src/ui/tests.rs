use super::*;

#[test]
fn schedule_releases_by_pump_turn() {
    let mut s = Schedule::default();
    for (g, op) in click_ops(10, 20, Btn::Left) {
        s.push(g, op);
    }
    assert_eq!(s.pending(), 3);
    assert_eq!(s.advance(), vec![Op::Move(10, 20), Op::Button(Btn::Left, true)]);
    assert_eq!(s.advance(), vec![Op::Button(Btn::Left, false)]);
    assert_eq!(s.advance(), vec![]);
    // Scheduled later: due after the current turn, not in the past.
    s.push(0, Op::Wheel(1.0));
    assert_eq!(s.advance(), vec![Op::Wheel(1.0)]);
}

#[test]
fn drag_moves_one_turn_apart() {
    let ops = drag_ops((0, 0), (100, 50), Btn::Right, 4);
    let moves: Vec<_> =
        ops.iter().filter_map(|(_, o)| if let Op::Move(x, y) = o { Some((*x, *y)) } else { None }).collect();
    assert_eq!(moves, vec![(0, 0), (25, 13), (50, 25), (75, 38), (100, 50)]);
    assert_eq!(ops.first().unwrap().0, 0);
    assert_eq!(ops.last().unwrap(), &(1, Op::Button(Btn::Right, false)));
    let mut s = Schedule::default();
    for (g, op) in ops {
        s.push(g, op);
    }
    let mut turns = 0;
    while s.pending() > 0 {
        s.advance();
        turns += 1;
    }
    assert_eq!(turns, 6);
}

#[test]
fn key_names_and_chords() {
    assert_eq!(key_scancode("Esc"), Some(41));
    assert_eq!(key_scancode("a"), Some(4));
    assert_eq!(key_scancode("z"), Some(29));
    assert_eq!(key_scancode("1"), Some(30));
    assert_eq!(key_scancode("0"), Some(39));
    assert_eq!(key_scancode("f1"), Some(58));
    assert_eq!(key_scancode("f12"), Some(69));
    assert_eq!(key_scancode("f13"), None);
    assert_eq!(key_scancode("nope"), None);
    let ops = key_ops("ctrl+shift+s").unwrap();
    let keys: Vec<_> = ops.iter().map(|(_, o)| o.clone()).collect();
    assert_eq!(
        keys,
        vec![
            Op::Key(224, true, None),
            Op::Key(225, true, None),
            Op::Key(22, true, None),
            Op::Key(22, false, None),
            Op::Key(225, false, None),
            Op::Key(224, false, None),
        ]
    );
    assert_eq!(key_ops("shift+a").unwrap()[1].1, Op::Key(4, true, Some("A".into())));
    assert!(key_ops("a+b").is_err());
    assert!(key_ops("").is_err());
}

#[test]
fn targets_parse_and_match_a_suffix_of_the_chain() {
    assert_eq!(parse_target("0x10/20/0xFF").unwrap(), vec![16, 20, 255]);
    assert!(parse_target("0xzz").is_err());
    assert!(parse_target("").is_err());
    let row = |id, chain: Vec<u32>| Row {
        depth: chain.len() - 1,
        id,
        kind: "btn",
        enabled: true,
        rect: (0, 0, 1, 1),
        chain,
        win: None,
    };
    let rows = vec![row(1, vec![1]), row(5, vec![1, 2, 5]), row(5, vec![1, 3, 5]), row(7, vec![1, 3, 7])];
    assert_eq!(find(&rows, &[5]).unwrap().chain, vec![1, 2, 5]);
    assert_eq!(find(&rows, &[3, 5]).unwrap().chain, vec![1, 3, 5]);
    assert_eq!(find(&rows, &[1, 3, 5]).unwrap().chain, vec![1, 3, 5]);
    assert!(find(&rows, &[2, 7]).is_none());
}

#[test]
fn block_format() {
    let h = Header {
        tool: Some("cSC4ViewInputControlDemolish".into()),
        modal_nest: 1,
        modal: Some(0xabc),
        capture: None,
        focus: Some(1),
        frame: 42,
    };
    let rows = vec![
        Row { depth: 0, id: 1, kind: "win", enabled: true, rect: (0, 0, 1024, 768), chain: vec![1], win: None },
        Row {
            depth: 1,
            id: 0x8998bbdf,
            kind: "btn",
            enabled: false,
            rect: (10, 700, 32, 30),
            chain: vec![1, 0x8998bbdf],
            win: None,
        },
    ];
    assert_eq!(
        format_block(&h, &rows),
        "ui tool=cSC4ViewInputControlDemolish modal=1:0x00000abc capture=- focus=0x00000001 | frame=42\nw 0 0x00000001 win e=1 0 0 1024 768\nw 1 0x8998bbdf btn e=0 10 700 32 30\n"
    );
}

#[test]
fn catalog_rows_invert_the_views_pick() {
    // Maps a mouse y-position to a row index: `row = (y - gap / 2) / (h + gap) + scroll`.
    let pick = |y: i32, h: i32, gap: i32, scroll: i32| (y - gap / 2) / (h + gap) + scroll;
    for (h, gap, scroll) in [(45, 4, 0), (45, 4, 3), (30, 0, 1), (49, 7, 0)] {
        for i in scroll..scroll + 6 {
            let (x, y) = catalog_row_point(i, scroll, 120, h, gap, 140, 2000).unwrap();
            assert_eq!(pick(y, h, gap, scroll), i, "h {h} gap {gap} scroll {scroll} row {i}");
            assert_eq!(x, 60);
        }
    }
    // Above the scroll position, or past the window's height: not on screen.
    assert_eq!(catalog_row_point(0, 1, 120, 45, 4, 140, 400), None);
    assert_eq!(catalog_row_point(9, 0, 120, 45, 4, 140, 400), None);
    // No item width yet: the window's.
    assert_eq!(catalog_row_point(0, 0, 0, 45, 4, 140, 400), Some((70, 24)));
}

#[test]
fn scrolling_to_a_hidden_row_is_one_wheel_turn_per_row() {
    // 8 rows shown from 0: row 10 needs 3 turns of -3 lines (OnMouseWheel delta / -300).
    let (n, ops) = scroll_ops(10, 0, 8, (50, 60));
    assert_eq!(n, 3);
    assert_eq!(ops[0], (0, Op::Move(50, 60)));
    assert_eq!(ops[1..].to_vec(), vec![(1, Op::Wheel(-3.0)); 3]);
    assert_eq!(scroll_ops(7, 0, 8, (0, 0)).0, 0);
    // The item click hovers a turn before pressing, for the view's highlight.
    let c = item_click_ops(5, 6);
    assert_eq!(c.iter().filter(|(_, o)| matches!(o, Op::Move(..))).count(), 2);
    assert_eq!(c.last().unwrap(), &(1, Op::Button(Btn::Left, false)));
    assert_eq!(key_ops(".").unwrap()[0].1, Op::Key(55, true, Some(".".into())));
}

#[test]
fn rect_points_stay_inside_the_window() {
    assert_eq!(rect_point((10, 20, 20, 18), 0.5, 0.5), (20, 29));
    // A spinner's up arrow: the upper half (calc_mouse_pos: y < h / 2).
    let (_, y) = rect_point((374, 471, 20, 18), 0.5, 0.25);
    assert!(y - 471 < 18 / 2);
    assert_eq!(rect_point((0, 0, 20, 18), 1.0, 1.0), (19, 17));
    assert_eq!(rect_point((0, 0, 20, 18), -1.0, 2.0), (0, 17));
}

#[test]
fn buttons_by_name() {
    assert_eq!(Btn::parse(None), Ok(Btn::Left));
    assert_eq!(Btn::parse(Some("right")), Ok(Btn::Right));
    assert!(Btn::parse(Some("x")).is_err());
}

/// Behaviour: a scheduled move to the cursor's current position emits no event; a move elsewhere emits one.
/// Why: SDL drops zero-motion mouse moves, so the original gets nothing when a script moves the cursor where it is.
#[test]
fn a_move_to_the_current_position_emits_nothing() {
    let (queue, sender) = av_win::platform::WinEventQueue::new();
    let mut win = WinitInput::new(sender, (800, 600), 1.0);
    let count = |win: &mut WinitInput, x, y| {
        move_cursor(win, x, y);
        queue.push(av_win::platform::CanvasEvent::Quit);
        queue.pump_os();
        let mut n = 0;
        while let Some(ev) = queue.pop() {
            if !matches!(ev, av_win::platform::CanvasEvent::Quit) {
                n += 1;
            }
        }
        n
    };
    assert_eq!(count(&mut win, 10, 20), 1, "a real move emits one event");
    assert_eq!(count(&mut win, 10, 20), 0, "a move to the current position emits nothing");
    assert_eq!(count(&mut win, 11, 20), 1, "a one-pixel move emits one event");
}
