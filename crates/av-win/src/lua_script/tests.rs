//! The windows against a real LuaScriptServer port (script crate) through its face, the
//! test window manager, and a recording message server / UI script host.
use super::*;
use script::lua::command_generator::ParameterSet;
use script::lua::{CommandGenerator, CommandServer, LuaScriptServer, ScriptServerFace};

struct NoCommands;
impl CommandServer for NoCommands {
    fn execute_command(&self, _: u32, _: &ParameterSet, _: &mut ParameterSet) -> i32 {
        0
    }
    fn register_command_generator(&self, _: &Rc<CommandGenerator>) -> bool {
        true
    }
    fn unregister_command_generator(&self, _: &Rc<CommandGenerator>) -> bool {
        true
    }
}

#[derive(Default)]
struct Ms2 {
    log: RefCell<Vec<(bool, u32)>>,
}
impl MessageServer2Interface for Ms2 {
    fn message_send(&self, _: &MessageRef) -> bool {
        true
    }
    fn message_post(&self, _: &MessageRef, _: bool) -> bool {
        true
    }
    fn add_notification(&self, _: &TargetRef, t: u32) -> bool {
        self.log.borrow_mut().push((true, t));
        true
    }
    fn remove_notification(&self, _: &TargetRef, t: u32) -> bool {
        self.log.borrow_mut().push((false, t));
        true
    }
    fn general_message_post_to_target(&self, _: &MessageRef, _: &TargetRef) -> bool {
        true
    }
    fn cancel_general_message_posts_to_target(&self, _: &TargetRef) -> bool {
        true
    }
    fn on_tick(&self, _: u32) -> bool {
        true
    }
    fn get_message_queue_size(&self) -> u32 {
        0
    }
    fn set_always_clear_queue_on_tick(&self, _: bool) {}
}

/// Builds the window a script asks for from its class argument.
type MakeWin = Box<dyn Fn(u32) -> Option<WinRef>>;

struct Host {
    server: Rc<RefCell<LuaScriptServer>>,
    ms: Rc<Ms2>,
    /// (instance, parent id, id) of each `CreateWindowFromScript`, and what it returns
    made: RefCell<Vec<(u32, Option<u32>, u32)>>,
    make: RefCell<Option<MakeWin>>,
}
impl LuaScriptHost for Host {
    fn script_server(&self) -> Option<Rc<dyn LuaScriptServerInterface>> {
        Some(Rc::new(ScriptServerFace(self.server.clone())))
    }
    fn message_server2(&self) -> Option<Rc<dyn MessageServer2Interface>> {
        Some(self.ms.clone())
    }
    fn create_window_from_script(&self, instance: u32, parent: Option<&WinRef>, id: u32) -> Option<WinRef> {
        self.made.borrow_mut().push((instance, parent.map(|p| p.get_id()), id));
        let w = self.make.borrow().as_ref().and_then(|f| f(instance))?;
        w.set_id(id);
        if let Some(p) = parent {
            p.child_add(&w);
        }
        w.init();
        Some(w)
    }
    fn data_dir(&self) -> String {
        "/data/".into()
    }
}

fn setup() -> (Rc<crate::mgr::WindowManager>, Rc<Host>) {
    let (wm, _gs) = crate::testing::setup(800, 600);
    let mut s = LuaScriptServer::new();
    assert!(s.init(Some(Rc::new(NoCommands))));
    let h = Rc::new(Host {
        server: Rc::new(RefCell::new(s)),
        ms: Rc::new(Ms2::default()),
        made: RefCell::new(Vec::new()),
        make: RefCell::new(None),
    });
    set_host(Some(h.clone()));
    (wm, h)
}

fn add_grid(parent: &dyn WinInterface, id: u32) -> WinRef {
    let g: WinRef = crate::controls::grid::WinGrid::new();
    g.set_id(id);
    parent.child_add(&g);
    g.init();
    g
}

fn cell(g: &WinRef, col: i32, row: i32) -> Option<String> {
    query_grid(&**g).unwrap().get_cell_text_value(col, row)
}

#[test]
fn sanitize_and_lines() {
    let s = |x: &str| sanitized(x);
    assert_eq!(s(""), "");
    assert_eq!(s("=[C]"), "<internal>");
    assert_eq!(s("@/a/b/script.lua"), "script");
    assert_eq!(s("dir/@x.lua"), "@x");
    let mut it = TextLineIterator::new(b"a\r\nb\n\nc\n\rd");
    let lines: Vec<&[u8]> = std::iter::from_fn(|| it.next_line()).collect();
    assert_eq!(lines, [&b"a\r\n"[..], b"b\n", b"\n", b"c\n\r", b"d"]);
    let (mut p, mut l) = (0, 0);
    assert!(!TextLineIterator::next_line_bounds(b"", &mut p, &mut l));
    assert_eq!(retrieve_script_directory(), format!("{}Scripts/TestScripts/", host_dir()));
}

fn host_dir() -> String {
    host().map(|h| h.data_dir()).unwrap_or_default()
}

#[test]
fn grid_from_source() {
    let (wm, _h) = setup();
    let main = wm.get_main_window().unwrap();
    let g = add_grid(&*main, 1);
    let grid = query_grid(&*g).unwrap();
    read_script_data_into_grid(&*grid, b"x = 1\r\n\nprint(x)\r");
    assert_eq!(cell(&g, 0, 0).as_deref(), Some("1"));
    assert_eq!(cell(&g, 2, 0).as_deref(), Some("x = 1"));
    assert_eq!(cell(&g, 0, 1).as_deref(), Some("2"));
    assert_eq!(cell(&g, 2, 1), None, "an empty line has no text cell");
    assert_eq!(cell(&g, 2, 2).as_deref(), Some("print(x)"));
    read_script_data_into_grid(&*grid, b"");
    assert_eq!(cell(&g, 0, 0), None, "cleared");
    set_host(None);
}

#[test]
fn console_lists_pauses_and_kills() {
    let (wm, h) = setup();
    let main = wm.get_main_window().unwrap();
    let c = WinLuaScriptConsole::new();
    let cw: WinRef = c.clone();
    main.child_add(&cw);
    let g = add_grid(&*cw, CONSOLE_GRID_ID);
    let a = h.server.borrow_mut().run_script_string("coroutine.yield()", "@dir/first.lua", "");
    let b = h.server.borrow_mut().run_script_string("coroutine.yield()", "second", "");
    assert!(cw.init());
    assert_eq!(*h.ms.log.borrow(), [(true, MSG_SCRIPT_STARTED), (true, MSG_SCRIPT_ENDED), (true, MSG_SCRIPT_PAUSED)]);
    assert!(c.grid().is_none());
    wm.process_posted_messages();
    assert!(c.grid().is_some(), "PostInit came through the posted message");
    assert_eq!(cell(&g, 0, 0), Some(a.to_string()));
    assert_eq!(cell(&g, 1, 0).as_deref(), Some("first"));
    assert_eq!(cell(&g, 1, 1).as_deref(), Some("second"));
    // the last created script is selected
    assert_eq!(query_grid(&*g).unwrap().get_selection().map(|s| s.row), Some(1));
    // the selected ID is read back as hexadecimal
    let id = c.get_selected_lua_script_id();
    assert_eq!(id, i32::from_str_radix(&b.to_string(), 16).unwrap());
    // select the first one (ID < 10 reads back unchanged) and pause / resume it
    query_grid(&*g).unwrap().set_selection(0, 0);
    assert!(a < 10);
    assert_eq!(c.get_selected_lua_script_id(), a);
    c.do_request_pause_lua_script();
    assert_eq!(h.server.borrow().get_script_info(a).unwrap().paused, 1);
    let m = message2(MSG_SCRIPT_PAUSED, a.wrap::<u64>());
    assert!(c.do_message2(&m));
    assert_eq!(cell(&g, 1, 0).as_deref(), Some("first (paused)"));
    // RefreshView selected the last created script again
    assert_eq!(c.get_selected_lua_script_id(), i32::from_str_radix(&b.to_string(), 16).unwrap());
    query_grid(&*g).unwrap().set_selection(0, 0);
    h.server.borrow_mut().pause_script(a.cast_unsigned());
    c.do_request_pause_lua_script();
    assert_eq!(h.server.borrow().get_script_info(a).unwrap().paused, 0, "resumed down to 0");
    // the kill button goes through DoMessage
    query_grid(&*g).unwrap().set_selection(0, 0);
    let mut m = Message::new(MSG_COMMAND, NOTIFY_ACTIVATED, BTN_CONSOLE_KILL, 0);
    assert!(cw.do_message(&mut m));
    assert!(h.server.borrow().get_script_info(a).is_none());
    assert_eq!(cell(&g, 1, 0).as_deref(), Some("second"));
    // other notifications are swallowed
    let mut m = Message::new(MSG_COMMAND, 1, BTN_CONSOLE_KILL, 0);
    assert!(cw.do_message(&mut m));
    assert!(h.server.borrow().get_script_info(b).is_some());
    // no blocking: refresh while the server is borrowed (OnTick) only shows nothing
    {
        let _held = h.server.borrow_mut();
        assert!(c.refresh_view());
        assert_eq!(cell(&g, 0, 0), None);
    }
    assert!(cw.shutdown());
    let log = h.ms.log.borrow();
    assert_eq!(&log[3..], [(false, MSG_SCRIPT_STARTED), (false, MSG_SCRIPT_ENDED), (false, MSG_SCRIPT_PAUSED)]);
    drop(log);
    set_host(None);
}

#[test]
fn console_show_and_hide() {
    let (wm, h) = setup();
    *h.make.borrow_mut() =
        Some(Box::new(|i| if i == CONSOLE_SCRIPT { create_window(CLSID_GZWIN_LUA_SCRIPT_CONSOLE) } else { None }));
    show_lua_script_console(true);
    let main = wm.get_main_window().unwrap();
    assert_eq!(*h.made.borrow(), [(CONSOLE_SCRIPT, Some(main.get_id()), CONSOLE_WIN_ID)]);
    let w = main.get_child_window_from_id_recursive(CONSOLE_WIN_ID).unwrap();
    assert!(w.query_interface(CLSID_GZWIN_LUA_SCRIPT_CONSOLE));
    w.hide_window();
    show_lua_script_console(true);
    assert_eq!(h.made.borrow().len(), 1, "an existing console is shown, not remade");
    assert!(w.get_flag(crate::flags::VISIBLE));
    // the close button hides it through ShowLuaScriptConsole(false)
    let mut m = Message::new(MSG_COMMAND, NOTIFY_ACTIVATED, BTN_CLOSE, 0);
    w.do_message(&mut m);
    assert!(main.get_child_window_from_id_recursive(CONSOLE_WIN_ID).is_none());
    set_host(None);
}

/// A view on `src` (a file under a temp dir so `CreateScriptView` can read it), with its
/// children, after `PostInit`.
fn view_on(h: &Host, wm: &crate::mgr::WindowManager, src: &str) -> (Rc<WinLuaScriptView>, i32, String) {
    let dir = std::env::temp_dir().join(format!("lua_script_view_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join(format!("s{}.lua", src.len())).to_string_lossy().into_owned();
    std::fs::write(&path, src).unwrap();
    let id = h.server.borrow_mut().run_script_file(&path, "");
    assert!(id > 0);
    let main = wm.get_main_window().unwrap();
    let v = WinLuaScriptView::new();
    let vw: WinRef = v.clone();
    main.child_add(&vw);
    let t: WinRef = crate::controls::text::new_text();
    t.set_id(VIEW_STATUS_TEXT_ID);
    vw.child_add(&t);
    let f: WinRef = crate::controls::folders::WinFolders::new();
    f.set_id(VIEW_FOLDERS_ID);
    vw.child_add(&f);
    f.init();
    add_grid(&*vw, VIEW_TEMPLATE_GRID_ID);
    assert!(vw.init());
    v.do_message2(&message2(MSG_SCRIPT_STARTED, id.wrap::<u64>()));
    (v, id, path)
}

#[test]
fn view_tabs_breakpoints_and_stepping() {
    let (wm, h) = setup();
    let src = "n = 0\nwhile true do\n  n = n + 1\n  coroutine.yield()\nend\n";
    let (v, id, path) = view_on(&h, &wm, src);
    assert_eq!(v.script_id(), id);
    assert_eq!(v.thread_id(), Some(id));
    let infos = v.infos();
    assert_eq!(infos.len(), 1);
    assert_eq!(infos[0].name, path);
    assert_eq!(infos[0].text, src.as_bytes());
    let stem = std::path::Path::new(&path).file_stem().unwrap().to_string_lossy().into_owned();
    assert_eq!(infos[0].display_name, stem);
    assert_eq!(v.get_caption(), format!("Script View ({id} - {stem})"));
    let grid = infos[0].grid.clone().unwrap();
    assert_eq!(cell(&grid, 2, 3).as_deref(), Some("  coroutine.yield()"));
    let folders = v.get_child_as(VIEW_FOLDERS_ID, crate::ids::IID_IGZWINFOLDERS).unwrap();
    assert_eq!(as_folders(&*folders).unwrap().get_count(), 1);
    // the template grid is hidden
    assert!(
        !v.get_child_as(VIEW_TEMPLATE_GRID_ID, crate::controls::grid::IID_IGZWINGRID)
            .unwrap()
            .get_flag(crate::flags::VISIBLE)
    );

    // pause count text
    v.set_pause_count(2);
    let status = v.get_child_as(VIEW_STATUS_TEXT_ID, crate::controls::text::IID_IGZWINTEXT).unwrap();
    assert_eq!(status.get_caption(), "Paused");
    v.do_message2(&{
        let m = message2(MSG_SCRIPT_PAUSED, id.wrap::<u64>());
        m.set_data(2, 0);
        m
    });
    assert_eq!((v.pause_count(), status.get_caption().as_str()), (0, ""));

    // a click on column 1 toggles a breakpoint on that row; the change marks the grid
    let click = |col: i32, row: i32, on: &WinRef| {
        let mut m = Message::new(GRID_CLICK, on.win().handle(), 0, 0);
        m.obj = Some(crate::message::WinPayload::HitInfo(Rc::new(RefCell::new(HitInfo { area: HIT_CELL, col, row }))));
        m
    };
    let vw: WinRef = v.clone();
    vw.do_message(&mut click(1, 3, &grid));
    assert!(h.server.borrow().get_breakpoint_exists(id.cast_unsigned(), &path, 3));
    vw.do_message(&mut click(2, 4, &grid));
    vw.do_message(&mut click(1, 4, &folders));
    assert!(
        !h.server.borrow().get_breakpoint_exists(id.cast_unsigned(), &path, 4),
        "other columns / windows do nothing"
    );
    v.do_message2(&message2(MSG_BREAKPOINT_CHANGED, id.wrap::<u64>()));
    assert_eq!(cell(&grid, 1, 3).as_deref(), Some("B"));
    h.server.borrow_mut().set_breakpoint_enabled(id.cast_unsigned(), &path, 3, false);
    v.refresh_breakpoint_view();
    assert_eq!(cell(&grid, 1, 3).as_deref(), Some("b"));
    let mut l = vec![];
    v.get_breakpoint_entry_list(&mut l);
    assert_eq!(l.len(), 1);
    vw.do_message(&mut click(1, 3, &grid));
    v.refresh_breakpoint_view();
    assert_eq!(cell(&grid, 1, 3), None);

    // pause / step through the buttons and the refresh message
    let cmd = |b: u64| Message::new(MSG_COMMAND, NOTIFY_ACTIVATED, b, 0);
    vw.do_message(&mut cmd(BTN_VIEW_PAUSE));
    assert_eq!(h.server.borrow().get_script_info(id).unwrap().paused, 1);
    h.server.borrow_mut().on_tick();
    vw.do_message(&mut cmd(BTN_VIEW_STEP));
    assert_eq!(h.server.borrow().get_script_info(id).unwrap().paused, 0);
    h.server.borrow_mut().on_tick();
    let before = wm.posted_count();
    vw.do_message(&mut Message::new(MSG_VIEW_TICK, 0, 0, 0));
    assert_eq!(wm.posted_count(), before + 1, "the refresh message re-posts itself");
    assert_eq!(h.server.borrow().get_script_info(id).unwrap().paused, 1, "the step pauses again");
    // once paused with a new resume count, RefreshView highlights the running line
    vw.do_message(&mut Message::new(MSG_VIEW_TICK, 0, 0, 0));
    let line = v.infos()[0].line;
    assert_eq!(line, 4, "suspended in the yield on line 4");
    // follow flag check box
    vw.do_message(&mut Message::new(MSG_COMMAND, NOTIFY_CHECK, CHECK_VIEW_FOLLOW, 0));
    assert!(!v.follow());
    // kill button, then the ended message closes the view
    vw.do_message(&mut cmd(BTN_VIEW_KILL));
    assert!(h.server.borrow().get_script_info(id).is_none());
    v.do_message2(&message2(MSG_SCRIPT_ENDED, id.wrap::<u64>() + 1));
    assert!(vw.get_parent_win().is_some(), "another script's end does not close it");
    v.do_message2(&message2(MSG_SCRIPT_ENDED, id.wrap::<u64>()));
    assert!(vw.get_parent_win().is_none(), "destroyed");
    let _ = std::fs::remove_file(&path);
    set_host(None);
}

#[test]
fn child_views() {
    let (wm, h) = setup();
    let src = "local up = 5\nlocal function f(a)\n  local b = a + up\n  coroutine.yield()\nend\nf(3)\n";
    *h.make.borrow_mut() = Some(Box::new(|i| {
        let (kind, grid) = match i {
            CALL_STACK_SCRIPT => (ViewKind::CallStack, CALL_STACK_GRID_ID),
            VARIABLES_SCRIPT => (ViewKind::Variables, VARIABLES_GRID_ID),
            BREAKPOINTS_SCRIPT => (ViewKind::Breakpoints, BREAKPOINTS_GRID_ID),
            _ => return None,
        };
        let w: WinRef = WinLuaScriptViewGeneral::new(kind);
        let g: WinRef = crate::controls::grid::WinGrid::new();
        g.set_id(grid);
        w.child_add(&g);
        g.init();
        Some(w)
    }));
    let (v, id, path) = view_on(&h, &wm, src);
    h.server.borrow_mut().on_tick();
    h.server.borrow_mut().toggle_breakpoint_exists(id.cast_unsigned(), &path, 9);
    let vw: WinRef = v.clone();
    let cmd = |b: u64| Message::new(MSG_COMMAND, NOTIFY_ACTIVATED, b, 0);
    vw.do_message(&mut cmd(BTN_VIEW_CALL_STACK));
    vw.do_message(&mut cmd(BTN_VIEW_VARIABLES));
    vw.do_message(&mut cmd(BTN_VIEW_BREAKPOINTS));
    assert_eq!(
        h.made.borrow().iter().map(|m| (m.0, m.2)).collect::<Vec<_>>(),
        [
            (CALL_STACK_SCRIPT, CALL_STACK_WIN_ID),
            (VARIABLES_SCRIPT, VARIABLES_WIN_ID),
            (BREAKPOINTS_SCRIPT, BREAKPOINTS_WIN_ID)
        ]
    );
    wm.process_posted_messages();
    let [cs, vars, bps] = v.child_views();
    let (cs, vars, bps) = (cs.unwrap(), vars.unwrap(), bps.unwrap());
    let gridw = |w: &WinRef| view_general_of(w).unwrap().grid().unwrap();
    // call stack: one row per level, the function f among them, level 0 highlighted
    let rows: Vec<String> = (0..4).filter_map(|r| cell(&gridw(&cs), 0, r)).collect();
    assert!(rows.iter().any(|r| r.contains(", line 4] f()")), "{rows:?}");
    // breakpoints: "B", "<name>, line 10", "(no condition)"
    let g = gridw(&bps);
    assert_eq!(cell(&g, 0, 0).as_deref(), Some("B"));
    let stem = std::path::Path::new(&path).file_stem().unwrap().to_string_lossy().into_owned();
    assert_eq!(cell(&g, 1, 0), Some(format!("{stem}, line 10")));
    assert_eq!(cell(&g, 2, 0).as_deref(), Some("(no condition)"));
    // variables of the level that is f: names and classes
    let level = rows.iter().position(|r| r.contains("] f()")).unwrap().trunc::<i32>();
    view_general_of(&vars).unwrap().set_current_call_level(level, true);
    let g = gridw(&vars);
    let names: Vec<String> = (0..3).filter_map(|r| cell(&g, 0, r)).collect();
    assert_eq!(names, ["a", "b", "up"]);
    assert_eq!(cell(&g, 1, 0).as_deref(), Some("local"));
    assert_eq!(cell(&g, 1, 2).as_deref(), Some("Upvalue"));
    // SetViewByCallLevel through a double click on the call stack
    let mut m = Message::new(GRID_DOUBLE_CLICK, gridw(&cs).win().handle(), 0, 0);
    m.obj = Some(crate::message::WinPayload::HitInfo(Rc::new(RefCell::new(HitInfo {
        area: HIT_CELL,
        col: 0,
        row: level,
    }))));
    cs.do_message(&mut m);
    assert_eq!(v.call_level(), level);
    assert_eq!(view_general_of(&vars).unwrap().call_level(), level);
    // only the variables class keeps a call level
    view_general_of(&cs).unwrap().set_current_call_level(7, true);
    assert_eq!(view_general_of(&cs).unwrap().call_level(), 0);
    // the close button of a child closes it through the view
    let mut m = cmd(BTN_CLOSE);
    bps.do_message(&mut m);
    assert!(v.child_views()[2].is_none());
    assert!(bps.get_parent_win().is_none());
    // Shutdown closes the rest
    assert!(vw.shutdown());
    assert!(v.child_views().iter().all(std::option::Option::is_none));
    let _ = std::fs::remove_file(&path);
    set_host(None);
}

#[test]
fn show_view_finds_or_makes() {
    let (wm, h) = setup();
    *h.make.borrow_mut() =
        Some(Box::new(|i| if i == VIEW_SCRIPT { create_window(CLSID_GZWIN_LUA_SCRIPT_VIEW) } else { None }));
    let id = h.server.borrow_mut().run_script_string("coroutine.yield()", "x", "");
    show_lua_script_view(id, true);
    let w = find_lua_script_view_window(id).expect("made and told its script");
    assert!(find_lua_script_view_window(id + 1).is_none());
    show_lua_script_view(id, true);
    assert_eq!(h.made.borrow().len(), 1);
    show_lua_script_view(id, false);
    assert!(w.get_parent_win().is_none());
    assert!(find_lua_script_view_window(id).is_none());
    let _ = wm;
    set_host(None);
}

#[test]
fn factories_and_interfaces() {
    let (_wm, _h) = setup();
    for (c, iid) in [
        (CLSID_GZWIN_LUA_SCRIPT_CONSOLE, CLSID_GZWIN_LUA_SCRIPT_CONSOLE),
        (CLSID_GZWIN_LUA_SCRIPT_VIEW, CLSID_GZWIN_LUA_SCRIPT_VIEW),
        (CLSID_GZWIN_LUA_SCRIPT_VIEW_CALL_STACK, IID_GZWIN_LUA_SCRIPT_VIEW_GENERAL),
        (CLSID_GZWIN_LUA_SCRIPT_VIEW_VARIABLES, IID_GZWIN_LUA_SCRIPT_VIEW_GENERAL),
        (CLSID_GZWIN_LUA_SCRIPT_VIEW_BREAKPOINTS, IID_GZWIN_LUA_SCRIPT_VIEW_GENERAL),
    ] {
        let w = create_window(c).unwrap();
        assert!(w.query_interface(iid));
        assert!(w.query_interface(crate::ids::IID_IGZWINGEN));
        assert!(r#gen::as_win_gen(&*w).is_some());
    }
    assert!(create_window(CLSID_GZWIN_LUA_SCRIPT_VIEW).unwrap().query_interface(IID_IGZMESSAGETARGET2));
    assert!(create_window(1).is_none());
    let v = WinLuaScriptView::new();
    assert_eq!((v.script_id(), v.pause_count(), v.follow(), v.call_level()), (-1, 0, true, 0));
    set_host(None);
}
