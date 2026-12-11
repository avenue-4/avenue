//! The QA mode's view of the running game ([`super::Host`]) on the present tick: the screen it
//! shows, the frame readback, the region's cities, the live window tree and the city's state.

use std::rc::Rc;

use av_iface::prelude::ctx;
use av_win::platform::{CanvasEvent, Gesture};
use av_win::win::WinRef;
use framework::cast::IntCast;

use super::super::PresentTick;
use super::{CityEntry, CityInfo, Host, Input, Mode, UiNode};

/// The windows `inspect_ui` lists at most (a runaway tree must not make an endless answer).
const MAX_WINDOWS: usize = 4000;

/// The control interfaces `inspect_ui` names, most specific first.
const KINDS: [(u32, &str); 14] = [
    (av_win::ids::IID_IGZWINBTN, "button"),
    (av_win::ids::IID_IGZWINTEXTEDIT, "text_edit"),
    (av_win::ids::IID_IGZWINLINEINPUT, "line_input"),
    (av_win::ids::IID_IGZWINTEXT, "text"),
    (av_win::ids::IID_IGZWINLISTBOX, "list_box"),
    (av_win::ids::IID_IGZWINCOMBO, "combo"),
    (av_win::ids::IID_IGZWINSLIDER, "slider"),
    (av_win::ids::IID_IGZWINSPINNER, "spinner"),
    (av_win::ids::IID_IGZWINSCROLLBAR, "scrollbar"),
    (av_win::ids::IID_IGZWINSCROLLBAR2, "scrollbar"),
    (av_win::ids::IID_IGZWINOPTGRP, "option_group"),
    (av_win::ids::IID_IGZWINGRID, "grid"),
    (av_win::ids::IID_IGZWINTREEVIEW, "tree_view"),
    (av_win::ids::IID_IGZWINBMP, "bitmap"),
];

/// The kind of the first interface of [`KINDS`] the window answers to, else `"window"`.
pub fn kind_of(answers: impl Fn(u32) -> bool) -> &'static str {
    KINDS.iter().find(|(iid, _)| answers(*iid)).map_or("window", |(_, name)| name)
}

fn region_screen(tick: &PresentTick) -> Option<Rc<av_ui::win_region_screen::WinRegionScreen>> {
    let screen = tick.win.current_screen.borrow().clone()?;
    av_ui::win_region_screen::WinRegionScreen::concrete(&screen)
}

/// The shown windows under `win`, parents before children; a hidden window hides its subtree.
fn walk(win: &WinRef, depth: u32, out: &mut Vec<UiNode>) {
    if !win.is_visible() || out.len() >= MAX_WINDOWS {
        return;
    }
    let (mut l, mut t) = (0, 0);
    win.window_to_screen_coordinates(&mut l, &mut t);
    out.push(UiNode {
        id: win.get_id(),
        kind: kind_of(|iid| win.query_interface(iid)).to_owned(),
        text: win.get_caption(),
        tip: av_win::controls::btn::as_btn(&**win)
            .map_or(String::new(), av_win::controls::btn::WinBtnInterface::get_tip_text),
        rect: [l, t, l + win.get_w(), t + win.get_h()],
        visible: true,
        enabled: win.is_enabled(),
        depth,
    });
    for child in win.win().children().iter() {
        walk(child, depth + 1, out);
    }
}

impl Host for PresentTick {
    fn mode(&self) -> Mode {
        let region = self
            .win
            .current_screen
            .borrow()
            .as_ref()
            .is_some_and(|s| s.get_id() == av_ui::win_region_screen::REGION_SCREEN_ID);
        if region {
            Mode::Region
        } else if ctx().try_view3d().is_some() {
            Mode::City
        } else {
            Mode::Boot
        }
    }

    fn screenshot(&self, path: &str) -> Result<(u32, u32), String> {
        let (w, h) = self.gs.physical_size();
        let rgba = avenue::platform::frame::shot(&self.gs, self.scale.get());
        let file = std::fs::File::create(path).map_err(|e| format!("{path}: {e}"))?;
        let mut encoder = png::Encoder::new(std::io::BufWriter::new(file), w, h);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder.write_header().map_err(|e| format!("{path}: {e}"))?;
        writer.write_image_data(&rgba).map_err(|e| format!("{path}: {e}"))?;
        writer.finish().map_err(|e| format!("{path}: {e}"))?;
        Ok((w, h))
    }

    fn cities(&self) -> Vec<CityEntry> {
        let Some(rs) = region_screen(self) else { return Vec::new() };
        let cities = rs.cities.borrow().clone();
        cities
            .iter()
            .enumerate()
            .map(|(index, c)| {
                // The city's tile position: x in the low half, y in the high half.
                let (x, y) = ((c.f8.trunc::<u32>()).cast_signed(), ((c.f8 >> 32).trunc::<u32>()).cast_signed());
                let regional = rs.get_or_create_regional_city(x, y, i32::from(c.byte_18), false);
                let name = regional.as_ref().map_or(String::new(), |r| {
                    let mut s = framework::string::EngineString::new();
                    r.get_city_name(&mut s);
                    s.as_str().to_owned()
                });
                CityEntry { index, name, established: regional.is_some_and(|r| r.get_established()) }
            })
            .collect()
    }

    fn enter_city(&self, index: usize) -> Result<(), String> {
        if region_screen(self).is_none() {
            return Err("not on the region screen".into());
        }
        self.click_city_twice(index);
        Ok(())
    }

    fn inject(&self, input: Input) {
        super::push_input(input);
    }

    fn injected(&self) -> u64 {
        super::inputs_applied()
    }

    fn gesture(&self, gesture: Gesture) {
        self.sender.send(CanvasEvent::Gesture(gesture));
    }

    fn view_center(&self) -> Result<(i32, i32), String> {
        let view = ctx().try_view3d_win().ok_or("no city view (enter a city first)")?;
        let wm = av_win::services::wm().ok_or("no window manager")?;
        // What the gesture handler itself asks before it moves the camera.
        if wm.get_modal_win().is_some() {
            return Err("a modal dialog is open: close it first (see inspect_ui)".into());
        }
        let (mut x, mut y) = (view.get_w() / 2, view.get_h() / 2);
        view.window_to_screen_coordinates(&mut x, &mut y);
        let hit = wm.get_main_window().and_then(|main| main.get_child_window_from_cursor_point(x, y));
        if hit.is_none_or(|hit| hit.win().handle() != view.win().handle()) {
            return Err(format!("a window covers the city view's center ({x}, {y}): close it first (see inspect_ui)"));
        }
        Ok((x, y))
    }

    fn ui(&self) -> Vec<UiNode> {
        let mut out = Vec::new();
        let Some(wm) = av_win::services::wm() else { return out };
        if let Some(main) = wm.get_main_window() {
            walk(&main, 0, &mut out);
        }
        out
    }

    fn city(&self) -> Option<CityInfo> {
        let city = ctx().try_city()?;
        let view = avenue::view3_d_win::View3DWin::concrete(&ctx().try_view3d()?)?;
        let mut info = CityInfo::default();
        let mut name = framework::string::EngineString::new();
        city.get_city_name(&mut name);
        name.as_str().clone_into(&mut info.name);
        if let Some(budget) = city.get_budget_simulator() {
            info.funds = budget.get_total_funds();
        }
        if let Some(residential) = city.get_residential_simulator() {
            info.population = residential.get_population();
        }
        if let Some(sim) = view.simulator.borrow().clone() {
            let (mut y, mut m, mut d) = (0, 0, 0);
            sim.get_sim_date_fields(Some(&mut y), Some(&mut m), Some(&mut d), None, None);
            info.date = (y, m, d);
            info.speed = sim.get_sim_speed();
            info.paused = sim.is_paused();
        }
        let camera = view.camera.borrow().as_ref().and_then(avenue::camera_control::CameraControlImpl::concrete);
        if let Some(cc) = camera {
            info.zoom = cc.zoom.get() + 1;
            info.rotation = cc.rotation.get();
            info.camera_pos = cc.view_target_position.get();
            info.camera_mode = format!("{:?}", cc.camera_mode()).to_ascii_lowercase();
        }
        info.active_mods = av_mods::site::with_mods(|mods| mods.load_order().iter().map(ToString::to_string).collect())
            .unwrap_or_default();
        Some(info)
    }

    #[cfg(feature = "blitz-ui")]
    fn hud(&self, selector: &str) -> Result<super::HudInfo, String> {
        use framework::cast::FloatCast;
        let nodes = avenue::ui_bridge::query(selector)?;
        let status = avenue::ui_bridge::status().ok_or("the HTML HUD is not up")?;
        let nodes = nodes
            .into_iter()
            .map(|n| {
                let edge = |v: f32| v.round().trunc_sat::<i32>();
                super::HudNode {
                    tag: n.tag,
                    id: n.id,
                    class: n.class,
                    text: n.text,
                    rect: [
                        edge(n.rect.x),
                        edge(n.rect.y),
                        edge(n.rect.x + n.rect.width),
                        edge(n.rect.y + n.rect.height),
                    ],
                    actions: n.actions,
                }
            })
            .collect();
        Ok(super::HudInfo {
            theme: status.theme,
            backend: status.backend.to_owned(),
            size: status.size,
            scale: status.scale,
            renders: status.renders,
            errors: status.errors,
            frames: status.frames,
            paints: status.paints,
            update_us: status.update_us,
            paint_us: status.paint_us,
            nodes,
        })
    }

    fn quit(&self) {
        super::request_quit();
    }
}

#[cfg(test)]
mod tests {
    use super::kind_of;

    /// `inspect_ui`'s `kind` lets a tool tell a button from a panel: the first control
    /// interface the window answers to, a plain window otherwise.
    #[test]
    fn a_window_is_named_after_its_control_interface() {
        assert_eq!(kind_of(|iid| iid == av_win::ids::IID_IGZWINBTN), "button");
        assert_eq!(kind_of(|iid| iid == av_win::ids::IID_IGZWINSCROLLBAR2), "scrollbar");
        // A text edit also answers to the text interface: the more specific name wins.
        assert_eq!(
            kind_of(|iid| [av_win::ids::IID_IGZWINTEXT, av_win::ids::IID_IGZWINTEXTEDIT].contains(&iid)),
            "text_edit"
        );
        assert_eq!(kind_of(|_| false), "window");
    }
}
