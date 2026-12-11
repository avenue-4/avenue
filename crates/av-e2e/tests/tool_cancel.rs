//! Cancelling a tool: Esc pops the road tool, and a right click during a
//! pending road drag lays nothing and costs nothing.
//!
//! Each test boots its own game in a child process and skips without game data.

use av_e2e::read::Area;
use av_e2e::{Btn, Net, Op, Template, e2e_test, ids, original};

e2e_test!(
    /// Esc with the road tool picked pops it, so the network tool is no longer current. Nothing sits under it in a loaded city, so the current control is empty. With an empty stack, removing the current control only resets the cursor.
    fn esc_pops_the_road_tool(g) {
        let key = original!(
            "cSC4ViewInputControlNetworkTool::OnKeyDown",
            "the network tool handles the Escape key by ending itself (EndInput), which pops it off the view's input control stack"
        );
        g.load_template(Template::FlatEmpty)?;
        g.pick_net(Net::Road)?;
        g.ensure(
            g.current_tool().as_deref() == Some(ids::tool::NETWORK),
            format!("{key}: the tool is {:?} after picking the road, not the network tool", g.current_tool()),
        )?;
        g.cancel()?;
        g.ensure(
            g.current_tool().as_deref() != Some(ids::tool::NETWORK),
            format!("{key}: the tool is still {:?} after Esc", g.current_tool()),
        )?;
        g.check_invariants()
    }
);

e2e_test!(
    /// A right click while the road drag is pending cancels it: no road cells, funds unchanged.
    fn right_click_cancels_a_pending_road_drag(g) {
        let up = original!(
            "cSC4ViewInputControlNetworkTool::OnMouseUpL",
            "the road is only built when the left button is released; a right click in between cancels the pending drag, so nothing is laid"
        );
        g.load_template(Template::FlatEmpty)?;
        g.setup().funds(1_000_000)?;
        let row = Area::new(10, 10, 20, 10);
        g.show_cells(6, 6, 24, 14)?;
        g.pick_net(Net::Road)?;
        let f0 = g.funds()?;
        let a = g.cell_point(10, 10)?;
        let b = g.cell_point(20, 10)?;
        let mid = ((a.0 + b.0) / 2, (a.1 + b.1) / 2);
        // Press on A, move to B, right click there; the left button is never released.
        let ops = vec![
            (0, Op::Move(a.0, a.1)),
            (2, Op::Button(Btn::Left, true)),
            (1, Op::Move(mid.0, mid.1)),
            (1, Op::Move(b.0, b.1)),
            (1, Op::Move(b.0, b.1)),
            (1, Op::Button(Btn::Right, true)),
            (1, Op::Button(Btn::Right, false)),
        ];
        av_test::ui::schedule(ops)?;
        g.settle(8)?;
        let cells = g.net_cells_of(Net::Road, row)?.len();
        g.ensure(cells == 0, format!("{up}: {cells} road cells after the right click cancelled the drag"))?;
        g.ensure(g.funds()? == f0, format!("{up}: funds {f0} -> {} after a cancelled drag", g.funds()?))?;
        g.cancel()?;
        g.check_invariants()
    }
);
