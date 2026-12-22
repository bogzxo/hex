//! Git DAG commit graph parser and deterministic lane assignment engine.
//!
//! Direct Rust port of C# `Hex.Core.Git.GitGraphLayout` for rendering linear histories,
//! branches, merges, and octopus merges with Bezier lane curves.

use std::collections::BTreeSet;

/// Format string passed to `git log --decorate=short`.
pub const GIT_GRAPH_LOG_FORMAT: &str = "%H%x00%h%x00%P%x00%an%x00%aI%x00%D%x00%s";

/// Single commit node inside a Git DAG graph.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GitGraphCommit {
    pub hash: String,
    pub short_hash: String,
    pub parents: Vec<String>,
    pub author: String,
    pub date_raw: String,
    pub timestamp_secs: i64,
    pub subject: String,
    pub refs: Vec<String>,
    pub is_head: bool,
}

/// Directed edge from a commit row down to a parent lane below it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GitGraphEdge {
    pub from_lane: usize,
    pub to_lane: usize,
    pub color_index: usize,
    /// True for secondary/octopus parent edges (`parent_index >= 1`).
    pub is_merge: bool,
}

/// Laid-out row in the Git commit graph with lane coordinates and connecting edges.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GitGraphRow {
    pub commit: GitGraphCommit,
    pub lane: usize,
    pub color_index: usize,
    pub active_lanes: Vec<usize>,
    /// Active lanes passing straight through this row without originating at `commit`.
    pub pass_through_lanes: Vec<(usize, usize)>,
    pub outgoing_edges: Vec<GitGraphEdge>,
}

/// Parses `git log --format=... --decorate=short` output into commit nodes.
#[must_use]
pub fn parse_graph_log(raw_output: &str) -> Vec<GitGraphCommit> {
    let mut commits = Vec::new();
    for raw_line in raw_output.split('\n') {
        let line = raw_line.strip_suffix('\r').unwrap_or(raw_line);
        if line.trim().is_empty() {
            continue;
        }
        if let Some(commit) = parse_log_line(line) {
            commits.push(commit);
        }
    }
    commits
}

/// Assigns compact horizontal lanes and deterministic color indices to commits ordered newest-first.
#[must_use]
pub fn build_graph_layout(commits: Vec<GitGraphCommit>) -> Vec<GitGraphRow> {
    if commits.is_empty() {
        return Vec::new();
    }
    let mut rows = Vec::with_capacity(commits.len());
    let mut active_slots: Vec<Option<String>> = Vec::new();
    let mut slot_colors: Vec<usize> = Vec::new();
    let mut next_color = 0usize;

    for commit in commits {
        let (lane, color) = match find_slot(&active_slots, &commit.hash) {
            Some(existing) => (existing, slot_colors[existing]),
            None => {
                let (slot, col) = allocate_free_slot(&mut active_slots, &mut slot_colors, &mut next_color);
                active_slots[slot] = Some(commit.hash.clone());
                (slot, col)
            }
        };

        let mut pass_through_lanes = Vec::new();
        let mut active_set = BTreeSet::new();
        active_set.insert(lane);
        for (s, slot) in active_slots.iter().enumerate() {
            if s != lane && slot.is_some() {
                pass_through_lanes.push((s, slot_colors[s]));
                active_set.insert(s);
            }
        }

        // Consume this commit from its lane; parents will re-occupy or branch from it.
        active_slots[lane] = None;

        let mut outgoing_edges = Vec::with_capacity(commit.parents.len());
        if let Some(first_parent) = commit.parents.first() {
            if let Some(existing_first) = find_slot(&active_slots, first_parent) {
                outgoing_edges.push(GitGraphEdge {
                    from_lane: lane,
                    to_lane: existing_first,
                    color_index: color,
                    is_merge: false,
                });
                active_set.insert(existing_first);
            } else {
                active_slots[lane] = Some(first_parent.clone());
                slot_colors[lane] = color;
                outgoing_edges.push(GitGraphEdge {
                    from_lane: lane,
                    to_lane: lane,
                    color_index: color,
                    is_merge: false,
                });
            }

            for parent_hash in &commit.parents[1..] {
                if parent_hash.is_empty() {
                    continue;
                }
                if let Some(existing_lane) = find_slot(&active_slots, parent_hash) {
                    let target_color = slot_colors[existing_lane];
                    outgoing_edges.push(GitGraphEdge {
                        from_lane: lane,
                        to_lane: existing_lane,
                        color_index: target_color,
                        is_merge: true,
                    });
                    active_set.insert(existing_lane);
                } else {
                    let (branch_lane, branch_color) =
                        allocate_free_slot(&mut active_slots, &mut slot_colors, &mut next_color);
                    active_slots[branch_lane] = Some(parent_hash.clone());
                    outgoing_edges.push(GitGraphEdge {
                        from_lane: lane,
                        to_lane: branch_lane,
                        color_index: branch_color,
                        is_merge: true,
                    });
                    active_set.insert(branch_lane);
                }
            }
        }

        rows.push(GitGraphRow {
            commit,
            lane,
            color_index: color,
            active_lanes: active_set.into_iter().collect(),
            pass_through_lanes,
            outgoing_edges,
        });
    }

    rows
}

/// Returns the maximum lane count required across `rows` (0 when empty).
#[must_use]
pub fn max_lanes(rows: &[GitGraphRow]) -> usize {
    let mut max = 0usize;
    for row in rows {
        max = max.max(row.lane + 1);
        for &lane in &row.active_lanes {
            max = max.max(lane + 1);
        }
    }
    max
}

/// Parses `--decorate=short` ref decorations (e.g. `HEAD -> main, tag: v1.0, origin/main`).
#[must_use]
pub fn parse_decorations(raw: &str) -> (Vec<String>, bool) {
    let mut trimmed = raw.trim();
    if trimmed.is_empty() {
        return (Vec::new(), false);
    }
    if trimmed.len() >= 2 && trimmed.starts_with('(') && trimmed.ends_with(')') {
        trimmed = trimmed[1..trimmed.len() - 1].trim();
    }
    if trimmed.is_empty() {
        return (Vec::new(), false);
    }
    let mut refs = Vec::new();
    let mut is_head = false;
    for part in trimmed.split(',').map(str::trim).filter(|p| !p.is_empty()) {
        if part == "HEAD" {
            is_head = true;
            if !refs.iter().any(|r| r == "HEAD") {
                refs.push("HEAD".to_owned());
            }
        } else if let Some(branch) = part.strip_prefix("HEAD -> ") {
            is_head = true;
            let branch = branch.trim();
            if !branch.is_empty() && !refs.iter().any(|r| r == branch) {
                refs.push(branch.to_owned());
            }
        } else if !refs.iter().any(|r| r == part) {
            refs.push(part.to_owned());
        }
    }
    (refs, is_head)
}

fn find_slot(slots: &[Option<String>], hash: &str) -> Option<usize> {
    slots.iter().position(|s| s.as_deref() == Some(hash))
}

fn allocate_free_slot(
    slots: &mut Vec<Option<String>>,
    slot_colors: &mut Vec<usize>,
    next_color: &mut usize,
) -> (usize, usize) {
    let color = *next_color;
    *next_color += 1;
    if let Some(idx) = slots.iter().position(Option::is_none) {
        slot_colors[idx] = color;
        (idx, color)
    } else {
        slots.push(None);
        slot_colors.push(color);
        (slots.len() - 1, color)
    }
}

fn parse_log_line(line: &str) -> Option<GitGraphCommit> {
    let delimiter = if line.contains('\0') {
        '\0'
    } else if line.contains('\t') {
        '\t'
    } else if line.contains('|') {
        '|'
    } else {
        return None;
    };

    let fields = split_up_to(line, delimiter, 7);
    if fields.len() < 6 {
        return None;
    }

    let (hash, mut short_hash, parents_raw, author, date_raw, decorate_raw, subject) =
        if fields.len() >= 7 {
            (
                fields[0].trim(),
                fields[1].trim().to_owned(),
                fields[2].trim(),
                fields[3].trim(),
                fields[4].trim(),
                fields[5].trim(),
                fields[6].trim_end_matches('\r'),
            )
        } else {
            // 6-field variant without explicit short hash: %H|%P|%an|%aI|%D|%s
            let h = fields[0].trim();
            (
                h,
                h[..h.len().min(7)].to_owned(),
                fields[1].trim(),
                fields[2].trim(),
                fields[3].trim(),
                fields[4].trim(),
                fields[5].trim_end_matches('\r'),
            )
        };

    if hash.is_empty() {
        return None;
    }
    if short_hash.is_empty() {
        short_hash = hash[..hash.len().min(7)].to_owned();
    }
    let parents = if parents_raw.is_empty() {
        Vec::new()
    } else {
        parents_raw
            .split_ascii_whitespace()
            .map(str::to_owned)
            .collect()
    };
    let timestamp_secs = parse_timestamp_secs(date_raw);
    let (refs, is_head) = parse_decorations(decorate_raw);

    Some(GitGraphCommit {
        hash: hash.to_owned(),
        short_hash,
        parents,
        author: author.to_owned(),
        date_raw: date_raw.to_owned(),
        timestamp_secs,
        subject: subject.to_owned(),
        refs,
        is_head,
    })
}

fn split_up_to<'a>(line: &'a str, delimiter: char, limit: usize) -> Vec<&'a str> {
    let mut parts = Vec::with_capacity(limit);
    let mut start = 0usize;
    while parts.len() + 1 < limit {
        match line[start..].find(delimiter) {
            Some(idx) => {
                parts.push(&line[start..start + idx]);
                start += idx + delimiter.len_utf8();
            }
            None => break,
        }
    }
    parts.push(&line[start..]);
    parts
}

/// Parses Unix seconds directly or ISO-8601 `YYYY-MM-DDTHH:MM:SS[Z|±HH:MM]` without external crates.
fn parse_timestamp_secs(raw: &str) -> i64 {
    if let Ok(secs) = raw.parse::<i64>() {
        return secs;
    }
    let b = raw.as_bytes();
    if b.len() < 19 || b[4] != b'-' || b[7] != b'-' || (b[10] != b'T' && b[10] != b' ') {
        return 0;
    }
    let year: i64 = raw[0..4].parse().ok().unwrap_or(0);
    let month: u32 = raw[5..7].parse().ok().unwrap_or(0);
    let day: u32 = raw[8..10].parse().ok().unwrap_or(0);
    let hour: i64 = raw[11..13].parse().ok().unwrap_or(0);
    let minute: i64 = raw[14..16].parse().ok().unwrap_or(0);
    let second: i64 = raw[17..19].parse().ok().unwrap_or(0);
    if year < 1970 || !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return 0;
    }
    let days = days_from_civil(year, month, day);
    let mut total = days * 86_400 + hour * 3_600 + minute * 60 + second;

    let tail = &raw[19..];
    if let Some(sign) = tail.chars().next() {
        if sign == '+' || sign == '-' {
            let digits: String = tail[1..].chars().filter(char::is_ascii_digit).collect();
            if digits.len() >= 4 {
                if let (Ok(oh), Ok(om)) = (digits[0..2].parse::<i64>(), digits[2..4].parse::<i64>())
                {
                    let offset = oh * 3_600 + om * 60;
                    total -= if sign == '+' { offset } else { -offset };
                }
            }
        }
    }
    total
}

// Howard Hinnant's civil-from-days inverse for UTC epoch seconds.
fn days_from_civil(y: i64, m: u32, d: u32) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let mp = if m > 2 { m - 3 } else { m + 9 } as i64;
    let doy = (153 * mp + 2) / 5 + d as i64 - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}
