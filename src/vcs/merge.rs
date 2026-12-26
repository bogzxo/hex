//! Three-way merge engine, conflict-marker parser, unmerged index-stage parser, and encoding-safe
//! resolution model.
//!
//! Direct Rust port of C# `Hex.Core.Git.{GitConflicts, GitMerge, GitUnmerged}` and
//! `Hex.Core.Merge.{MergeModel, MergeBlock, MergeThreeWay, MergeSession}`.
//!
//! All functions in this module are pure in-memory transformations with no Git subprocess calls and
//! no filesystem writes. Saving a resolved file always emits an explicit [`MergeSaveRequest`] for
//! the host application to mediate.

use std::path::PathBuf;

use super::diff::diff_lines;

const MARKER_START: &str = "<<<<<<<";
const MARKER_BASE: &str = "|||||||";
const MARKER_MIDDLE: &str = "=======";
const MARKER_END: &str = ">>>>>>>";

/// Git operation left paused in the middle of conflict resolution.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum GitOperation {
    #[default]
    None,
    Merging,
    Rebasing,
    CherryPicking,
    Reverting,
}

impl GitOperation {
    #[must_use]
    pub const fn verb(self) -> Option<&'static str> {
        match self {
            Self::Merging => Some("merge"),
            Self::Rebasing => Some("rebase"),
            Self::CherryPicking => Some("cherry-pick"),
            Self::Reverting => Some("revert"),
            Self::None => None,
        }
    }

    #[must_use]
    pub const fn continue_label(self) -> &'static str {
        match self {
            Self::Merging => "Continue Merge",
            Self::Rebasing => "Continue Rebase",
            Self::CherryPicking => "Continue Cherry-Pick",
            Self::Reverting => "Continue Revert",
            Self::None => "",
        }
    }

    #[must_use]
    pub const fn abort_label(self) -> &'static str {
        match self {
            Self::Merging => "Abort Merge",
            Self::Rebasing => "Abort Rebase",
            Self::CherryPicking => "Abort Cherry-Pick",
            Self::Reverting => "Abort Revert",
            Self::None => "",
        }
    }

    /// What a repository in the middle of it is doing.
    #[must_use]
    pub const fn doing(self) -> &'static str {
        match self {
            Self::Merging => "merging",
            Self::Rebasing => "rebasing",
            Self::CherryPicking => "cherry-picking",
            Self::Reverting => "reverting",
            Self::None => "",
        }
    }

    /// What is lost with it, for the question before.
    #[must_use]
    pub const fn abort_warning(self) -> &'static str {
        match self {
            Self::Merging => "The files go back to how they were before the merge. Conflicts that you have resolved and what you have staged since then are lost.",
            Self::Rebasing => "The branch goes back to how it was before the rebase. Conflicts that you have resolved and every change to its files since then are lost.",
            Self::CherryPicking => "The files go back to how they were before the cherry-pick. Conflicts that you have resolved and what you have staged since then are lost.",
            Self::Reverting => "The files go back to how they were before the revert. Conflicts that you have resolved and what you have staged since then are lost.",
            Self::None => "",
        }
    }
}

/// Line-number bounds of one conflict marker block inside a text buffer (0-based line indices).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GitConflict {
    pub start: usize,
    /// Line index of `|||||||` when diff3 markers are present, otherwise `None`.
    pub base: Option<usize>,
    pub middle: usize,
    pub end: usize,
}

impl GitConflict {
    /// Exclusive end line index of the current (`<<<<<<<` .. base/middle) section.
    #[must_use]
    pub fn current_end(self) -> usize {
        self.base.unwrap_or(self.middle)
    }
}

/// Side choice for settling a single marker conflict block.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GitConflictPick {
    Current,
    Incoming,
    /// The current lines first.
    Both,
    BothIncomingFirst,
}

/// Finds all complete conflict-marker blocks in `lines`, ignoring stray partial markers.
#[must_use]
pub fn find_conflicts(lines: &[String]) -> Vec<GitConflict> {
    let mut found = Vec::new();
    let mut i = 0usize;
    while i < lines.len() {
        if !lines[i].starts_with(MARKER_START) {
            i += 1;
            continue;
        }
        let mut base_line = None;
        let mut middle = None;
        let mut end = None;
        for (j, line) in lines.iter().enumerate().skip(i + 1) {
            if line.starts_with(MARKER_START) {
                break;
            }
            if middle.is_none() && base_line.is_none() && line.starts_with(MARKER_BASE) {
                base_line = Some(j);
            } else if middle.is_none()
                && line.starts_with(MARKER_MIDDLE)
                && line.trim_end().len() == MARKER_MIDDLE.len()
            {
                middle = Some(j);
            } else if middle.is_some() && line.starts_with(MARKER_END) {
                end = Some(j);
                break;
            }
        }
        if let (Some(mid), Some(fin)) = (middle, end) {
            found.push(GitConflict {
                start: i,
                base: base_line,
                middle: mid,
                end: fin,
            });
            i = fin + 1;
        } else {
            i += 1;
        }
    }
    found
}

/// Replaces `conflict` inside `lines` with what was picked of it.
#[must_use]
pub fn settle_conflict(
    lines: &[String],
    conflict: GitConflict,
    pick: GitConflictPick,
) -> Vec<String> {
    let mut settled = Vec::with_capacity(lines.len());
    settled.extend(lines[..conflict.start].iter().cloned());
    let current = &lines[conflict.start + 1..conflict.current_end()];
    let incoming = &lines[conflict.middle + 1..conflict.end];
    match pick {
        GitConflictPick::Current => settled.extend_from_slice(current),
        GitConflictPick::Incoming => settled.extend_from_slice(incoming),
        GitConflictPick::Both => settled.extend(current.iter().chain(incoming).cloned()),
        GitConflictPick::BothIncomingFirst => settled.extend(incoming.iter().chain(current).cloned()),
    }
    settled.extend(lines[conflict.end + 1..].iter().cloned());
    settled
}

/// One Git index stage entry parsed from `git ls-files -u -z`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GitIndexStage {
    pub mode: String,
    pub object_id: String,
}

impl GitIndexStage {
    #[must_use]
    pub fn is_executable(&self) -> bool {
        self.mode == "100755"
    }

    #[must_use]
    pub fn is_unsupported_mode(&self) -> bool {
        self.mode != "100644" && self.mode != "100755"
    }
}

/// Base (stage 1), mine/ours (stage 2), and theirs/incoming (stage 3) entries for an unmerged path.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GitUnmergedFile {
    pub path: String,
    pub base: Option<GitIndexStage>,
    pub mine: Option<GitIndexStage>,
    pub theirs: Option<GitIndexStage>,
}

/// Parses NUL-terminated `git ls-files -u -z` output, optionally filtered to one repo-relative path.
#[must_use]
pub fn parse_unmerged_stages(output: &str, filter_path: Option<&str>) -> Vec<GitUnmergedFile> {
    let mut order: Vec<String> = Vec::new();
    let mut map: std::collections::HashMap<String, GitUnmergedFile> =
        std::collections::HashMap::new();

    for entry in output.split('\0') {
        if entry.is_empty() {
            continue;
        }
        let Some((meta, name)) = entry.split_once('\t') else {
            continue;
        };
        if let Some(target) = filter_path {
            if name != target {
                continue;
            }
        }
        let mut parts = meta.split(' ');
        let (Some(mode), Some(object_id), Some(stage_num)) =
            (parts.next(), parts.next(), parts.next())
        else {
            continue;
        };
        let file = map.entry(name.to_owned()).or_insert_with(|| {
            order.push(name.to_owned());
            GitUnmergedFile {
                path: name.to_owned(),
                base: None,
                mine: None,
                theirs: None,
            }
        });
        let stage = GitIndexStage {
            mode: mode.to_owned(),
            object_id: object_id.to_owned(),
        };
        match stage_num {
            "1" => file.base = Some(stage),
            "2" => file.mine = Some(stage),
            "3" => file.theirs = Some(stage),
            _ => {}
        }
    }

    order
        .into_iter()
        .filter_map(|key| map.remove(&key))
        .collect()
}

/// Resolution choice applied to a single merge conflict region.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum MergeChoice {
    #[default]
    Unresolved,
    Mine,
    Theirs,
    BothMineFirst,
    BothTheirsFirst,
    Custom,
}

/// Which side to keep for a binary or delete/modify conflict.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MergeSide {
    Mine,
    Theirs,
}

/// Detected line-ending convention preserved when saving merged results.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LineEnding {
    #[default]
    Lf,
    Crlf,
    Cr,
}

impl LineEnding {
    #[must_use]
    pub fn detect(text: &str) -> Self {
        let mut crlf = 0usize;
        let mut lf = 0usize;
        let mut cr = 0usize;
        let bytes = text.as_bytes();
        let mut i = 0usize;
        while i < bytes.len() {
            match bytes[i] {
                b'\r' if bytes.get(i + 1) == Some(&b'\n') => {
                    crlf += 1;
                    i += 2;
                }
                b'\r' => {
                    cr += 1;
                    i += 1;
                }
                b'\n' => {
                    lf += 1;
                    i += 1;
                }
                _ => i += 1,
            }
        }
        if crlf >= lf && crlf >= cr && crlf > 0 {
            Self::Crlf
        } else if cr > lf && cr > 0 {
            Self::Cr
        } else {
            Self::Lf
        }
    }

    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Lf => "\n",
            Self::Crlf => "\r\n",
            Self::Cr => "\r",
        }
    }
}

/// Text encoding detected from BOM/UTF-8 validation so merged files round-trip cleanly.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TextEncoding {
    #[default]
    Utf8,
    Utf8Bom,
    Utf16Le,
    Utf16Be,
}

impl TextEncoding {
    /// Decodes bytes to text if they represent valid UTF-8 or BOM-marked UTF-16. Returns `None` for binary data.
    #[must_use]
    pub fn decode(bytes: &[u8]) -> Option<(String, Self)> {
        if bytes.starts_with(&[0xEF, 0xBB, 0xBF]) {
            let text = std::str::from_utf8(&bytes[3..]).ok()?;
            return Some((text.to_owned(), Self::Utf8Bom));
        }
        if bytes.starts_with(&[0xFF, 0xFE]) && (bytes.len() - 2) % 2 == 0 {
            let units: Vec<u16> = bytes[2..]
                .chunks_exact(2)
                .map(|c| u16::from_le_bytes([c[0], c[1]]))
                .collect();
            let text = String::from_utf16(&units).ok()?;
            return Some((text, Self::Utf16Le));
        }
        if bytes.starts_with(&[0xFE, 0xFF]) && (bytes.len() - 2) % 2 == 0 {
            let units: Vec<u16> = bytes[2..]
                .chunks_exact(2)
                .map(|c| u16::from_be_bytes([c[0], c[1]]))
                .collect();
            let text = String::from_utf16(&units).ok()?;
            return Some((text, Self::Utf16Be));
        }
        if bytes.contains(&0) {
            return None;
        }
        let text = std::str::from_utf8(bytes).ok()?;
        Some((text.to_owned(), Self::Utf8))
    }

    /// Encodes `text` back to bytes using this encoding and BOM.
    #[must_use]
    pub fn encode(self, text: &str) -> Vec<u8> {
        match self {
            Self::Utf8 => text.as_bytes().to_vec(),
            Self::Utf8Bom => {
                let mut out = Vec::with_capacity(3 + text.len());
                out.extend_from_slice(&[0xEF, 0xBB, 0xBF]);
                out.extend_from_slice(text.as_bytes());
                out
            }
            Self::Utf16Le => {
                let mut out = Vec::with_capacity(2 + text.len() * 2);
                out.extend_from_slice(&[0xFF, 0xFE]);
                for unit in text.encode_utf16() {
                    out.extend_from_slice(&unit.to_le_bytes());
                }
                out
            }
            Self::Utf16Be => {
                let mut out = Vec::with_capacity(2 + text.len() * 2);
                out.extend_from_slice(&[0xFE, 0xFF]);
                for unit in text.encode_utf16() {
                    out.extend_from_slice(&unit.to_be_bytes());
                }
                out
            }
        }
    }

    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Utf8 => "UTF-8",
            Self::Utf8Bom => "UTF-8 BOM",
            Self::Utf16Le => "UTF-16 LE",
            Self::Utf16Be => "UTF-16 BE",
        }
    }
}

/// One clean or conflicting stretch in a three-way merge.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MergeRegion {
    Clean {
        lines: Vec<String>,
        base_lines: Option<Vec<String>>,
    },
    Conflict {
        base_lines: Option<Vec<String>>,
        mine_lines: Vec<String>,
        theirs_lines: Vec<String>,
        marked_lines: Vec<String>,
        choice: MergeChoice,
        custom_lines: Option<Vec<String>>,
    },
}

impl MergeRegion {
    #[must_use]
    pub fn is_conflict(&self) -> bool {
        matches!(self, Self::Conflict { .. })
    }

    #[must_use]
    pub fn output_lines(&self) -> Vec<String> {
        match self {
            Self::Clean { lines, .. } => lines.clone(),
            Self::Conflict {
                mine_lines,
                theirs_lines,
                marked_lines,
                choice,
                custom_lines,
                ..
            } => match choice {
                MergeChoice::Unresolved => marked_lines.clone(),
                MergeChoice::Mine => mine_lines.clone(),
                MergeChoice::Theirs => theirs_lines.clone(),
                MergeChoice::BothMineFirst => {
                    let mut out = mine_lines.clone();
                    out.extend(theirs_lines.iter().cloned());
                    out
                }
                MergeChoice::BothTheirsFirst => {
                    let mut out = theirs_lines.clone();
                    out.extend(mine_lines.iter().cloned());
                    out
                }
                MergeChoice::Custom => custom_lines.clone().unwrap_or_default(),
            },
        }
    }
}

/// Editable block inside the Result buffer (mirrors C# `Hex.Core.Merge.MergeBlock`).
///
/// An unresolved conflict holds its base text (or empty string), never raw `<<<<<<<` markers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MergeBlock {
    pub region: MergeRegion,
    pub text: String,
    pub resolved: bool,
}

impl MergeBlock {
    #[must_use]
    pub fn is_conflict(&self) -> bool {
        self.region.is_conflict()
    }

    #[must_use]
    pub fn join_lines(lines: &[String]) -> String {
        if lines.is_empty() {
            String::new()
        } else {
            let mut out = lines.join("\n");
            out.push('\n');
            out
        }
    }

    #[must_use]
    pub fn initial_text(region: &MergeRegion) -> String {
        match region {
            MergeRegion::Clean { lines, .. } => Self::join_lines(lines),
            MergeRegion::Conflict { base_lines, .. } => {
                Self::join_lines(base_lines.as_deref().unwrap_or(&[]))
            }
        }
    }

    #[must_use]
    pub fn from_model(model: &MergeModel) -> Vec<Self> {
        model
            .regions
            .iter()
            .cloned()
            .map(|region| {
                let resolved = !region.is_conflict();
                let text = Self::initial_text(&region);
                Self {
                    region,
                    text,
                    resolved,
                }
            })
            .collect()
    }

    #[must_use]
    pub fn join_all(blocks: &[Self]) -> String {
        let mut out = String::new();
        for block in blocks {
            out.push_str(&block.text);
        }
        out
    }

    /// Resolves this block with `choice` (`Unresolved` resets to base text).
    #[must_use]
    pub fn with_choice(&self, choice: MergeChoice) -> Self {
        let MergeRegion::Conflict {
            base_lines,
            mine_lines,
            theirs_lines,
            ..
        } = &self.region
        else {
            return self.clone();
        };
        let next_text = match choice {
            MergeChoice::Mine => Self::join_lines(mine_lines),
            MergeChoice::Theirs => Self::join_lines(theirs_lines),
            MergeChoice::BothMineFirst => {
                let mut both = mine_lines.clone();
                both.extend(theirs_lines.iter().cloned());
                Self::join_lines(&both)
            }
            MergeChoice::BothTheirsFirst => {
                let mut both = theirs_lines.clone();
                both.extend(mine_lines.iter().cloned());
                Self::join_lines(&both)
            }
            MergeChoice::Custom => self.text.clone(),
            MergeChoice::Unresolved => Self::join_lines(base_lines.as_deref().unwrap_or(&[])),
        };
        let mut next_region = self.region.clone();
        if let MergeRegion::Conflict {
            choice: region_choice,
            custom_lines,
            ..
        } = &mut next_region
        {
            *region_choice = choice;
            *custom_lines = if choice == MergeChoice::Custom {
                Some(split_normalized_lines(&next_text))
            } else {
                None
            };
        }
        Self {
            region: next_region,
            text: next_text,
            resolved: choice != MergeChoice::Unresolved,
        }
    }

    /// Applies an edit `[start..end)` -> `inserted` (UTF-8 char-safe byte offsets) across `blocks`. The blocks it
    /// changed come back as they were.
    pub fn apply_edit(
        blocks: &mut [Self],
        start: usize,
        end: usize,
        inserted: &str,
        selected: &mut usize,
    ) -> Vec<(usize, Self)> {
        let mut were = Vec::new();
        let mut offset = 0usize;
        let mut placed = false;
        let total_blocks = blocks.len();
        for i in 0..total_blocks {
            let len = blocks[i].text.len();
            let after = offset + len;
            let at_empty_conflict =
                blocks[i].is_conflict() && len == 0 && start == offset && start == end;
            let empty_selected = i == *selected && at_empty_conflict;
            let unselected_empty = !blocks[i].resolved
                && at_empty_conflict
                && !has_empty_selected_at_same_offset(blocks, i, *selected);
            let owner = !placed
                && (start < after || i + 1 == total_blocks || empty_selected || unselected_empty);
            let from = clamp_char_boundary(&blocks[i].text, start.saturating_sub(offset));
            let to = clamp_char_boundary(&blocks[i].text, end.saturating_sub(offset));
            if owner || from < to {
                let mut edited = String::with_capacity(
                    len - (to - from) + if owner { inserted.len() } else { 0 },
                );
                edited.push_str(&blocks[i].text[..from]);
                if owner {
                    edited.push_str(inserted);
                }
                edited.push_str(&blocks[i].text[to..]);
                if edited != blocks[i].text {
                    were.push((i, blocks[i].clone()));
                }
                if blocks[i].is_conflict() && edited != blocks[i].text {
                    blocks[i].resolved = true;
                    if let MergeRegion::Conflict {
                        choice,
                        custom_lines,
                        ..
                    } = &mut blocks[i].region
                    {
                        *choice = MergeChoice::Custom;
                        *custom_lines = Some(split_normalized_lines(&edited));
                    }
                }
                blocks[i].text = edited;
                if blocks[i].is_conflict() {
                    *selected = i;
                }
                placed |= owner;
            }
            offset = after;
        }
        were
    }
}

/// Raw binary sides preserved when text decoding fails or one side deleted the file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MergeBinarySides {
    pub base: Vec<u8>,
    pub mine: Vec<u8>,
    pub theirs: Vec<u8>,
}

/// Shared three-way merge model preserving encoding, line endings, and final newline.
#[derive(Clone, Debug)]
pub struct MergeModel {
    pub regions: Vec<MergeRegion>,
    pub line_ending: LineEnding,
    pub has_final_newline: bool,
    pub encoding: TextEncoding,
    pub binary_sides: Option<MergeBinarySides>,
    pub base_text: Option<String>,
    pub mine_text: Option<String>,
    pub theirs_text: Option<String>,
    original_text: Option<String>,
}

impl MergeModel {
    /// Builds a merge model directly from a file containing conflict markers.
    #[must_use]
    pub fn from_markers(text: &str, encoding: TextEncoding) -> Self {
        let line_ending = LineEnding::detect(text);
        let has_final_newline = text.ends_with('\n') || text.ends_with('\r');
        let normalized = normalize_line_endings(text);
        let regions = regions_from_markers(&normalized);
        Self {
            regions,
            line_ending,
            has_final_newline,
            encoding,
            binary_sides: None,
            base_text: None,
            mine_text: None,
            theirs_text: None,
            original_text: Some(text.to_owned()),
        }
    }

    /// Builds a diff3 three-way merge model from raw base, mine, and theirs byte slices.
    #[must_use]
    pub fn from_three_bytes(
        base: &[u8],
        mine: &[u8],
        theirs: &[u8],
        mine_label: &str,
        base_label: &str,
        theirs_label: &str,
    ) -> Self {
        let (Some((base_s, _)), Some((mine_s, enc)), Some((theirs_s, _))) = (
            TextEncoding::decode(base),
            TextEncoding::decode(mine),
            TextEncoding::decode(theirs),
        ) else {
            return Self::binary(base.to_vec(), mine.to_vec(), theirs.to_vec());
        };
        let line_ending = LineEnding::detect(&mine_s);
        let has_final_newline = mine_s.ends_with('\n') || mine_s.ends_with('\r');
        let base_lines = split_normalized_lines(&normalize_line_endings(&base_s));
        let mine_lines = split_normalized_lines(&normalize_line_endings(&mine_s));
        let theirs_lines = split_normalized_lines(&normalize_line_endings(&theirs_s));
        let regions = merge_three_way(
            &base_lines,
            &mine_lines,
            &theirs_lines,
            mine_label,
            base_label,
            theirs_label,
        );
        Self {
            regions,
            line_ending,
            has_final_newline,
            encoding: enc,
            binary_sides: None,
            base_text: Some(base_s),
            mine_text: Some(mine_s.clone()),
            theirs_text: Some(theirs_s),
            original_text: Some(mine_s),
        }
    }

    /// Builds a two-way merge model when no common ancestor exists.
    #[must_use]
    pub fn from_two_bytes(mine: &[u8], theirs: &[u8]) -> Self {
        let (Some((mine_s, enc)), Some((theirs_s, _))) =
            (TextEncoding::decode(mine), TextEncoding::decode(theirs))
        else {
            return Self::binary(Vec::new(), mine.to_vec(), theirs.to_vec());
        };
        let line_ending = LineEnding::detect(&mine_s);
        let has_final_newline = mine_s.ends_with('\n') || mine_s.ends_with('\r');
        let mine_norm = normalize_line_endings(&mine_s);
        let theirs_norm = normalize_line_endings(&theirs_s);
        let ours = split_normalized_lines(&mine_norm);
        let other = split_normalized_lines(&theirs_norm);
        let ours_ref: Vec<&str> = ours.iter().map(String::as_str).collect();
        let other_ref: Vec<&str> = other.iter().map(String::as_str).collect();

        let mut regions = Vec::new();
        let mut at = 0usize;
        for hunk in diff_lines(&ours_ref, &other_ref) {
            if at < hunk.old_start {
                regions.push(MergeRegion::Clean {
                    lines: ours[at..hunk.old_start].to_vec(),
                    base_lines: None,
                });
            }
            let mine_slice = ours[hunk.old_start..hunk.old_start + hunk.old_count].to_vec();
            let theirs_slice = other[hunk.new_start..hunk.new_start + hunk.new_count].to_vec();
            let mut marked = Vec::with_capacity(mine_slice.len() + theirs_slice.len() + 3);
            marked.push("<<<<<<< Current".to_owned());
            marked.extend(mine_slice.iter().cloned());
            marked.push("=======".to_owned());
            marked.extend(theirs_slice.iter().cloned());
            marked.push(">>>>>>> Incoming".to_owned());
            regions.push(MergeRegion::Conflict {
                base_lines: None,
                mine_lines: mine_slice,
                theirs_lines: theirs_slice,
                marked_lines: marked,
                choice: MergeChoice::Unresolved,
                custom_lines: None,
            });
            at = hunk.old_start + hunk.old_count;
        }
        if at < ours.len() || regions.is_empty() {
            regions.push(MergeRegion::Clean {
                lines: ours[at..].to_vec(),
                base_lines: None,
            });
        }
        Self {
            regions,
            line_ending,
            has_final_newline,
            encoding: enc,
            binary_sides: None,
            base_text: None,
            mine_text: Some(mine_s.clone()),
            theirs_text: Some(theirs_s),
            original_text: Some(mine_s),
        }
    }

    /// Creates a binary/delete-modify conflict model requiring explicit side selection.
    #[must_use]
    pub fn binary(base: Vec<u8>, mine: Vec<u8>, theirs: Vec<u8>) -> Self {
        Self {
            regions: Vec::new(),
            line_ending: LineEnding::Lf,
            has_final_newline: false,
            encoding: TextEncoding::Utf8,
            binary_sides: Some(MergeBinarySides { base, mine, theirs }),
            base_text: None,
            mine_text: None,
            theirs_text: None,
            original_text: None,
        }
    }

    #[must_use]
    pub fn is_binary(&self) -> bool {
        self.binary_sides.is_some()
    }

    #[must_use]
    pub fn conflict_count(&self) -> usize {
        self.regions.iter().filter(|r| r.is_conflict()).count()
    }

    #[must_use]
    pub fn unresolved_count(&self) -> usize {
        self.regions
            .iter()
            .filter(|r| {
                matches!(
                    r,
                    MergeRegion::Conflict {
                        choice: MergeChoice::Unresolved,
                        ..
                    }
                )
            })
            .count()
    }

    /// Encodes `edited` preserving this file's encoding, BOM, line endings, and final newline.
    #[must_use]
    pub fn encode_result(&self, edited: &str) -> (String, Vec<u8>) {
        let mut text = normalize_line_endings(edited);
        if !text.is_empty() {
            let ends_nl = text.ends_with('\n');
            if self.has_final_newline && !ends_nl {
                text.push('\n');
            } else if !self.has_final_newline && ends_nl {
                text.pop();
            }
        }
        let with_endings = if self
            .original_text
            .as_deref()
            .is_some_and(|orig| orig.contains("\r\n"))
            && self.line_ending == LineEnding::Crlf
        {
            text.replace('\n', "\r\n")
        } else {
            text.replace('\n', self.line_ending.as_str())
        };
        let bytes = self.encoding.encode(&with_endings);
        (with_endings, bytes)
    }
}

/// Complete merge conflict session handed to [`crate::vcs::MergeConflictView`].
#[derive(Clone, Debug)]
pub struct MergeSessionData {
    pub repo: Option<PathBuf>,
    pub path: PathBuf,
    pub title: String,
    pub mine_label: String,
    pub theirs_label: String,
    pub base_label: String,
    pub model: MergeModel,
    pub stages: Option<GitUnmergedFile>,
    pub mine_deleted: bool,
    pub theirs_deleted: bool,
    /// Working-tree file fingerprint captured when the session was opened. A save is refused when
    /// the file on disk no longer matches it.
    pub disk: DiskStamp,
}

/// Explicit user-mediated save request emitted by [`crate::vcs::MergeConflictView`].
///
/// The merge editor never writes directly to disk or runs `git add`. The host first asks the Git
/// worker to verify `expected_stages` (index) and `expected_disk` (working-tree file), writes
/// `bytes` only after a clean verification, and then optionally asks the worker to stage the result.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MergeSaveRequest {
    pub repo: Option<PathBuf>,
    pub path: PathBuf,
    pub text: String,
    pub bytes: Vec<u8>,
    pub encoding: TextEncoding,
    pub line_ending: LineEnding,
    pub delete_file: bool,
    pub stage_after: bool,
    pub expected_stages: Option<GitUnmergedFile>,
    pub expected_disk: DiskStamp,
    pub unresolved_count: usize,
}

/// Largest file whose content is hashed for [`DiskStamp`]; bigger files compare by size and mtime.
const HASH_LIMIT: u64 = 64 * 1024 * 1024;

/// What a working-tree path currently is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum DiskKind {
    #[default]
    Missing,
    File,
    Symlink,
    Directory,
    Other,
}

impl DiskKind {
    /// Phrase usable after "is" / "was" in user-facing messages.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Missing => "missing",
            Self::File => "a regular file",
            Self::Symlink => "a symbolic link",
            Self::Directory => "a folder",
            Self::Other => "a special file",
        }
    }
}

/// Fingerprint of a working-tree file used to detect external edits between opening a merge
/// session and saving or staging its result.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DiskStamp {
    pub kind: DiskKind,
    pub len: u64,
    pub modified: Option<std::time::SystemTime>,
    /// FNV-1a 64-bit hash of the content (regular files up to 64 MiB).
    pub hash: Option<u64>,
}

impl DiskStamp {
    /// Stamp of a path that does not exist.
    pub const MISSING: Self = Self {
        kind: DiskKind::Missing,
        len: 0,
        modified: None,
        hash: None,
    };

    /// FNV-1a 64-bit content hash (change detection only, not a security boundary).
    #[must_use]
    pub fn content_hash(bytes: &[u8]) -> u64 {
        let mut hash = 0xcbf2_9ce4_8422_2325_u64;
        for byte in bytes {
            hash ^= u64::from(*byte);
            hash = hash.wrapping_mul(0x0100_0000_01b3);
        }
        hash
    }

    /// Reads the current fingerprint of `path` without following symbolic links.
    ///
    /// A missing path is `Ok(Self::MISSING)`; any other I/O failure is an error.
    pub fn capture(path: &std::path::Path) -> Result<Self, String> {
        let meta = match std::fs::symlink_metadata(path) {
            Ok(meta) => meta,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(Self::MISSING),
            Err(err) => return Err(format!("{}: {err}", path.display())),
        };
        let file_type = meta.file_type();
        let kind = if file_type.is_symlink() {
            DiskKind::Symlink
        } else if file_type.is_dir() {
            DiskKind::Directory
        } else if file_type.is_file() {
            DiskKind::File
        } else {
            DiskKind::Other
        };
        let mut stamp = Self {
            kind,
            len: meta.len(),
            modified: meta.modified().ok(),
            hash: None,
        };
        if kind == DiskKind::File && stamp.len <= HASH_LIMIT {
            let bytes = std::fs::read(path).map_err(|err| format!("{}: {err}", path.display()))?;
            // Re-stat after reading so length and hash describe the same bytes.
            stamp.len = bytes.len() as u64;
            stamp.hash = Some(Self::content_hash(&bytes));
        }
        Ok(stamp)
    }

    /// Whether `other` describes the same file state: same kind and size, and the same content
    /// hash when both are known (otherwise the same modification time).
    #[must_use]
    pub fn matches(&self, other: &Self) -> bool {
        if self.kind != other.kind || self.len != other.len {
            return false;
        }
        match (self.hash, other.hash) {
            (Some(a), Some(b)) => a == b,
            _ => self.modified == other.modified,
        }
    }

    /// Short reason why `self` (current) no longer matches `expected`.
    #[must_use]
    pub fn difference_from(&self, expected: &Self) -> String {
        if self.kind != expected.kind {
            return format!("it is now {} (was {})", self.kind.label(), expected.kind.label());
        }
        if self.len != expected.len {
            return format!("its size changed from {} to {} bytes", expected.len, self.len);
        }
        "its content changed".to_owned()
    }
}

/// Why a merge save or stage was refused before touching the working tree or the index.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MergeRefusalKind {
    /// The path is not inside the repository, or differs from the path the session was opened for.
    WrongPath,
    /// The unmerged index stages differ from those the session was built from.
    IndexChanged,
    /// The file is no longer unmerged in the index (resolved, staged, or the operation ended).
    IndexResolved,
    /// The working-tree file changed (or became a link/folder) since the session was opened.
    DiskChanged,
    /// The working-tree file could not be read.
    DiskUnreadable,
    /// Git is disabled, missing, or reported an error.
    Git,
}

/// Completed merge verification or staging work, delivered to the host regardless of how many
/// other Git requests were issued in the meantime (results are matched by `ticket`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MergeWorkResult {
    /// Index stages and working-tree file were checked; `Ok` carries the current disk stamp.
    SaveVerified {
        repo: PathBuf,
        path: PathBuf,
        ticket: u64,
        result: Result<DiskStamp, MergeRefusal>,
    },
    /// The resolved file was (or was refused to be) staged.
    Staged {
        repo: PathBuf,
        path: PathBuf,
        ticket: u64,
        result: Result<(), MergeRefusal>,
    },
}

/// Actionable refusal returned by the Git worker for a merge save or stage request.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MergeRefusal {
    pub kind: MergeRefusalKind,
    pub message: String,
}

impl MergeRefusal {
    #[must_use]
    pub fn new(kind: MergeRefusalKind, message: impl Into<String>) -> Self {
        Self {
            kind,
            message: message.into(),
        }
    }
}

/// Pure diff3 three-way merge producing clean and minimal-conflict regions (port of `MergeThreeWay`).
#[must_use]
pub fn merge_three_way(
    basis: &[String],
    mine: &[String],
    theirs: &[String],
    mine_label: &str,
    base_label: &str,
    theirs_label: &str,
) -> Vec<MergeRegion> {
    let base_ref: Vec<&str> = basis.iter().map(String::as_str).collect();
    let mine_ref: Vec<&str> = mine.iter().map(String::as_str).collect();
    let theirs_ref: Vec<&str> = theirs.iter().map(String::as_str).collect();

    let ours = diff_lines(&base_ref, &mine_ref);
    let others = diff_lines(&base_ref, &theirs_ref);
    let mut regions = Vec::new();
    let (mut at, mut mine_at, mut theirs_at) = (0usize, 0usize, 0usize);

    while mine_at < ours.len() || theirs_at < others.len() {
        let start = if mine_at < ours.len()
            && (theirs_at >= others.len() || ours[mine_at].old_start <= others[theirs_at].old_start)
        {
            ours[mine_at].old_start
        } else {
            others[theirs_at].old_start
        };
        let mut end = start;
        let mine_from = mine_at;
        let theirs_from = theirs_at;

        let mut grew = true;
        while grew {
            grew = false;
            while mine_at < ours.len() && ours[mine_at].old_start <= end {
                end = end.max(ours[mine_at].old_start + ours[mine_at].old_count);
                mine_at += 1;
                grew = true;
            }
            while theirs_at < others.len() && others[theirs_at].old_start <= end {
                end = end.max(others[theirs_at].old_start + others[theirs_at].old_count);
                theirs_at += 1;
                grew = true;
            }
        }

        if at < start {
            regions.push(MergeRegion::Clean {
                lines: basis[at..start].to_vec(),
                base_lines: None,
            });
        }
        at = end;

        let original = basis[start..end].to_vec();
        let local = rebuild_side(basis, mine, &ours[mine_from..mine_at], start, end);
        let remote = rebuild_side(basis, theirs, &others[theirs_from..theirs_at], start, end);

        if local == remote {
            regions.push(MergeRegion::Clean {
                lines: local,
                base_lines: Some(original),
            });
        } else if local == original {
            regions.push(MergeRegion::Clean {
                lines: remote,
                base_lines: Some(original),
            });
        } else if remote == original {
            regions.push(MergeRegion::Clean {
                lines: local,
                base_lines: Some(original),
            });
        } else {
            add_zealous_conflict(
                &mut regions,
                original,
                local,
                remote,
                mine_label,
                base_label,
                theirs_label,
            );
        }
    }

    if at < basis.len() {
        regions.push(MergeRegion::Clean {
            lines: basis[at..].to_vec(),
            base_lines: None,
        });
    }
    join_clean_regions(regions)
}

fn add_zealous_conflict(
    regions: &mut Vec<MergeRegion>,
    original: Vec<String>,
    local: Vec<String>,
    remote: Vec<String>,
    mine_label: &str,
    base_label: &str,
    theirs_label: &str,
) {
    let most = local.len().min(remote.len());
    let mut head = 0usize;
    while head < most && local[head] == remote[head] {
        head += 1;
    }
    let mut tail = 0usize;
    while tail < most - head && local[local.len() - 1 - tail] == remote[remote.len() - 1 - tail] {
        tail += 1;
    }
    if head > 0 {
        regions.push(MergeRegion::Clean {
            lines: local[..head].to_vec(),
            base_lines: None,
        });
    }
    let mine_lines = local[head..local.len() - tail].to_vec();
    let theirs_lines = remote[head..remote.len() - tail].to_vec();
    let mut marked = Vec::with_capacity(mine_lines.len() + original.len() + theirs_lines.len() + 4);
    marked.push(format!("{MARKER_START} {mine_label}"));
    marked.extend(mine_lines.iter().cloned());
    marked.push(format!("{MARKER_BASE} {base_label}"));
    marked.extend(original.iter().cloned());
    marked.push(MARKER_MIDDLE.to_owned());
    marked.extend(theirs_lines.iter().cloned());
    marked.push(format!("{MARKER_END} {theirs_label}"));
    regions.push(MergeRegion::Conflict {
        base_lines: Some(original),
        mine_lines,
        theirs_lines,
        marked_lines: marked,
        choice: MergeChoice::Unresolved,
        custom_lines: None,
    });
    if tail > 0 {
        regions.push(MergeRegion::Clean {
            lines: local[local.len() - tail..].to_vec(),
            base_lines: None,
        });
    }
}

fn rebuild_side(
    basis: &[String],
    side: &[String],
    hunks: &[super::diff::DiffHunk],
    start: usize,
    end: usize,
) -> Vec<String> {
    let mut out = Vec::new();
    let mut at = start;
    for hunk in hunks {
        if at < hunk.old_start {
            out.extend(basis[at..hunk.old_start].iter().cloned());
        }
        out.extend(
            side[hunk.new_start..hunk.new_start + hunk.new_count]
                .iter()
                .cloned(),
        );
        at = hunk.old_start + hunk.old_count;
    }
    if at < end {
        out.extend(basis[at..end].iter().cloned());
    }
    out
}

fn join_clean_regions(regions: Vec<MergeRegion>) -> Vec<MergeRegion> {
    let mut out: Vec<MergeRegion> = Vec::new();
    for region in regions {
        if let MergeRegion::Clean {
            lines,
            base_lines: None,
        } = &region
        {
            if lines.is_empty() {
                continue;
            }
            if let Some(MergeRegion::Clean {
                lines: prev,
                base_lines: None,
            }) = out.last_mut()
            {
                prev.extend(lines.iter().cloned());
                continue;
            }
        }
        out.push(region);
    }
    if out.is_empty() {
        out.push(MergeRegion::Clean {
            lines: Vec::new(),
            base_lines: None,
        });
    }
    out
}

fn regions_from_markers(normalized: &str) -> Vec<MergeRegion> {
    let lines = split_normalized_lines(normalized);
    let mut regions = Vec::new();
    let mut start = 0usize;
    for conflict in find_conflicts(&lines) {
        if start < conflict.start {
            regions.push(MergeRegion::Clean {
                lines: lines[start..conflict.start].to_vec(),
                base_lines: None,
            });
        }
        let base_lines = conflict
            .base
            .map(|b| lines[b + 1..conflict.middle].to_vec());
        let mine_lines = lines[conflict.start + 1..conflict.current_end()].to_vec();
        let theirs_lines = lines[conflict.middle + 1..conflict.end].to_vec();
        let marked_lines = lines[conflict.start..=conflict.end].to_vec();
        regions.push(MergeRegion::Conflict {
            base_lines,
            mine_lines,
            theirs_lines,
            marked_lines,
            choice: MergeChoice::Unresolved,
            custom_lines: None,
        });
        start = conflict.end + 1;
    }
    if start < lines.len() || regions.is_empty() {
        regions.push(MergeRegion::Clean {
            lines: lines[start..].to_vec(),
            base_lines: None,
        });
    }
    regions
}

fn has_empty_selected_at_same_offset(
    blocks: &[MergeBlock],
    from_index: usize,
    selected: usize,
) -> bool {
    if selected <= from_index || selected >= blocks.len() {
        return false;
    }
    if !blocks[selected].is_conflict() || !blocks[selected].text.is_empty() {
        return false;
    }
    blocks[from_index + 1..selected]
        .iter()
        .all(|b| b.text.is_empty())
}

fn clamp_char_boundary(s: &str, idx: usize) -> usize {
    let mut clamped = idx.min(s.len());
    while clamped > 0 && !s.is_char_boundary(clamped) {
        clamped -= 1;
    }
    clamped
}

pub(crate) fn normalize_line_endings(text: &str) -> String {
    text.replace("\r\n", "\n").replace('\r', "\n")
}

pub(crate) fn split_normalized_lines(normalized: &str) -> Vec<String> {
    if normalized.is_empty() {
        return Vec::new();
    }
    let trimmed = normalized.strip_suffix('\n').unwrap_or(normalized);
    if trimmed.is_empty() {
        return vec![String::new()];
    }
    trimmed.split('\n').map(str::to_owned).collect()
}
