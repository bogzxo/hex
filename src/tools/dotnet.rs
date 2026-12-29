//! What a project file of .NET says: whether there is something to run, test or only build, for which frameworks, and which SDK it
//! needs. Read from the files without starting `dotnet`. Only MSBuild knows where the result of a build lies, so that is asked for.

use std::path::{Path, PathBuf};

use serde_json::Value;

use super::catalog::Does;
use super::launch::ProgramCall;

/// A `.csproj` or `.fsproj`, together with the `Directory.Build.props` around it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Project {
    pub sdk: String,
    /// `Exe`, `WinExe` or `Library` as it stands there, empty when nothing says it.
    pub output_type: String,
    /// Such as `net10.0`, in the order of the file.
    pub frameworks: Vec<String>,
    /// The packages it refers to, in lower case.
    pub packages: Vec<String>,
    is_test_project: Option<bool>,
    /// The properties that are `true`, in lower case, such as `usewpf`.
    switches: Vec<String>,
}

/// Packages that only a project with tests refers to, or their beginnings.
const TEST_PACKAGES: [&str; 5] = ["microsoft.net.test.sdk", "xunit", "nunit", "mstest", "tunit"];
/// The SDKs whose projects are programs without saying so.
const SDKS_THAT_RUN: [&str; 3] = ["microsoft.net.sdk.web", "microsoft.net.sdk.worker", "microsoft.net.sdk.blazorwebassembly"];

impl Project {
    #[must_use]
    pub fn read(file: &Path) -> Option<Self> {
        let mut project = Self::default();
        // What stands in the project itself is read last, as it replaces what is said for the whole folder.
        let around = file.ancestors().skip(1).map(|folder| folder.join("Directory.Build.props")).find(|props| props.is_file());
        if let Some(props) = around {
            project.take(&props);
        }
        project.take(file).then_some(project)
    }

    fn take(&mut self, file: &Path) -> bool {
        let Ok(text) = std::fs::read_to_string(file) else { return false };
        let Ok(document) = roxmltree::Document::parse(text.trim_start_matches('\u{feff}')) else { return false };
        let root = document.root_element();
        if let Some(sdk) = root.attribute("Sdk") {
            sdk.clone_into(&mut self.sdk);
        }
        for node in root.descendants().filter(roxmltree::Node::is_element) {
            let text = node.text().unwrap_or_default().trim();
            match node.tag_name().name() {
                "OutputType" if !text.is_empty() => text.clone_into(&mut self.output_type),
                "TargetFramework" | "TargetFrameworks" => {
                    // One that is worked out from a property isn't known here.
                    let named = text.split(';').map(str::trim).filter(|one| !one.is_empty() && !one.contains('$'));
                    let named: Vec<String> = named.map(str::to_owned).collect();
                    if !named.is_empty() {
                        self.frameworks = named;
                    }
                }
                "IsTestProject" => self.is_test_project = Some(text.eq_ignore_ascii_case("true")),
                "PackageReference" => self.packages.extend(node.attribute("Include").map(str::to_ascii_lowercase)),
                "Sdk" if self.sdk.is_empty() => self.sdk = node.attribute("Name").unwrap_or_default().to_owned(),
                name if text.eq_ignore_ascii_case("true") => self.switches.push(name.to_ascii_lowercase()),
                // A project may take back what is said for the whole folder.
                name if text.eq_ignore_ascii_case("false") => self.switches.retain(|one| !one.eq_ignore_ascii_case(name)),
                _ => {}
            }
        }
        true
    }

    /// What it is known by: its packages, its SDK and what it switches on.
    #[must_use]
    pub fn marks(self) -> std::collections::HashSet<String> {
        let sdk = self.sdk.split('/').next().unwrap_or_default().to_ascii_lowercase();
        self.packages.into_iter().chain(self.switches).chain([sdk]).collect()
    }

    /// Whether F5 runs it, tests it or only builds it.
    #[must_use]
    pub fn does(&self) -> Does {
        let sdk = self.sdk.split('/').next().unwrap_or_default().to_ascii_lowercase();
        let has_tests = || sdk == "mstest.sdk" || self.packages.iter().any(|package| TEST_PACKAGES.iter().any(|known| package.starts_with(known)));
        let is_program = match self.output_type.to_ascii_lowercase().as_str() {
            "exe" | "winexe" | "appcontainerexe" => true,
            "" => SDKS_THAT_RUN.contains(&sdk.as_str()),
            _ => false,
        };
        // Test projects of newer frameworks are programs too, and nobody starts them for that.
        match self.is_test_project {
            Some(true) => Does::Test,
            None if has_tests() => Does::Test,
            _ if is_program => Does::Run,
            _ => Does::Build,
        }
    }

    /// The frameworks whose programs start on this system, in the order of the file. `dotnet run` has to be told which one when the
    /// project has several.
    #[must_use]
    pub fn frameworks_here(&self) -> Vec<&str> {
        let is_here = |name: &&str| {
            let name = name.to_ascii_lowercase();
            let (base, system) = name.split_once('-').unwrap_or((&name, ""));
            let is_framework = base.starts_with("net4") || base.starts_with("net3") && !base.contains('.');
            !base.starts_with("netstandard") && match system.trim_end_matches(|c: char| c.is_ascii_digit() || c == '.') {
                "" => cfg!(windows) || !is_framework,
                "windows" => cfg!(windows),
                "macos" => cfg!(target_os = "macos"),
                _ => false,
            }
        };
        self.frameworks.iter().map(String::as_str).filter(is_here).collect()
    }
}

/// Which SDK the files around a project ask for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WantedSdk {
    pub major: u32,
    /// The version in `global.json`, when another one of the same major version isn't enough.
    pub exact: Option<String>,
    /// The file that asks for it.
    pub by: String,
}

impl WantedSdk {
    /// What `file`, a source or project file, needs. `None` when nothing around it says so.
    #[must_use]
    pub fn of(file: &Path) -> Option<Self> {
        Self::of_global(file).or_else(|| Self::of_project(file))
    }

    /// `dotnet` itself looks for the nearest `global.json` up to the root of the disk.
    fn of_global(file: &Path) -> Option<Self> {
        let path = file.ancestors().skip(1).map(|folder| folder.join("global.json")).find(|path| path.is_file())?;
        let about = crate::jsonc::read(&std::fs::read_to_string(path).ok()?).ok()?;
        let version = about["sdk"]["version"].as_str()?;
        let major = major_of(version)?;
        // From these on any later version of the same major one is taken. The others want the same hundred of the patch.
        let is_free = about["sdk"]["rollForward"].as_str().is_some_and(|how| ["minor", "latestminor", "feature", "latestfeature", "major", "latestmajor"].contains(&how.to_ascii_lowercase().as_str()));
        Some(Self { major, exact: (!is_free).then(|| version.to_owned()), by: "global.json".to_owned() })
    }

    fn of_project(file: &Path) -> Option<Self> {
        const LEVELS: usize = 8;
        let is_project = |path: &Path| path.extension().is_some_and(|ending| ending.eq_ignore_ascii_case("csproj") || ending.eq_ignore_ascii_case("fsproj"));
        let project = if is_project(file) {
            file.to_path_buf()
        } else {
            file.ancestors().skip(1).take(LEVELS).find_map(|folder| {
                let mut all: Vec<PathBuf> = std::fs::read_dir(folder).into_iter().flatten().flatten().map(|entry| entry.path()).filter(|path| is_project(path)).collect();
                all.sort();
                all.into_iter().next()
            })?
        };
        let majors = Project::read(&project)?.frameworks.iter().filter_map(|name| major_of(name.strip_prefix("net")?).filter(|major| *major >= 5 && name.contains('.'))).max();
        Some(Self { major: majors?, exact: None, by: project.file_name()?.to_string_lossy().into_owned() })
    }

    /// Whether one of the installed SDKs is enough. A later major version builds for an earlier framework, but `global.json` may
    /// want it as it is.
    #[must_use]
    pub fn is_met_by(&self, installed: &[String]) -> bool {
        installed.iter().any(|version| match &self.exact {
            Some(exact) => {
                let patch = |version: &str| version.split(['.', '-']).nth(2).and_then(|patch| patch.parse::<u32>().ok());
                let same = |parts: usize| version.split('.').take(parts).eq(exact.split('.').take(parts));
                version == exact || same(2) && patch(version).zip(patch(exact)).is_some_and(|(has, wants)| has / 100 == wants / 100 && has >= wants)
            }
            None if self.by == "global.json" => major_of(version) == Some(self.major),
            None => major_of(version).is_some_and(|major| major >= self.major),
        })
    }
}

fn major_of(version: &str) -> Option<u32> {
    version.split('.').next()?.parse().ok()
}

/// How `dotnet run` starts a project, which its `launchSettings.json` says. A server without it is on another port, and it isn't told
/// that it runs on the computer of a developer.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Profile {
    pub arguments: String,
    pub environment: Vec<(String, String)>,
}

/// The first profile that starts the project itself, as `dotnet run` takes it.
#[must_use]
pub fn profile(folder: &Path) -> Option<Profile> {
    let text = std::fs::read_to_string(folder.join("Properties/launchSettings.json")).ok()?;
    let settings = crate::jsonc::read(text.trim_start_matches('\u{feff}')).ok()?;
    let of_project = settings["profiles"].as_object()?.iter().filter(|(_, profile)| profile["commandName"] == "Project");
    // The names come sorted, and the first one in the file counts.
    let (name, own) = of_project.min_by_key(|(name, _)| text.find(&format!("\"{name}\"")))?;
    let mut environment = vec![("DOTNET_LAUNCH_PROFILE".to_owned(), name.clone())];
    let is_named = |name: &str| own["environmentVariables"].get(name).is_some();
    environment.extend(own["applicationUrl"].as_str().filter(|_| !is_named("ASPNETCORE_URLS")).map(|url| ("ASPNETCORE_URLS".to_owned(), url.to_owned())));
    let variables = own["environmentVariables"].as_object().into_iter().flatten();
    environment.extend(variables.filter_map(|(name, value)| Some((name.clone(), value.as_str()?.to_owned()))));
    Some(Profile { arguments: own["commandLineArgs"].as_str().unwrap_or_default().to_owned(), environment })
}

/// Asks MSBuild where the debug build of a project puts its program. This builds nothing.
#[must_use]
pub fn asks_where(project: &Path, framework: Option<&str>) -> ProgramCall {
    let mut arguments = vec!["msbuild".to_owned(), project.to_string_lossy().into_owned(), "-nologo".to_owned(), "-p:Configuration=Debug".to_owned()];
    arguments.extend(framework.map(|framework| format!("-p:TargetFramework={framework}")));
    // With two properties the answer is always JSON.
    arguments.extend(["-getProperty:TargetPath".to_owned(), "-getProperty:OutputType".to_owned()]);
    ProgramCall { program: "dotnet".to_owned(), arguments }
}

/// The path in the answer to [`asks_where`].
#[must_use]
pub fn said_where(answer: &str) -> Option<PathBuf> {
    let answer: Value = serde_json::from_str(answer.get(answer.find('{')?..=answer.rfind('}')?)?).ok()?;
    answer["Properties"]["TargetPath"].as_str().filter(|path| !path.is_empty()).map(PathBuf::from)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn project(root: &Path, name: &str, sdk: &str, inside: &str) -> PathBuf {
        let path = root.join(name).join(format!("{name}.csproj"));
        std::fs::create_dir_all(path.parent().expect("a parent")).expect("a folder");
        std::fs::write(&path, format!("<Project Sdk=\"{sdk}\">{inside}</Project>")).expect("written");
        path
    }

    #[test]
    fn a_server_starts_as_its_launch_settings_say() {
        let folder = tempfile::tempdir().expect("a folder");
        assert_eq!(profile(folder.path()), None);
        std::fs::create_dir(folder.path().join("Properties")).expect("a folder");
        let settings = r#"{
            // Visual Studio writes the first one.
            "profiles": {
                "IIS Express": { "commandName": "IISExpress", "applicationUrl": "http://localhost:1" },
                "http": {
                    "commandName": "Project", "commandLineArgs": "--shop \"Tea house\"", "applicationUrl": "http://localhost:5175",
                    "environmentVariables": { "ASPNETCORE_ENVIRONMENT": "Development" },
                },
                "alone": { "commandName": "Project", "applicationUrl": "https://localhost:2" }
            }
        }"#;
        std::fs::write(folder.path().join("Properties/launchSettings.json"), format!("\u{feff}{settings}")).expect("written");
        let found = profile(folder.path()).expect("a profile");
        assert_eq!(found.arguments, "--shop \"Tea house\"");
        let environment: Vec<_> = found.environment.iter().map(|(name, value)| format!("{name}={value}")).collect();
        assert_eq!(environment, ["DOTNET_LAUNCH_PROFILE=http", "ASPNETCORE_URLS=http://localhost:5175", "ASPNETCORE_ENVIRONMENT=Development"]);
    }

    #[test]
    fn a_project_is_run_tested_or_built() {
        let folder = tempfile::tempdir().expect("a folder");
        let does = |name: &str, sdk: &str, inside: &str| Project::read(&project(folder.path(), name, sdk, inside)).expect("a project").does();
        let sdk = "Microsoft.NET.Sdk";
        let exe = "<PropertyGroup><OutputType>Exe</OutputType></PropertyGroup>";
        assert_eq!(does("App", sdk, exe), Does::Run);
        assert_eq!(does("Core", sdk, "<PropertyGroup><TargetFramework>net10.0</TargetFramework></PropertyGroup>"), Does::Build);
        assert_eq!(does("Web", "Microsoft.NET.Sdk.Web", ""), Does::Run);
        assert_eq!(does("Views", "Microsoft.NET.Sdk.Razor", ""), Does::Build);
        assert_eq!(does("Old.Tests", sdk, "<ItemGroup><PackageReference Include=\"xunit\" Version=\"2.9.3\" /></ItemGroup>"), Does::Test);
        assert_eq!(does("New.Tests", sdk, &format!("{exe}<ItemGroup><PackageReference Include=\"xunit.v3\" Version=\"3.0.0\" /></ItemGroup>")), Does::Test);
        assert_eq!(does("Ms.Tests", "MSTest.Sdk/4.0.0", ""), Does::Test);
        assert_eq!(does("Helpers", sdk, "<PropertyGroup><IsTestProject>false</IsTestProject></PropertyGroup><ItemGroup><PackageReference Include=\"xunit.assert\" /></ItemGroup>"), Does::Build);
        // What is said for the whole folder counts too, and the project has the last word.
        std::fs::write(folder.path().join("Directory.Build.props"), format!("<Project>{exe}</Project>")).expect("written");
        assert_eq!(does("Tool", sdk, ""), Does::Run);
        assert_eq!(does("Parts", sdk, "<PropertyGroup><OutputType>Library</OutputType></PropertyGroup>"), Does::Build);
    }

    #[test]
    fn only_the_frameworks_of_this_system_are_run() {
        let folder = tempfile::tempdir().expect("a folder");
        let text = "<PropertyGroup><TargetFrameworks>netstandard2.0;net9.0;net10.0;net10.0-android;net10.0-windows10.0.19041.0</TargetFrameworks></PropertyGroup>";
        let read = Project::read(&project(folder.path(), "App", "Microsoft.NET.Sdk", text)).expect("a project");
        let here = read.frameworks_here();
        assert_eq!(here[..2], ["net9.0", "net10.0"]);
        assert_eq!(here.len(), if cfg!(windows) { 3 } else { 2 }, "{here:?}");
    }

    #[test]
    fn the_files_say_which_sdk_a_project_needs() {
        let folder = tempfile::tempdir().expect("a folder");
        let root = folder.path();
        let app = project(root, "App", "Microsoft.NET.Sdk", "<PropertyGroup><TargetFrameworks>net8.0;net10.0-windows;net48</TargetFrameworks></PropertyGroup>");
        let installed = |all: &[&str]| all.iter().map(|&one| one.to_owned()).collect::<Vec<_>>();
        let file = app.with_file_name("Program.cs");
        let wanted = WantedSdk::of(&file).expect("the project says it");
        assert_eq!((wanted.major, wanted.exact.as_deref(), wanted.by.as_str()), (10, None, "App.csproj"));
        assert!(!wanted.is_met_by(&installed(&["8.0.400", "9.0.100"])) && wanted.is_met_by(&installed(&["11.0.100"])));

        std::fs::write(root.join("global.json"), "{ // the version of the team\n \"sdk\": { \"version\": \"9.0.203\" } }").expect("written");
        let wanted = WantedSdk::of(&file).expect("global.json says it");
        assert_eq!((wanted.major, wanted.exact.as_deref(), wanted.by.as_str()), (9, Some("9.0.203"), "global.json"));
        assert!(!wanted.is_met_by(&installed(&["10.0.100", "9.0.304", "9.0.202"])) && wanted.is_met_by(&installed(&["9.0.205"])));
        std::fs::write(root.join("global.json"), r#"{ "sdk": { "version": "9.0.203", "rollForward": "latestFeature" } }"#).expect("written");
        assert!(WantedSdk::of(&file).expect("the same").is_met_by(&installed(&["9.0.304"])));

        let library = project(root, "Parts", "Microsoft.NET.Sdk", "<PropertyGroup><TargetFramework>netstandard2.0</TargetFramework></PropertyGroup>");
        std::fs::remove_file(root.join("global.json")).expect("gone");
        assert_eq!(WantedSdk::of(&library), None);
    }

    #[test]
    fn msbuild_is_asked_for_the_debug_build_of_one_framework() {
        let line = asks_where(Path::new("App.csproj"), Some("net10.0")).arguments.join(" ");
        assert!(line.contains("-p:Configuration=Debug -p:TargetFramework=net10.0 -getProperty:TargetPath"), "{line}");
        let answer = "{\n  \"Properties\": {\n    \"TargetPath\": \"C:\\\\work\\\\out\\\\shop.dll\",\n    \"OutputType\": \"Exe\"\n  }\n}\n";
        assert_eq!(said_where(answer), Some(PathBuf::from(r"C:\work\out\shop.dll")));
        assert_eq!(said_where("MSBUILD : error MSB1001: Unknown switch."), None);
        assert_eq!(said_where("{ \"Properties\": { \"TargetPath\": \"\" } }"), None);
    }
}
