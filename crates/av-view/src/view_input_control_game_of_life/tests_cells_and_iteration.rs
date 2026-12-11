use super::*;
use ::av_ui::marked_cell_view::MarkedCellView;

fn with_view() -> ViewInputControlGameOfLife {
    let c = ViewInputControlGameOfLife::new();
    *c.marked_view.borrow_mut() = Some(Rc::new(MarkedCellView::new()));
    c
}

/// Marks the cell at (x, y) in the view.
#[test]
fn static_cell_on_function_adds_cell() {
    let c = with_view();
    ViewInputControlGameOfLife::static_cell_on_function(3, 7, &c);
    ViewInputControlGameOfLife::static_cell_on_function(-1, 0, &c);
    let v = c.marked_view.borrow().clone().unwrap();
    let st = v.st.borrow();
    let cells = &st.cells;
    assert_eq!(cells.len(), 2);
    assert_eq!((cells[0].x, cells[0].y), (3, 7));
    assert_eq!((cells[1].x, cells[1].y), (-1, 0));
}

/// Clears the marked cells and advances the simulation by one generation.
/// A vertical blinker becomes horizontal in the resulting grid.
#[test]
fn do_message_clears_and_iterates() {
    let c = with_view();
    c.marked_view.borrow().as_ref().unwrap().add_marked_cell(1, 1);
    {
        let mut s = c.sim.borrow_mut();
        s.init(5, 5, false);
        for y in 1..4 {
            s.next_grid[y * 5 + 2] = 1;
            s.current_grid[y * 5 + 2] = 1;
        }
    }
    assert!(c.do_message(None));
    assert!(c.marked_view.borrow().as_ref().unwrap().st.borrow().cells.is_empty());
    let s = c.sim.borrow();
    let live: Vec<usize> = (0..25).filter(|&i| s.next_grid[i] != 0).collect();
    assert_eq!(live, vec![11, 12, 13]);
}

/// If the view is not initialized, returns `true` and does nothing.
#[test]
fn shutdown_not_initialized_is_noop() {
    let c = with_view();
    assert!(c.shutdown());
    assert!(c.marked_view.borrow().is_some());
}
