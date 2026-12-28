//! What a press in the dock below the viewport does: the assets, the console, the profiler, the clips and the markers.

use super::*;

impl EngineWorkspaceView {
    /// Does what a place in the dock is for. Gives back what is none.
    pub(super) fn press_in_dock(&mut self, hit: Hit, point: Vec2, double: bool, ctx: &mut EventCtx) -> Option<Hit> {
        match hit {
            Hit::PlaceMarks => self.place_marks(),
            Hit::PlaceKind(kind) => self.place_kind(&kind),
            Hit::NewKind => self.new_kind(),
            Hit::Listed(press) => self.press_listed(press, double),
            Hit::DockTab(tab) => {
                self.dock.tab = tab;
                self.dock.offset = 0.0;
            }
            Hit::AssetKinds => {
                self.popup = if matches!(self.popup, Some(Popup::Files)) { None } else { Some(Popup::Files) };
            }
            Hit::AssetCategory(category) => {
                (self.dock.category, self.dock.offset) = (category, 0.0);
                self.popup = None;
            }
            Hit::AssetDeep => {
                (self.dock.is_deep, self.dock.offset) = (!self.dock.is_deep, 0.0);
                self.popup = None;
            }
            Hit::AssetSearch => self.begin_edit(Edit::Assets, self.dock.search.clone()),
            Hit::EndAssetSearch => {
                self.dock.search.clear();
                self.dock.offset = 0.0;
            }
            Hit::AssetSize => {
                let area = self.hits.borrow().iter().rfind(|region| region.hit == Hit::AssetSize).map(|region| region.area);
                if let Some(area) = area {
                    self.drag = Some(Drag::AssetSize(area));
                    self.dock.size = parts::share_at(area, point.x);
                }
            }
            Hit::AssetWay(folder) => self.dock.go_to(&folder),
            Hit::AssetFolder(folder) if double => self.dock.go_to(&folder),
            Hit::AssetFolder(folder) => (self.dock.chosen_folder, self.dock.selected) = (Some(folder), None),
            Hit::AssetFold(model) => self.dock.fold(model),
            Hit::Asset(index) => {
                (self.dock.selected, self.dock.chosen_folder) = (Some(index), None);
                if double {
                    if let Some(path) = self.dock.files.get(index).cloned() {
                        match Category::path(&path) {
                            Some(Category::Scenes | Category::Prefabs) => self.load(path),
                            Some(Category::Scripts | Category::Environments) => self.files_to_open.push((path, None)),
                            Some(Category::Sprites) => self.dock.tab = Tab::Animation,
                            _ if self.dock.is_animation(&path) => self.try_clips(path),
                            _ if incoming::is_model(&path) => self.open_rig(&path),
                            _ => {}
                        }
                    }
                } else {
                    self.drag = Some(Drag::Asset {
                        index,
                        start: point,
                    });
                }
            }
            Hit::Severity(severity) => {
                self.dock.severity = severity;
                self.dock.offset = 0.0;
            }
            Hit::ClearConsole => self.dock.clear_console(),
            Hit::ConsoleLocation(index) => {
                if let Some((mut path, row, col)) = self
                    .dock
                    .console
                    .get(index)
                    .and_then(|line| assets_dock::location(&line.text))
                {
                    if path.is_relative()
                        && let Some(root) = &self.root
                    {
                        path = root.join(path);
                    }
                    self.files_to_open.push((path, Some((row, col))));
                }
            }
            Hit::ProfilerHint => {}
            Hit::ClipStep(control, by) => {
                self.dock
                    .anim
                    .step(control, if self.shift { by * 8 } else { by });
            }
            Hit::ClipPlay => self.dock.anim.toggle_play(),
            Hit::ClipLoop => self.dock.anim.toggle_loop(),
            Hit::ClipCopy => {
                if let Some(snippet) = self.dock.anim.snippet() {
                    ctx.copy_text(snippet);
                    self.push_console("Copied the sprite sheet with this clip.".into(), false);
                }
            }
            Hit::ClipSave => {
                self.save_clip();
            }
            Hit::ClipApply => self.apply_clip(),
            Hit::Timeline => {
                let area = self
                    .hits
                    .borrow()
                    .iter()
                    .rfind(|region| region.hit == Hit::Timeline)
                    .map(|region| region.area);
                if let Some(area) = area {
                    self.drag = Some(Drag::Timeline { area });
                    self.scrub_timeline(point.x, area);
                    self.ask_rewind(ctx);
                }
            }
            other => return Some(other),
        }
        None
    }
}
