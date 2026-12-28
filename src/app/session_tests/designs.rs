//! The layouts of the engine's desktop samples in the designer, from opening the file to the saved one.

use super::*;
use crate::designer::LivePreview;

/// Where the samples are, in the repository of the engine beside this one.
const SAMPLES: [(&str, &str); 4] = [
    ("AcrylicBank", "Assets/ui/bank.layout.hor"),
    ("HelloDesktopApp", "Assets/notes.layout.hor"),
    ("SalesDashboard", "Assets/ui/dashboard.layout.hor"),
    ("SystemMonitor", "Assets/ui/monitor.layout.hor"),
];

/// What was put into `new`, if that is all that `old` and `new` differ in.
fn inserted<'a>(old: &str, new: &'a str) -> Option<&'a str> {
    let same = old.bytes().zip(new.bytes()).take_while(|(a, b)| a == b).count();
    let rest = old.len() - same;
    let end = new.len().checked_sub(rest).filter(|end| *end >= same)?;
    (old.as_bytes()[same..] == new.as_bytes()[end..]).then(|| &new[same..end])
}

#[test]
fn the_desktop_samples_are_designed_and_saved() {
    alone("designs::the_desktop_samples_are_designed_and_saved", &["hidl"], |folder| {
        let samples = Path::new(env!("CARGO_MANIFEST_DIR")).join("../horizon/samples");
        for (name, _) in SAMPLES {
            copy(&samples.join(name), &folder.join(name));
        }
        let mut window = start(folder, &[&folder.join(SAMPLES[0].0).display().to_string()]);
        for (name, layout) in SAMPLES {
            let project = folder.join(name);
            let file = project.join(layout);
            let before = fs::read_to_string(&file).expect("the layout");
            LivePreview::build(&before, Some(&file), (0.0, 0.0)).unwrap_or_else(|why| panic!("{name} isn't shown: {why}"));

            app(&mut window).open_folder(project);
            app(&mut window).dispatch(AppAction::OpenFile(file.clone()));
            wait(&mut window, "the layout", |app| app.editor.active_path() == Some(file.as_path()));
            window.frame();
            app(&mut window).dispatch(AppAction::RunCommand("designer.toggle".to_owned()));
            wait(&mut window, "the designer", |app| app.designer_active());
            let bar = |app: &mut HexApp| {
                app.designer_with_view(|view| {
                    let parts = &view.session().shape().parts;
                    parts.iter().find(|part| part.kind == "title_bar").map(|part| part.name.clone())
                })
                .flatten()
            };
            wait(&mut window, "its title bar", |app| bar(app).is_some());
            let bar = bar(app(&mut window)).expect("a title bar");
            // The whole answer of the language server is there, with where the inside of a part is written.
            wait(&mut window, "the tree of the server", |app| {
                let is_whole = app.designer_with_view(|view| {
                    let part = view.server_tree()?.find_named(&bar)?;
                    Some(part.body_range.is_some())
                });
                is_whole.flatten() == Some(true)
            });
            // The title bar holds parts like any other container.
            let label = app(&mut window).designer_with_view(|view| {
                view.session_mut().select(Some(&bar));
                view.add("label")
            });
            let label = label.flatten().unwrap_or_else(|| panic!("{name} takes no label"));
            wait(&mut window, "the label in the code", |app| {
                let text = app.with_mounted_editor(|code| code.document().text());
                text.is_some_and(|text| text.contains(&format!("label {label} ")))
            });
            app(&mut window).dispatch(AppAction::SaveActive);
            wait(&mut window, "the saved file", |_| fs::read_to_string(&file).is_ok_and(|text| text != before));

            let after = fs::read_to_string(&file).expect("the layout");
            let new = inserted(&before, &after).unwrap_or_else(|| panic!("{name} lost something:\n{after}"));
            assert!(new.contains(&format!("label {label} ")), "{new}");
            LivePreview::build(&after, Some(&file), (0.0, 0.0)).unwrap_or_else(|why| panic!("{name} isn't shown: {why}"));
            let parent = |app: &mut HexApp| {
                let parent = app.designer_with_view(|view| {
                    let part = view.session().shape().parts.iter().find(|part| part.name == label)?;
                    part.parent().map(str::to_owned)
                });
                parent.flatten()
            };
            // The parts are read from the code a little later than it is changed.
            wait(&mut window, "the label among the parts", |app| parent(app).is_some());
            assert_eq!(parent(app(&mut window)).as_deref(), Some(bar.as_str()), "{name}");
        }
        end(window);
    });
}
