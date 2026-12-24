//! NativeAOT and performance readiness: what `hidl check --message-format=json --perf-report`
//! says about the staged modules, with every place named as the project names it.

use std::collections::BTreeMap;
use std::path::Path;

use crate::bridge::{Severity, is_performance_code};
use crate::tools::problems::{HidlDiagnostic, parse_hidl_json, without_package};

/// How many performance sites are kept to be shown, the hottest first.
const MOST_SITES: usize = 5;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Readiness {
    pub functions: usize,
    pub hot: usize,
    pub native: usize,
    /// Operations whose type is only known at run time.
    pub dynamic_ops: usize,
    pub errors: usize,
    pub warnings: usize,
    /// `P`-series diagnostics, interpreter fallbacks among them.
    pub performance: usize,
    pub codes: BTreeMap<String, usize>,
    pub sites: Vec<String>,
    /// `path::function has no machine code (reason)`.
    pub fallbacks: Vec<String>,
    /// Why the modules do not check.
    pub failure: Option<String>,
}

/// Takes the staging folder off the front of every path in `text`.
pub(super) fn strip_stage(text: &str, stage: &Path) -> String {
    let mut folders = vec![stage.to_string_lossy().into_owned()];
    if let Ok(real) = stage.canonicalize() {
        folders.push(real.to_string_lossy().into_owned());
    }
    let plain: Vec<String> = folders
        .iter()
        .filter_map(|f| f.strip_prefix(r"\\?\").map(str::to_owned))
        .collect();
    folders.extend(plain);
    let slashed: Vec<String> = folders.iter().map(|f| f.replace('\\', "/")).collect();
    folders.extend(slashed);
    // `\\?\C:\…` holds `C:\…`, so the longest goes first
    folders.sort_by_key(|f| std::cmp::Reverse(f.len()));
    let mut out = text.to_owned();
    for folder in folders {
        for separator in ['/', '\\'] {
            out = out.replace(&format!("{folder}{separator}"), "");
        }
    }
    out
}

/// A line of output with the file it starts with named as the project names it.
pub(super) fn project_line(line: &str, stage: &Path) -> String {
    let line = strip_stage(line, stage);
    match line.find(".hor") {
        Some(at) => {
            let (file, rest) = line.split_at(at + 4);
            format!("{}{rest}", without_package(file, stage))
        }
        None => line,
    }
}

/// The diagnostics in `output`, placed in the project.
pub(super) fn diagnostics(output: &str, stage: &Path) -> Vec<HidlDiagnostic> {
    let mut found = parse_hidl_json(output);
    for diagnostic in &mut found {
        let file = strip_stage(&diagnostic.file, stage).replace('\\', "/");
        diagnostic.file = without_package(&file, stage).to_owned();
        diagnostic.message = strip_stage(&diagnostic.message, stage);
    }
    found
}

/// `scripts/go.hor:3:9: message`.
pub(super) fn describe(d: &HidlDiagnostic) -> String {
    format!(
        "{}:{}:{}: {}",
        d.file,
        d.line + 1,
        d.column + 1,
        d.message
    )
}

impl Readiness {
    /// Sums the diagnostics and the `--perf-report` lines of `report`.
    pub(super) fn of(diagnostics: &[HidlDiagnostic], report: &str, stage: &Path) -> Self {
        let mut out = Self::default();
        let mut sites = Vec::new();
        for d in diagnostics {
            let performance = d.severity != Severity::Error && is_performance_code(&d.code);
            match d.severity {
                Severity::Error => out.errors += 1,
                Severity::Warning => out.warnings += 1,
                Severity::Info | Severity::Hint => {}
            }
            if performance {
                out.performance += 1;
                *out.codes.entry(d.code.clone()).or_default() += 1;
                sites.push(d);
            }
        }
        sites.sort_by_key(|d| (!d.hot, d.severity));
        out.sites = sites.into_iter().take(MOST_SITES).map(describe).collect();
        let counted_fallbacks = out.codes.contains_key("P016");
        // What a file does once when it is loaded never has machine code and never needs any.
        let lines = report.lines().map(str::trim).filter(|line| !line.contains("::<init> "));
        for line in lines {
            if let Some(note) = line.strip_prefix("info[P016]: ") {
                out.fallbacks.push(project_line(note, stage).replace("stays on VM interpreter", "has no machine code"));
                continue;
            }
            // `path::name [hot] [AOT+SIMD]: 3/5 static ops (60%), 2 dynamic`
            let (name, rest, hot) = if let Some((name, rest)) = line.split_once(" [hot] ") {
                (name, rest, true)
            } else if let Some((name, rest)) = line.split_once(" [cold] ") {
                (name, rest, false)
            } else {
                continue;
            };
            if !name.contains("::") {
                continue;
            }
            out.functions += 1;
            out.hot += usize::from(hot);
            out.native += usize::from(rest.starts_with("[AOT+SIMD]") || rest.starts_with("[AOT]"));
            out.dynamic_ops += rest
                .rsplit_once(", ")
                .and_then(|(_, tail)| tail.strip_suffix(" dynamic"))
                .and_then(|count| count.parse::<usize>().ok())
                .unwrap_or(0);
        }
        if !counted_fallbacks && !out.fallbacks.is_empty() {
            out.performance += out.fallbacks.len();
            out.codes.insert("P016".into(), out.fallbacks.len());
        }
        out
    }

    pub(crate) fn coverage(&self) -> String {
        format!(
            "{} of {} functions can be machine code \u{b7} {} of them run in every frame \u{b7} {} steps have to look up a type",
            self.native, self.functions, self.hot, self.dynamic_ops
        )
    }

    pub(crate) fn summary(&self) -> String {
        if self.performance == 0 {
            return format!(
                "Nothing slow was found \u{b7} {} errors, {} warnings",
                self.errors, self.warnings
            );
        }
        format!("{} places could be faster. The first of them:", self.performance)
    }
}
