//! What a project of JavaScript or TypeScript brings along itself, in its `package.json` and `node_modules`.

use std::path::{Path, PathBuf};

use serde_json::Value;

/// The `package.json` of a folder.
#[must_use]
pub fn package(folder: &Path) -> Option<Value> {
    serde_json::from_str(std::fs::read_to_string(folder.join("package.json")).ok()?.trim_start_matches('\u{feff}')).ok()
}

/// The command that `npm run <name>` runs.
#[must_use]
pub fn script<'a>(package: &'a Value, name: &str) -> Option<&'a str> {
    package.get("scripts")?.get(name)?.as_str().filter(|command| !command.trim().is_empty())
}

/// The script that a package in `node_modules` runs as a program, so that `node` can start it without a shell. The
/// package may be installed for a folder further up, as in a repository of several packages.
#[must_use]
pub fn program(folder: &Path, package_name: &str) -> Option<PathBuf> {
    let installed = folder.ancestors().map(|folder| folder.join("node_modules").join(package_name)).find(|it| it.join("package.json").is_file())?;
    let about = package(&installed)?;
    let bin = about.get("bin")?;
    let short = package_name.rsplit('/').next().unwrap_or(package_name);
    let script = match bin {
        Value::String(script) => script.as_str(),
        // vitest, jest and others have one named like the package, typescript has `tsc`.
        Value::Object(all) => all.get(short).or_else(|| all.get("tsc")).or_else(|| all.values().next())?.as_str()?,
        _ => return None,
    };
    Some(installed.join(script.trim_start_matches("./"))).filter(|script| script.is_file())
}

/// The program that installs and runs things in a project, by its lock file.
#[must_use]
pub fn manager(folder: &Path) -> &'static str {
    const BY_LOCK: [(&str, &str); 5] =
        [("pnpm-lock.yaml", "pnpm"), ("yarn.lock", "yarn"), ("bun.lock", "bun"), ("bun.lockb", "bun"), ("package-lock.json", "npm")];
    let found = folder.ancestors().find_map(|folder| BY_LOCK.iter().find(|(lock, _)| folder.join(lock).is_file()));
    found.map_or("npm", |(_, manager)| manager)
}

/// The folder of `package`, of which `program` is a command that npm has installed. npm puts a script into the folder above
/// `node_modules` on Windows, and a link to the file in the package elsewhere.
#[must_use]
pub fn package_of(program: &Path, package: &str) -> Option<PathBuf> {
    let beside = program.parent()?;
    let is_there = |folder: &PathBuf| folder.join("package.json").is_file();
    let near = [beside.join("node_modules").join(package), beside.join("../lib/node_modules").join(package), beside.parent()?.join(package)];
    near.into_iter().find(is_there).or_else(|| std::fs::canonicalize(program).ok()?.ancestors().map(Path::to_path_buf).find(is_there))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_program_of_a_package_is_found_further_up_too() {
        let root = tempfile::tempdir().expect("a folder");
        let write = |file: &str, text: &str| {
            let path = root.path().join(file);
            std::fs::create_dir_all(path.parent().expect("a parent")).expect("a folder");
            std::fs::write(path, text).expect("written");
        };
        write("pnpm-lock.yaml", "");
        write("node_modules/vitest/package.json", r#"{ "bin": { "vitest": "./vitest.mjs" } }"#);
        write("node_modules/vitest/vitest.mjs", "");
        write("node_modules/typescript/package.json", r#"{ "bin": { "tsc": "./bin/tsc", "tsserver": "./bin/tsserver" } }"#);
        write("node_modules/typescript/bin/tsc", "");
        write("packages/shop/package.json", r#"{ "scripts": { "build": "vite build", "lint": " " } }"#);
        let shop = root.path().join("packages/shop");
        assert_eq!(program(&shop, "vitest"), Some(root.path().join("node_modules/vitest/vitest.mjs")));
        assert_eq!(program(&shop, "typescript"), Some(root.path().join("node_modules/typescript/bin/tsc")));
        assert_eq!(program(&shop, "jest"), None);
        assert_eq!(manager(&shop), "pnpm");
        let about = package(&shop).expect("a package");
        assert_eq!((script(&about, "build"), script(&about, "lint")), (Some("vite build"), None));
    }
}
