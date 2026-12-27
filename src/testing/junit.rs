//! The form in which Maven, Gradle, CTest and Node's own runner write down how tests went.

use std::path::{Path, PathBuf};
use std::time::Duration;

use roxmltree::{Document, Node};

use super::model::{TestOutcome, TestResult};
use super::runners::extract_frames;

/// How one test went.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Case {
    /// The groups around it, the outermost first.
    pub suites: Vec<String>,
    pub class: String,
    pub name: String,
    pub file: Option<PathBuf>,
    pub result: TestResult,
}

/// Reads all tests of a report. Paths in a stack that have no folder begin at `root`.
#[must_use]
pub fn read(text: &str, root: &Path) -> Vec<Case> {
    // Some write letters that XML doesn't have, such as the start of a color.
    let clean: String = text.chars().filter(|letter| *letter >= ' ' || matches!(letter, '\n' | '\r' | '\t')).collect();
    let Ok(document) = Document::parse(clean.trim_start_matches('\u{feff}').trim_start()) else { return Vec::new() };
    let cases = document.descendants().filter(|node| node.has_tag_name("testcase"));
    cases.map(|node| read_case(node, root)).collect()
}

fn read_case(node: Node<'_, '_>, root: &Path) -> Case {
    let word = |name: &str| node.attribute(name).unwrap_or_default().to_owned();
    let mut suites: Vec<String> =
        node.ancestors().filter(|above| above.has_tag_name("testsuite")).filter_map(|above| above.attribute("name")).map(str::to_owned).collect();
    suites.reverse();
    let below = |name: &str| node.children().find(|child| child.has_tag_name(name));
    let printed = ["system-out", "system-err"].iter().filter_map(|name| below(name)?.text()).map(str::trim).filter(|text| !text.is_empty());
    let printed = printed.collect::<Vec<_>>().join("\n");
    let failure = below("failure").or_else(|| below("error"));
    let skipped = below("skipped").is_some() || matches!(node.attribute("status"), Some("notrun" | "disabled" | "skipped"));
    let mut result = TestResult::new(match failure {
        Some(_) => TestOutcome::Failed,
        None if skipped => TestOutcome::Skipped,
        None => TestOutcome::Passed,
    });
    // Some write 1,234.5 for more than a thousand seconds.
    result.duration = word("time").replace(',', "").parse::<f64>().ok().filter(|time| *time >= 0.0).map(Duration::from_secs_f64);
    if let Some(failure) = failure {
        let stack = failure.text().unwrap_or_default().trim();
        let message = failure.attribute("message").unwrap_or_default().trim();
        result.message = if message.is_empty() { stack.lines().next().unwrap_or("failed").to_owned() } else { message.to_owned() };
        result.frames = extract_frames(stack, root);
    }
    result.printed = printed;
    Case { suites, class: word("classname"), name: word("name"), file: node.attribute("file").map(PathBuf::from), result }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_report_tells_how_each_test_went() {
        let text = "<?xml version=\"1.0\"?>\n<testsuites><testsuite name=\"cart\"><testcase name=\"adds\" classname=\"cart\" time=\"0.012\" file=\"E:\\shop\\a.js\"/>\
            <testsuite name=\"empty\"><testcase name=\"fails\" classname=\"cart.empty\"><failure message=\"2 !== 3\">Error: no\n    at Main.run (src/Main.java:7)</failure>\
            <system-out>\u{1b}before</system-out></testcase></testsuite><testcase name=\"later\"><skipped/></testcase></testsuite></testsuites>";
        let all = read(text, Path::new("shop"));
        assert_eq!((all[0].result.outcome, all[0].result.duration), (TestOutcome::Passed, Some(Duration::from_millis(12))));
        assert_eq!(all[0].file.as_deref(), Some(Path::new("E:\\shop\\a.js")));
        assert_eq!((all[1].suites.as_slice(), all[1].name.as_str()), (["cart".to_owned(), "empty".to_owned()].as_slice(), "fails"));
        assert_eq!((all[1].result.message.as_str(), all[1].result.printed.as_str()), ("2 !== 3", "before"));
        assert_eq!(all[1].result.frames[1].line, 7);
        assert_eq!(all[2].result.outcome, TestOutcome::Skipped);
        assert!(read("no XML", Path::new("shop")).is_empty());
    }
}
