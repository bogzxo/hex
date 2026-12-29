//! The tab Map: the cells of a large scene from above. A rectangle that somebody draws there loads that part of it for work.

use glam::Vec2;
use horizon_ui::Action;
use horizon_ui::controls::Tool;
use horizon_ui::region_map::{Eye, RegionMap};
use horizon_ui::view::{Parts, Said};

use super::super::cells::parts::{CellMap, PartWish};
use super::{AssetsDock, Tab};
use crate::words::counted;

pub(super) const TOOLS: &str = "part";
pub(super) const MAP: &str = "cells";
const NONE: &str = "whole";
const NEAR: &str = "near";
const ALL: &str = "all";

/// What of the scene somebody wants to have with this.
pub(super) fn wish(said: &Said) -> Option<PartWish> {
    match said {
        Said::Pressed(id) if id == NEAR => Some(PartWish::AroundCamera),
        Said::Pressed(id) if id == ALL => Some(PartWish::All),
        Said::Own(Action::Selected(at)) => Some(PartWish::Turn(*at)),
        Said::Own(Action::Custom(what)) => RegionMap::drawn(what).map(PartWish::Inside),
        _ => None,
    }
}

fn says(map: &CellMap) -> String {
    let mut says = format!("{} of {} loaded", map.loaded, counted(map.all, "cell"));
    if map.left > 0 {
        says += &format!(", cooking {}", if map.left == 1 { "1 proxy".to_owned() } else { format!("{} proxies", map.left) });
    }
    says
}

impl AssetsDock {
    /// `None` for a scene that is loaded as a whole.
    pub fn tell_cells(&self, map: Option<CellMap>) {
        let is_there = map.is_some();
        if self.cells.replace(map).is_some() || is_there {
            self.is_told.set(true);
        }
    }

    /// Whether the map is open and shows the camera somewhere else now.
    pub fn tell_eye(&self, at: Vec2, faces: Vec2) -> bool {
        let is_other = self.tab == Tab::Map && self.cells.borrow().is_some() && self.eye.get() != Eye { at, faces };
        if is_other {
            self.eye.set(Eye { at, faces });
            self.is_told.set(true);
        }
        is_other
    }

    pub(super) fn map(&self, parts: &mut Parts<'_>) {
        let cells = self.cells.borrow();
        let Some(map) = &*cells else {
            parts.message(NONE, "No cells to show. 3D scenes wider than 1,024 m are loaded in cells", 2);
            return;
        };
        parts.along();
        parts.tools(TOOLS, vec![
            Tool::words(says(map)),
            Tool::new(NEAR, "Load Around Camera").with_tip("Load the cells within the streaming distance of the camera"),
            Tool::new(ALL, "Load All").with_tip("Load every cell of the scene"),
        ]);
        parts.below();
        parts.own(MAP, None, RegionMap::default, |shown| {
            shown.set_regions(map.regions.clone());
            shown.set_outline(map.outline);
            shown.set_eye(Some(self.eye.get()));
        });
    }
}

#[cfg(test)]
mod tests {
    use horizon_core::Rect;

    use super::*;

    #[test]
    fn a_rectangle_on_the_map_loads_what_is_in_it() {
        let own = |action| wish(&Said::Own(action));
        assert_eq!(own(Action::Custom("drawn:-10,20,300,400".into())), Some(PartWish::Inside(Rect::new(-10.0, 20.0, 300.0, 400.0))));
        assert_eq!(own(Action::Selected(3)), Some(PartWish::Turn(3)));
        assert_eq!(wish(&Said::Pressed(ALL.into())), Some(PartWish::All));
        assert_eq!(own(Action::Custom("drawn:".into())), None);
    }

    #[test]
    fn the_map_says_how_much_is_loaded() {
        let map = CellMap { loaded: 67, all: 980, left: 1, ..CellMap::default() };
        assert_eq!(says(&map), "67 of 980 cells loaded, cooking 1 proxy");
        assert_eq!(says(&CellMap { loaded: 1, all: 1, left: 0, ..map }), "1 of 1 cell loaded");
    }
}
