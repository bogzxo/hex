//! The skills that ship with Hex. Each is a folder with a `SKILL.md`, which says at its top when to read it, and more texts in
//! `references`. An agent in Hex gets the names with their descriptions and reads the rest with the tool `docs`, so it needs no
//! file in the project. [`Skills::add_to`] copies them into a project for agents outside of Hex.

use std::path::{Path, PathBuf};
use std::sync::LazyLock;

/// The text that a skill begins with.
const FIRST: &str = "SKILL.md";
/// The folder in it with the others.
const MORE: &str = "references";
/// The folders of a project in which the programs of agents look for skills. The first is what several of them share.
const IN_PROJECT: [&str; 2] = [".agents/skills", ".claude/skills"];

static SHIPPED: LazyLock<Skills> = LazyLock::new(|| Skills::read(folder()));

/// The skills that this Hex came with.
pub(crate) fn shipped() -> &'static Skills {
    &SHIPPED
}

/// They stand beside the program. Hex as it is built from its sources takes those of its repository.
fn folder() -> PathBuf {
    let beside = std::env::current_exe().ok().and_then(|program| Some(program.parent()?.join("skills")));
    let sources = || cfg!(debug_assertions).then(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("skills"));
    beside.filter(|folder| folder.is_dir()).or_else(sources).unwrap_or_default()
}

/// What stands between the two lines of `---` at the top.
#[derive(Debug)]
struct Skill {
    name: String,
    description: String,
}

/// The head of a `SKILL.md` and the text below it. The head has one line for each value.
fn parted(text: &str) -> Option<(Skill, &str)> {
    let (head, body) = text.trim_start_matches('\u{feff}').strip_prefix("---")?.split_once("\n---")?;
    let value = |wanted: &str| {
        let mut values = head.lines().filter_map(|line| line.split_once(':'));
        values.find(|(key, _)| key.trim() == wanted).map(|(_, value)| value.trim().trim_matches(['"', '\'']).to_owned())
    };
    Some((Skill { name: value("name")?, description: value("description")? }, body.trim_start()))
}

#[derive(Debug)]
pub(crate) struct Skills {
    folder: PathBuf,
    all: Vec<Skill>,
}

impl Skills {
    fn read(folder: PathBuf) -> Self {
        let folders = std::fs::read_dir(&folder).into_iter().flatten().flatten();
        let mut all: Vec<Skill> = folders
            .filter_map(|entry| {
                let text = std::fs::read_to_string(entry.path().join(FIRST)).ok()?;
                // A skill has the name of its folder.
                parted(&text).map(|(skill, _)| skill).filter(|skill| entry.file_name() == *skill.name)
            })
            .collect();
        all.sort_by(|one, other| one.name.cmp(&other.name));
        Self { folder, all }
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.all.is_empty()
    }

    /// What an agent hears of them before it has read any.
    pub(crate) fn in_short(&self) -> String {
        if self.all.is_empty() {
            return String::new();
        }
        let lines: Vec<_> = self.all.iter().map(|skill| format!("- {}: {}", skill.name, skill.description)).collect();
        format!("Skills to read with docs before you begin with such work, {{\"skill\": name}}:\n{}", lines.join("\n"))
    }

    /// The same before what else an agent hears at the beginning.
    pub(crate) fn before(&self, rest: &str) -> String {
        [self.in_short().as_str(), rest].into_iter().filter(|part| !part.is_empty()).collect::<Vec<_>>().join("\n\n")
    }

    /// The texts of a skill, as paths in its folder with `/`.
    fn texts(&self, skill: &Skill) -> Vec<String> {
        let more = std::fs::read_dir(self.folder.join(&skill.name).join(MORE)).into_iter().flatten().flatten();
        let names = more.filter_map(|entry| entry.file_name().into_string().ok()).filter(|name| name.ends_with(".md"));
        let mut texts: Vec<String> = names.map(|name| format!("{MORE}/{name}")).collect();
        texts.sort();
        texts.insert(0, FIRST.to_owned());
        texts
    }

    /// The text of `hidl`, or one that belongs to it such as `hidl/references/web.md`.
    pub(crate) fn text(&self, asked: &str) -> Result<String, String> {
        let asked = asked.trim().replace('\\', "/");
        let (name, wanted) = asked.split_once('/').unwrap_or((&asked, FIRST));
        let Some(skill) = self.all.iter().find(|skill| skill.name.eq_ignore_ascii_case(name)) else {
            let names: Vec<_> = self.all.iter().map(|skill| skill.name.as_str()).collect();
            return Err(if names.is_empty() { "This Hex has no skills.".to_owned() } else { format!("There is no skill {name}. The skills are {}.", names.join(", ")) });
        };
        let texts = self.texts(skill);
        let is_it = |text: &&String| text.as_str() == wanted || text.ends_with(&format!("/{wanted}"));
        // Only what is in the list is read, so no path leads out of the folder.
        let Some(found) = texts.iter().find(is_it) else {
            return Err(format!("The skill {} has no {wanted}. It has {}.", skill.name, texts.join(", ")));
        };
        let text = std::fs::read_to_string(self.folder.join(&skill.name).join(found)).map_err(|why| format!("{found} can't be read: {why}"))?;
        if found != FIRST {
            return Ok(text);
        }
        let mut body = parted(&text).map_or(text.as_str(), |(_, body)| body).trim_end().to_owned();
        if let Some(more) = texts.iter().find(|text| *text != FIRST) {
            body.push_str(&format!("\n\nIn Hex docs reads its other texts too, such as {{\"skill\": \"{}/{more}\"}}.", skill.name));
        }
        Ok(body)
    }

    /// The files that a project gets, from where to where.
    fn copies(&self, project: &Path) -> Vec<(PathBuf, PathBuf)> {
        let of = |skill: &Skill| {
            let texts = self.texts(skill).into_iter().map(|text| format!("{}/{text}", skill.name));
            texts.flat_map(|text| IN_PROJECT.map(|place| (self.folder.join(&text), project.join(place).join(&text)))).collect::<Vec<_>>()
        };
        self.all.iter().flat_map(of).collect()
    }

    /// Whether a project has other texts where the skills go, from an older Hex or changed by somebody.
    pub(crate) fn differ_in(&self, project: &Path) -> bool {
        self.copies(project).iter().any(|(from, to)| to.exists() && std::fs::read(from).ok() != std::fs::read(to).ok())
    }

    /// Copies them into a project, where the programs of agents find them without Hex. What stands there already is replaced.
    pub(crate) fn add_to(&self, project: &Path) -> Result<(), String> {
        for (from, to) in self.copies(project) {
            let why = |why: std::io::Error| format!("{}: {why}", to.display());
            std::fs::create_dir_all(to.parent().unwrap_or(project)).map_err(why)?;
            let text = std::fs::read(&from).map_err(|why| format!("{}: {why}", from.display()))?;
            crate::editor::write_atomic(&to, &text).map_err(|why| why.to_string())?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn put(folder: &Path, path: &str, text: &str) {
        let path = folder.join(path);
        std::fs::create_dir_all(path.parent().expect("a folder")).expect("a folder");
        std::fs::write(path, text).expect("a file");
    }

    fn skills() -> (tempfile::TempDir, Skills) {
        let folder = tempfile::tempdir().expect("a folder");
        put(folder.path(), "hidl/SKILL.md", "---\r\nname: hidl\r\ndescription: \"Read before writing HIDL: types, tests.\"\r\n---\r\n\r\n# HIDL\r\nSee references/web.md for requests.\r\n");
        put(folder.path(), "hidl/references/web.md", "# Web\n");
        put(folder.path(), "horizon-games/SKILL.md", "---\nname: horizon-games\ndescription: Read before making a game.\n---\n# Games\n");
        put(folder.path(), "other/SKILL.md", "---\nname: another\ndescription: Its folder has another name.\n---\n");
        put(folder.path(), "empty/SKILL.md", "no head\n");
        put(folder.path(), "secret.md", "not a skill\n");
        let skills = Skills::read(folder.path().to_path_buf());
        (folder, skills)
    }

    #[test]
    fn an_agent_hears_when_to_read_a_skill_and_then_reads_it() {
        let (_folder, skills) = skills();
        assert!(skills.in_short().ends_with(":\n- hidl: Read before writing HIDL: types, tests.\n- horizon-games: Read before making a game."), "{}", skills.in_short());
        let hidl = skills.text("hidl").expect("the skill");
        assert!(hidl.starts_with("# HIDL") && hidl.ends_with("such as {\"skill\": \"hidl/references/web.md\"}."), "{hidl}");
        assert_eq!(skills.text("horizon-games").as_deref(), Ok("# Games"));
        for path in ["hidl/references/web.md", "HIDL/web.md", "hidl\\references\\web.md"] {
            assert_eq!(skills.text(path).as_deref(), Ok("# Web\n"), "{path}");
        }
        assert_eq!(skills.text("hidl/wen.md"), Err("The skill hidl has no wen.md. It has SKILL.md, references/web.md.".to_owned()));
        assert_eq!(skills.text("unity"), Err("There is no skill unity. The skills are hidl, horizon-games.".to_owned()));
        for outside in ["hidl/../secret.md", "../secret.md", "hidl/../../secret.md"] {
            assert!(skills.text(outside).is_err(), "{outside}");
        }
        assert!(skills.before("src: main.hd").ends_with("making a game.\n\nsrc: main.hd"));
        let none = Skills::read(PathBuf::from("nowhere"));
        assert!(none.before("src: main.hd") == "src: main.hd" && none.is_empty() && none.in_short().is_empty() && none.text("hidl").is_err());
    }

    #[test]
    fn a_project_gets_them_where_the_programs_look() {
        let (_folder, skills) = skills();
        let project = tempfile::tempdir().expect("a folder");
        assert!(!skills.differ_in(project.path()));
        skills.add_to(project.path()).expect("copied");
        for place in IN_PROJECT {
            let text = std::fs::read_to_string(project.path().join(place).join("hidl/SKILL.md")).expect("a skill");
            assert!(text.starts_with("---\r\nname: hidl"), "with its head");
            assert!(project.path().join(place).join("hidl/references/web.md").is_file() && !project.path().join(place).join("empty").exists());
        }
        assert!(!skills.differ_in(project.path()));
        put(project.path(), ".claude/skills/hidl/references/web.md", "mine");
        assert!(skills.differ_in(project.path()));
        skills.add_to(project.path()).expect("copied");
        assert!(!skills.differ_in(project.path()));
    }

    /// Those that ship are read whole by every program and are no burden before that.
    #[test]
    fn the_skills_of_hex_have_the_right_size() {
        let skills = shipped();
        for skill in &skills.all {
            assert!(!skill.description.contains('\n') && (40..=250).contains(&skill.description.chars().count()), "{}: {}", skill.name, skill.description);
            for text in skills.texts(skill) {
                let said = skills.text(&format!("{}/{text}", skill.name)).expect("a text");
                let most = if text == FIRST { 16_500 } else { 20_000 };
                assert!(said.chars().count() <= most && (text != FIRST || said.lines().count() < 200), "{}/{text} has {} characters", skill.name, said.chars().count());
            }
        }
    }

    /// They are written in the repositories of HIDL and Horizon, and `packaging/skills.py` copies them here.
    #[test]
    fn the_skills_of_hex_are_those_of_hidl_and_horizon() {
        let beside = Path::new(env!("CARGO_MANIFEST_DIR")).parent().expect("a folder with the other repositories");
        for (name, repository) in [("hidl", "hidl"), ("horizon-games", "horizon")] {
            let source = Skills::read(beside.join(repository).join(".agents/skills"));
            // Hex is built without the sources of HIDL too, and then there is nothing to compare with.
            let Some(skill) = source.all.iter().find(|skill| skill.name == name) else { continue };
            for text in source.texts(skill) {
                let read = |skills: &Skills| std::fs::read_to_string(skills.folder.join(name).join(&text)).unwrap_or_default().replace("\r\n", "\n");
                assert!(read(&source) == read(shipped()), "{name}/{text} is another one in Hex. Run packaging/skills.py.");
            }
        }
    }
}
