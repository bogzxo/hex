//! Moves the file's picture between the editor tab and the Engine viewport when the same scene
//! or prefab changes workspace.

use horizon_core::{Origin, Rect};
use horizon_layout::Style;
use horizon_ui::WidgetId;

use crate::app::HexApp;
use crate::dock::DockWorkbenchHost;
use crate::engine::EngineWorkspaceView;
use crate::engine::morph::{MORPH_SECS, MorphPicture, travel};

/// Above the workbench and the workspaces, under menus and notices.
const MORPH_Z: i32 = 900;
const ICON: f32 = 16.0;

pub(super) struct Morph {
    widget: WidgetId,
    /// The icon on the editor tab.
    tab: Rect,
    /// The place in the viewport, known once the Engine view has been laid out.
    viewport: Option<Rect>,
    to_engine: bool,
    t: f32,
}

impl HexApp {
    /// Sends the picture of the document the Engine holds towards it, or back to its tab.
    pub(in crate::app) fn engine_morph_start(&mut self, to_engine: bool) {
        self.engine_morph_end();
        if self.ui.appearance().reduce_motion {
            return;
        }
        let Some(path) = self.engine_state.carried.clone() else {
            return;
        };
        // Until a 3D view is ready there is nothing the picture could become, and it would stand still over nothing.
        let view = self.engine_state.widget.and_then(|id| self.ui.get::<EngineWorkspaceView>(id));
        if to_engine && view.is_some_and(EngineWorkspaceView::is_preparing_3d) {
            return;
        }
        let viewport = self.engine_morph_target();
        // Coming back, the view has been on show, so its place is known or there is no trip.
        if !to_engine
            && (viewport.is_none() || self.engine_morph_shown_path() != Some(path.as_path()))
        {
            return;
        }
        let Some(tab) = self.engine_morph_tab() else {
            return;
        };
        let widget = self.ui.add(MorphPicture::new(&path));
        self.ui.set_z(widget, MORPH_Z);
        self.engine_state.morph = Some(Morph {
            widget,
            tab,
            viewport,
            to_engine,
            t: 0.0,
        });
        self.engine_morph_place();
        self.ui.request_redraw();
    }

    /// Moves the picture on. True while there is still way to go.
    pub(in crate::app) fn engine_morph_step(&mut self, dt: f32) -> bool {
        let Some(morph) = &mut self.engine_state.morph else {
            return false;
        };
        // A long first frame, while the workspace is built, does not skip the trip.
        morph.t += dt.clamp(0.0, 1.0 / 30.0) / MORPH_SECS;
        if morph.t >= 1.0 {
            self.engine_morph_end();
            return false;
        }
        if morph.to_engine
            && let Some(target) = self.engine_morph_target()
            && let Some(morph) = &mut self.engine_state.morph
        {
            morph.viewport = Some(target);
        }
        self.engine_morph_place();
        true
    }

    fn engine_morph_end(&mut self) {
        if let Some(morph) = self.engine_state.morph.take() {
            self.ui.remove(morph.widget);
        }
    }

    fn engine_morph_place(&mut self) {
        let Some(morph) = &self.engine_state.morph else {
            return;
        };
        let (widget, t, to_engine, tab) = (morph.widget, morph.t, morph.to_engine, morph.tab);
        // Until the view has a place the picture waits on its tab.
        let viewport = morph.viewport.unwrap_or(tab);
        let (from, to, shown) = if to_engine {
            (tab, viewport, t)
        } else {
            (viewport, tab, 1.0 - t)
        };
        let rect = travel(from, to, t);
        let thumb = self
            .engine_state
            .widget
            .and_then(|id| self.ui.get::<EngineWorkspaceView>(id))
            .and_then(EngineWorkspaceView::morph_picture);
        if let Some(picture) = self.ui.get_mut::<MorphPicture>(widget) {
            picture.set_picture(thumb);
            picture.set_shown(shown);
        }
        self.ui.set_style(
            widget,
            Style {
                anchor: Origin::TopLeft,
                pivot: Some(Origin::TopLeft),
                position: rect.min(),
                size: rect.size(),
                ..Style::default()
            },
        );
    }

    fn engine_morph_target(&self) -> Option<Rect> {
        let id = self.engine_state.widget?;
        let bounds = self.ui.bounds(id).filter(|bounds| !bounds.is_empty())?;
        Some(self.ui.get::<EngineWorkspaceView>(id)?.morph_target(bounds))
    }

    fn engine_morph_shown_path(&self) -> Option<&std::path::Path> {
        self.ui
            .get::<EngineWorkspaceView>(self.engine_state.widget?)?
            .document_path()
    }

    /// Where the icon of the active editor tab is.
    fn engine_morph_tab(&mut self) -> Option<Rect> {
        let font = self.ui.font.clone();
        let tab = self
            .ui
            .get_mut::<DockWorkbenchHost>(self.workbench_host?)?
            .active_tab_rect(&font)?;
        Some(Rect::new(
            tab.x + 10.0,
            tab.y + (tab.height - ICON) * 0.5,
            ICON,
            ICON,
        ))
    }
}

#[cfg(test)]
mod tests {
    use horizon_input::InputState;

    use crate::HexApp;
    use crate::app::args::LaunchOptions;
    use crate::bridge::AppAction;

    #[test]
    fn a_prefab_takes_its_picture_to_the_engine_and_back() {
        let dir = std::env::temp_dir().join(format!("hex-morph-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("temporary folder");
        let prefab = dir.join("player.prefab.hor");
        std::fs::write(
            &prefab,
            "prefab 2d\nentity Player {\n  position: (0, 0),\n  size: (32, 32)\n}\n",
        )
        .expect("prefab written");
        let mut app = HexApp::new(LaunchOptions::default());
        app.build_ui();
        app.open_file_at(prefab, None, None);
        app.sync_editor_tabs();
        let view = horizon_core::Rect::new(0.0, 0.0, 1440.0, 900.0);
        app.ui.update(&InputState::default(), view, 1.0 / 60.0);
        app.dispatch(AppAction::RunCommand("shell.mode.engine".to_owned()));
        assert!(app.engine_state.morph.is_some(), "the picture sets off");
        for _ in 0..60 {
            app.engine_morph_step(1.0 / 60.0);
        }
        assert!(app.engine_state.morph.is_none(), "the picture arrives");
        app.ui.update(&InputState::default(), view, 1.0 / 60.0);
        app.dispatch(AppAction::RunCommand("shell.mode.dawn".to_owned()));
        assert!(app.engine_state.morph.is_some(), "the picture comes back");
        for _ in 0..60 {
            app.engine_morph_step(1.0 / 60.0);
        }
        assert!(app.engine_state.morph.is_none(), "the picture is home");
        let _ = std::fs::remove_file(dir.join("player.prefab.hor"));
        let _ = std::fs::remove_dir(dir);
    }

    #[test]
    fn no_picture_flies_to_a_3d_view_that_is_not_ready() {
        let dir = std::env::temp_dir().join(format!("hex-morph-3d-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("temporary folder");
        let scene = dir.join("Main.scene.hor");
        std::fs::write(&scene, "scene 3d\n\nentity A {\n    position: (0, 0, 0),\n}\n").expect("scene written");
        let mut app = HexApp::new(LaunchOptions::default());
        app.build_ui();
        app.open_file_at(scene.clone(), None, None);
        app.sync_editor_tabs();
        let view = horizon_core::Rect::new(0.0, 0.0, 1440.0, 900.0);
        app.ui.update(&InputState::default(), view, 1.0 / 60.0);
        app.dispatch(AppAction::RunCommand("shell.mode.engine".to_owned()));
        assert_eq!(app.engine_state.carried.as_ref(), Some(&scene), "the scene is what the Engine shows");
        assert!(app.engine_state.morph.is_none());
        let _ = std::fs::remove_dir_all(dir);
    }
}
