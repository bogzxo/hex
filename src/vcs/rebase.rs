//! Lightweight Git workspace checkpoints (`refs/hex/checkpoints/*`) and floating interactive
//! rebase planner (`GitInteractiveRebase.cs`).
//!
//! Checkpoints use `git stash create` + `git update-ref` so creating a snapshot never disturbs
//! the working tree or index. Interactive rebase builds a `git-rebase-todo` list and runs
//! `git rebase -i` non-interactively through `GIT_SEQUENCE_EDITOR`.

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{SystemTime, UNIX_EPOCH};

use glam::{Vec2, vec2};
use horizon_core::{Color, Rect};
use horizon_graphics::{Canvas, Font, TextOptions};
use horizon_input::{Event, InputEvent, Key, MouseButton, Phase};
use horizon_ui::theme::TextRole;
use horizon_ui::{Action, EventCtx, Paint, Widget};

const CHECKPOINT_REF_PREFIX: &str = "refs/hex/checkpoints/";
const PLANNER_W: f32 = 680.0;
const PLANNER_H: f32 = 460.0;
const ROW_H: f32 = 28.0;

/// One saved workspace checkpoint snapshot.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GitCheckpoint {
    pub ref_name: String,
    pub oid: String,
    pub label: String,
    pub created_unix: u64,
}

/// Interactive rebase action for one commit in `git-rebase-todo`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum RebaseAction {
    #[default]
    Pick,
    Reword,
    Squash,
    Fixup,
    Drop,
}

impl RebaseAction {
    #[must_use]
    pub const fn keyword(self) -> &'static str {
        match self {
            Self::Pick => "pick",
            Self::Reword => "reword",
            Self::Squash => "squash",
            Self::Fixup => "fixup",
            Self::Drop => "drop",
        }
    }

    #[must_use]
    pub const fn next(self) -> Self {
        match self {
            Self::Pick => Self::Reword,
            Self::Reword => Self::Squash,
            Self::Squash => Self::Fixup,
            Self::Fixup => Self::Drop,
            Self::Drop => Self::Pick,
        }
    }

    #[must_use]
    pub const fn tint(self) -> Color {
        match self {
            Self::Pick => Color::rgb(0.36, 0.78, 0.56),
            Self::Reword => Color::rgb(0.45, 0.72, 0.96),
            Self::Squash => Color::rgb(0.95, 0.74, 0.30),
            Self::Fixup => Color::rgb(0.82, 0.60, 0.96),
            Self::Drop => Color::rgb(0.94, 0.42, 0.42),
        }
    }
}

/// One commit row inside the interactive rebase planner.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RebaseCommit {
    pub oid: String,
    pub short_oid: String,
    pub subject: String,
    pub action: RebaseAction,
}

/// Complete rebase plan for a repository.
#[derive(Clone, Debug, Default)]
pub struct RebasePlan {
    pub repo: PathBuf,
    pub base: String,
    pub commits: Vec<RebaseCommit>,
}

fn git_cmd(repo: &Path) -> Command {
    let mut cmd = Command::new("git");
    cmd.current_dir(repo)
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_ASKPASS", "")
        .env("GCM_INTERACTIVE", "never")
        .arg("-c")
        .arg("credential.interactive=false")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }
    cmd
}

/// Creates a lightweight Git checkpoint without disturbing the working tree.
pub fn create_checkpoint(repo: &Path, note: Option<&str>) -> Result<GitCheckpoint, String> {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let label = note
        .filter(|s| !s.trim().is_empty())
        .map(str::to_owned)
        .unwrap_or_else(|| format!("checkpoint-{now}"));
    let out = git_cmd(repo)
        .args(["stash", "create", &label])
        .output()
        .map_err(|e| format!("git stash create failed: {e}"))?;
    if !out.status.success() {
        return Err(String::from_utf8_lossy(&out.stderr).trim().to_owned());
    }
    let mut oid = String::from_utf8_lossy(&out.stdout).trim().to_owned();
    if oid.is_empty() {
        // Working tree is clean: snapshot HEAD so the user still gets a named checkpoint.
        let head = git_cmd(repo)
            .args(["rev-parse", "HEAD"])
            .output()
            .map_err(|e| format!("git rev-parse HEAD failed: {e}"))?;
        oid = String::from_utf8_lossy(&head.stdout).trim().to_owned();
    }
    if oid.is_empty() {
        return Err("Repository has no commits yet.".to_owned());
    }
    let short = &oid[..oid.len().min(7)];
    let ref_name = format!("{CHECKPOINT_REF_PREFIX}{now}-{short}");
    let upd = git_cmd(repo)
        .args(["update-ref", "-m", &label, &ref_name, &oid])
        .output()
        .map_err(|e| format!("git update-ref failed: {e}"))?;
    if !upd.status.success() {
        return Err(String::from_utf8_lossy(&upd.stderr).trim().to_owned());
    }
    Ok(GitCheckpoint {
        ref_name,
        oid,
        label,
        created_unix: now,
    })
}

/// Lists saved workspace checkpoints newest first.
#[must_use]
pub fn list_checkpoints(repo: &Path) -> Vec<GitCheckpoint> {
    let Ok(out) = git_cmd(repo)
        .args([
            "for-each-ref",
            "--sort=-committerdate",
            "--format=%(refname)\t%(objectname)\t%(committerdate:unix)\t%(subject)",
            CHECKPOINT_REF_PREFIX,
        ])
        .output()
    else {
        return Vec::new();
    };
    if !out.status.success() {
        return Vec::new();
    }
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter_map(|line| {
            let mut parts = line.splitn(4, '\t');
            let ref_name = parts.next()?.to_owned();
            let oid = parts.next()?.to_owned();
            let created_unix = parts.next()?.parse().unwrap_or(0);
            let label = parts.next().unwrap_or("checkpoint").to_owned();
            Some(GitCheckpoint {
                ref_name,
                oid,
                label,
                created_unix,
            })
        })
        .collect()
}

/// Applies the latest (or specified) checkpoint ref onto the working tree without deleting it.
pub fn restore_checkpoint(repo: &Path, ref_name: Option<&str>) -> Result<GitCheckpoint, String> {
    let checkpoints = list_checkpoints(repo);
    let chosen = match ref_name {
        Some(target) => checkpoints
            .into_iter()
            .find(|c| c.ref_name == target || c.oid.starts_with(target))
            .ok_or_else(|| format!("Checkpoint not found: {target}"))?,
        None => checkpoints
            .into_iter()
            .next()
            .ok_or_else(|| "No checkpoints saved for this repository.".to_owned())?,
    };
    let out = git_cmd(repo)
        .args(["stash", "apply", &chosen.oid])
        .output()
        .map_err(|e| format!("git stash apply failed: {e}"))?;
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr).trim().to_owned();
        if !stderr.is_empty() {
            return Err(stderr);
        }
    }
    Ok(chosen)
}

/// Loads commits ahead of upstream (or up to `limit` recent commits from `HEAD`).
pub fn load_rebase_plan(repo: &Path, limit: usize) -> Result<RebasePlan, String> {
    let limit = limit.clamp(1, 50);
    let upstream_range = "@{u}..HEAD";
    let (base, range) = if git_cmd(repo)
        .args(["rev-parse", "--verify", "@{u}"])
        .output()
        .is_ok_and(|o| o.status.success())
    {
        ("@{u}".to_owned(), upstream_range.to_owned())
    } else {
        (format!("HEAD~{limit}"), format!("HEAD~{limit}..HEAD"))
    };
    let out = git_cmd(repo)
        .args(["log", "--reverse", "--format=%H\t%h\t%s", &range])
        .output()
        .map_err(|e| format!("git log failed: {e}"))?;
    let stdout = String::from_utf8_lossy(&out.stdout);
    let commits: Vec<RebaseCommit> = stdout
        .lines()
        .filter_map(|line| {
            let mut parts = line.splitn(3, '\t');
            Some(RebaseCommit {
                oid: parts.next()?.to_owned(),
                short_oid: parts.next()?.to_owned(),
                subject: parts.next().unwrap_or_default().to_owned(),
                action: RebaseAction::Pick,
            })
        })
        .collect();
    if commits.is_empty() {
        return Err("No commits available to rebase.".to_owned());
    }
    Ok(RebasePlan {
        repo: repo.to_path_buf(),
        base,
        commits,
    })
}

/// Serializes a [`RebasePlan`] into `git-rebase-todo` format.
#[must_use]
pub fn format_rebase_todo(plan: &RebasePlan) -> String {
    let mut out = String::new();
    for commit in &plan.commits {
        out.push_str(&format!(
            "{} {} {}\n",
            commit.action.keyword(),
            commit.short_oid,
            commit.subject
        ));
    }
    out
}

/// Executes a non-interactive `git rebase -i` using `GIT_SEQUENCE_EDITOR`.
pub fn execute_rebase(plan: &RebasePlan) -> Result<String, String> {
    let todo = format_rebase_todo(plan);
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let temp_dir = std::env::temp_dir().join(format!("hex-rebase-{stamp}"));
    std::fs::create_dir_all(&temp_dir).map_err(|e| format!("Cannot create temp dir: {e}"))?;
    let todo_path = temp_dir.join("todo.txt");
    std::fs::write(&todo_path, todo).map_err(|e| format!("Cannot write rebase todo: {e}"))?;

    #[cfg(windows)]
    let editor_value = {
        let script = temp_dir.join("seq.cmd");
        std::fs::write(
            &script,
            format!("@echo off\r\ncopy /Y \"{}\" \"%~1\" >nul\r\n", todo_path.display()),
        )
        .map_err(|e| format!("Cannot write sequence editor script: {e}"))?;
        script.to_string_lossy().into_owned()
    };
    #[cfg(not(windows))]
    let editor_value = {
        let script = temp_dir.join("seq.sh");
        std::fs::write(
            &script,
            format!("#!/bin/sh\ncp '{}' \"$1\"\n", todo_path.display()),
        )
        .map_err(|e| format!("Cannot write sequence editor script: {e}"))?;
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o700));
        script.to_string_lossy().into_owned()
    };

    let out = git_cmd(&plan.repo)
        .env("GIT_SEQUENCE_EDITOR", &editor_value)
        .args(["rebase", "-i", &plan.base])
        .output()
        .map_err(|e| format!("git rebase failed to launch: {e}"))?;
    let _ = std::fs::remove_dir_all(&temp_dir);
    if !out.status.success() {
        return Err(String::from_utf8_lossy(&out.stderr).trim().to_owned());
    }
    Ok(format!("Rebased {} commit(s) onto {}.", plan.commits.len(), plan.base))
}

#[derive(Clone, Copy, Debug)]
enum RowHit {
    CycleAction(usize),
    MoveUp(usize),
    MoveDown(usize),
}

/// Floating interactive rebase planner card (`RebaseView`).
pub struct RebaseView {
    plan: RebasePlan,
    hits: RefCell<Vec<(Rect, RowHit)>>,
    run_btn: RefCell<Rect>,
    cancel_btn: RefCell<Rect>,
}

impl RebaseView {
    #[must_use]
    pub fn new(plan: RebasePlan) -> Self {
        Self {
            plan,
            hits: RefCell::new(Vec::new()),
            run_btn: RefCell::new(Rect::ZERO),
            cancel_btn: RefCell::new(Rect::ZERO),
        }
    }

    pub fn set_plan(&mut self, plan: RebasePlan) {
        self.plan = plan;
    }

    #[must_use]
    pub fn plan(&self) -> &RebasePlan {
        &self.plan
    }
}

impl Widget for RebaseView {
    fn measure(&self, _font: &Font, available: Vec2) -> Vec2 {
        Vec2::new(
            PLANNER_W.min(available.x.max(320.0)),
            PLANNER_H.min(available.y.max(220.0)),
        )
    }

    fn paint(&self, ctx: &mut Paint<'_>) {
        let bounds = ctx.bounds;
        let theme = ctx.theme;
        let font = ctx.font;
        let caption_px = theme.text_size(11.5, TextRole::Caption);
        let body_px = theme.text_size(12.0, TextRole::Body);

        ctx.canvas.rounded_rect(bounds, 8.0, theme.surface);
        ctx.canvas.stroke_rect(bounds, 8.0, 1.0, theme.border);
        draw_mid(
            ctx.canvas,
            font,
            &format!("INTERACTIVE REBASE \u{b7} onto {}", self.plan.base),
            bounds.x + 14.0,
            bounds.y + 18.0,
            caption_px,
            theme.muted,
        );
        ctx.canvas.line(
            vec2(bounds.x, bounds.y + 36.0),
            vec2(bounds.right(), bounds.y + 36.0),
            1.0,
            theme.border.with_alpha(0.6),
        );

        let mut hits = self.hits.borrow_mut();
        hits.clear();
        let body = Rect::new(
            bounds.x + 10.0,
            bounds.y + 42.0,
            (bounds.width - 20.0).max(0.0),
            (bounds.height - 92.0).max(0.0),
        );
        ctx.canvas.clipped(body, |c| {
            let mut y = body.y;
            for (idx, commit) in self.plan.commits.iter().enumerate() {
                if y + ROW_H > body.bottom() {
                    break;
                }
                let row = Rect::new(body.x, y, body.width, ROW_H - 2.0);
                c.rounded_rect(row, 4.0, theme.surface);
                // Action cycle pill
                let pill = Rect::new(row.x + 4.0, row.y + 3.0, 62.0, row.height - 6.0);
                c.rounded_rect(pill, 3.0, commit.action.tint().with_alpha(0.24));
                c.stroke_rect(pill, 3.0, 1.0, commit.action.tint());
                draw_mid(
                    c,
                    font,
                    commit.action.keyword(),
                    pill.x + 8.0,
                    pill.center().y,
                    caption_px,
                    commit.action.tint(),
                );
                hits.push((pill, RowHit::CycleAction(idx)));

                draw_mid(
                    c,
                    font,
                    &format!("{}  {}", commit.short_oid, commit.subject),
                    pill.right() + 10.0,
                    row.center().y,
                    body_px,
                    theme.text,
                );

                // Up / Down reorder controls
                let down_rect = Rect::new(row.right() - 26.0, row.y + 3.0, 22.0, row.height - 6.0);
                let up_rect = Rect::new(down_rect.x - 26.0, row.y + 3.0, 22.0, row.height - 6.0);
                c.rounded_rect(up_rect, 3.0, theme.surface);
                c.rounded_rect(down_rect, 3.0, theme.surface);
                draw_mid(c, font, "\u{2191}", up_rect.x + 7.0, up_rect.center().y, caption_px, theme.text);
                draw_mid(c, font, "\u{2193}", down_rect.x + 7.0, down_rect.center().y, caption_px, theme.text);
                hits.push((up_rect, RowHit::MoveUp(idx)));
                hits.push((down_rect, RowHit::MoveDown(idx)));

                y += ROW_H;
            }
        });

        let fy = bounds.bottom() - 40.0;
        let run = Rect::new(bounds.right() - 134.0, fy, 120.0, 28.0);
        let cancel = Rect::new(run.x - 86.0, fy, 78.0, 28.0);
        ctx.canvas.rounded_rect(run, 5.0, theme.accent);
        draw_mid(ctx.canvas, font, "Execute Rebase", run.x + 12.0, run.center().y, caption_px, Color::WHITE);
        ctx.canvas.rounded_rect(cancel, 5.0, theme.surface);
        ctx.canvas.stroke_rect(cancel, 5.0, 1.0, theme.border);
        draw_mid(ctx.canvas, font, "Cancel", cancel.x + 18.0, cancel.center().y, caption_px, theme.text);
        *self.run_btn.borrow_mut() = run;
        *self.cancel_btn.borrow_mut() = cancel;
    }

    fn event(&mut self, ctx: &mut EventCtx, event: &Event) {
        match event.event {
            InputEvent::Pointer(p) if p.button == MouseButton::Left && p.phase == Phase::Down => {
                let position = p.position;
                if self.run_btn.borrow().contains(position) {
                    ctx.emit(Action::Custom("rebase:execute".to_owned()));
                    ctx.consume();
                    return;
                }
                if self.cancel_btn.borrow().contains(position) {
                    ctx.emit(Action::Custom("rebase:cancel".to_owned()));
                    ctx.consume();
                    return;
                }
                let hit = self
                    .hits
                    .borrow()
                    .iter()
                    .find(|(r, _)| r.contains(position))
                    .map(|(_, h)| *h);
                if let Some(hit) = hit {
                    match hit {
                        RowHit::CycleAction(idx) => {
                            if let Some(c) = self.plan.commits.get_mut(idx) {
                                c.action = c.action.next();
                            }
                        }
                        RowHit::MoveUp(idx) if idx > 0 => {
                            self.plan.commits.swap(idx, idx - 1);
                        }
                        RowHit::MoveDown(idx) if idx + 1 < self.plan.commits.len() => {
                            self.plan.commits.swap(idx, idx + 1);
                        }
                        _ => {}
                    }
                    ctx.redraw();
                    ctx.consume();
                }
            }
            InputEvent::Key {
                key: Key::Escape,
                down: true,
                repeat: false,
            } => {
                ctx.emit(Action::Custom("rebase:cancel".to_owned()));
                ctx.consume();
            }
            _ => {}
        }
    }
}

fn draw_mid(canvas: &mut Canvas, font: &Font, text: &str, x: f32, cy: f32, px: f32, color: Color) {
    let layout = font.layout_shared(text, px, &TextOptions::default());
    canvas.draw_text(font, &layout, vec2(x, cy - layout.size.y * 0.5), px, 1.0, color);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn action_cycles_and_formats_todo() {
        assert_eq!(RebaseAction::Pick.next(), RebaseAction::Reword);
        assert_eq!(RebaseAction::Drop.next(), RebaseAction::Pick);
        let plan = RebasePlan {
            repo: PathBuf::new(),
            base: "origin/main".to_owned(),
            commits: vec![
                RebaseCommit {
                    oid: "aaaaaaa".to_owned(),
                    short_oid: "aaaaaaa".to_owned(),
                    subject: "first".to_owned(),
                    action: RebaseAction::Pick,
                },
                RebaseCommit {
                    oid: "bbbbbbb".to_owned(),
                    short_oid: "bbbbbbb".to_owned(),
                    subject: "second".to_owned(),
                    action: RebaseAction::Fixup,
                },
            ],
        };
        assert_eq!(format_rebase_todo(&plan), "pick aaaaaaa first\nfixup bbbbbbb second\n");
    }
}
