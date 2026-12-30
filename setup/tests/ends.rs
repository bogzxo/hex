//! The program ends or the power goes at any point of the work. The next start finds one whole version, and the next run finishes the work.
//!
//! Every change of a file is one step. Each case runs once for every step and ends there, at half a file where something is written. With
//! the power gone, what no `sync` had written is empty or full of zeros afterwards. These run inside of the test. At the end of this file
//! real programs are ended from outside.
#![cfg(feature = "testing")]

mod common;

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use common::*;
use hexrs_setup::testing::{POWER, STOP, STOPPED};

const MODULES: [&str; 3] = ["hexrs", "hidl", "engine"];

/// Programs and data are only linked. Nothing of ours ever writes into a file that is there, which this proves by the way, as everybody who
/// comes later would see it.
fn copy(from: &Path, to: &Path) {
    for file in files(from) {
        fs::create_dir_all(to.join(&file).parent().unwrap()).unwrap();
        let (from, to) = (from.join(&file), to.join(&file));
        if file.starts_with("HexRS") && !file.starts_with("HexRS/setup") {
            fs::hard_link(from, to).unwrap();
        } else {
            fs::copy(from, to).unwrap();
        }
    }
    // Empty folders count too.
    for folder in ["setup/parts", "versions"].map(|folder| to.join("HexRS").join(folder)) {
        if to.join("HexRS").is_dir() {
            fs::create_dir_all(folder).unwrap();
        }
    }
}

/// Prepares one person, then lets `act` end at every step with and without power and looks at what is there with `after`.
fn at_every_step(world: &World, prepare: impl Fn(&Person), act: impl Fn(&Person, &[(&str, String)]) -> Said + Sync, after: impl Fn(&Person, &World) + Sync) {
    at_every_step_with(&[false, true], world, prepare, act, after);
}

/// The same only with or only without power. It works on six threads either way, which `.config/nextest.toml` knows.
fn at_every_step_with(powers: &[bool], world: &World, prepare: impl Fn(&Person), act: impl Fn(&Person, &[(&str, String)]) -> Said + Sync, after: impl Fn(&Person, &World) + Sync) {
    let first = Person::new(world);
    prepare(&first);
    let (steps, began) = (AtomicU64::new(0), std::time::Instant::now());
    std::thread::scope(|scope| {
        for &power in powers {
            let (next, first, act, after, steps) = (std::sync::Arc::new(AtomicU64::new(0)), &first, &act, &after, &steps);
            for _ in 0..6 / powers.len() {
                let next = next.clone();
                scope.spawn(move || {
                    loop {
                        let step = next.fetch_add(1, Ordering::Relaxed);
                        let person = Person::new(world);
                        copy(first.place.path(), person.place.path());
                        let mut ends = vec![(STOP, step.to_string())];
                        if power {
                            ends.push((POWER, "1".into()));
                        }
                        let said = act(&person, &ends);
                        let told = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                            assert!([0, STOPPED].contains(&said.code), "{said:?}");
                            after(&person, world);
                        }));
                        if told.is_err() {
                            panic!("after step {step}, power gone {power}, {:?}", person.place.path());
                        }
                        if said.code != STOPPED {
                            steps.fetch_max(step, Ordering::Relaxed);
                            return;
                        }
                    }
                });
            }
        }
    });
    println!("{} steps in {} s", steps.load(Ordering::Relaxed), began.elapsed().as_secs());
    assert!(steps.load(Ordering::Relaxed) > 5, "it didn't stop anywhere");
}

/// Nothing is in the chosen folder but these versions, the starters and the notes of the installer.
#[track_caller]
fn has_only(person: &Person, versions: &[&str]) {
    let strange = |file: &PathBuf| {
        let text = file.to_string_lossy().replace('\\', "/");
        let known = ["setup/state", "setup/state.lock", "setup/work.lock"].contains(&text.as_str());
        let starter = ["bin/hex", "bin/hidl", "HexRS", "HexRS-Setup"].iter().any(|name| text == format!("{name}{EXE}"));
        !known && !starter && !versions.iter().any(|version| text.starts_with(&format!("versions/{version}/")))
    };
    let left: Vec<_> = files(&person.root).into_iter().filter(strange).collect();
    assert!(left.is_empty(), "left behind: {left:?}");
    let there: Vec<_> = fs::read_dir(person.root.join("versions")).unwrap().map(|entry| entry.unwrap().file_name().into_string().unwrap()).collect();
    assert_eq!(there.len(), versions.len(), "{there:?} instead of {versions:?}");
}

#[track_caller]
fn settings_are_whole(person: &Person) {
    assert_eq!(fs::read_to_string(person.settings().join("settings.hor")).unwrap(), "of the user");
    assert_eq!(fs::read_to_string(person.settings().join("local_history/old.txt")).unwrap(), "an older text");
}

#[test]
fn while_installing() {
    let world = World::small(&["5.0.0"]);
    at_every_step(&world, |_| {}, |person, ends| person.setup_with("--modules engine", ends), |person, world| {
        // As soon as there is something to start, it is whole.
        if person.starter("bin/hex").exists() {
            person.starts_here("5.0.0");
        }
        person.setup("--modules engine").well();
        person.starts_here("5.0.0");
        person.is_exactly(world, "5.0.0", "5.0.0", &MODULES);
        has_only(person, &["5.0.0"]);
        settings_are_whole(person);
    });
}

#[test]
fn while_updating() {
    let mut world = World::small(&["5.0.0"]);
    let first = world.versions[0].list.clone();
    world.release("5.0.1");
    let newest = fs::read(world.list_file()).unwrap();
    let prepare = |person: &Person| {
        world.publish(&first);
        person.setup("--modules engine").well();
        world.publish_bytes(&newest);
    };
    at_every_step(&world, prepare, |person, ends| person.setup_with("--update", ends), |person, world| {
        let said = person.start_here(&[]).well();
        assert!(said.out.starts_with("hex 5.0."), "{said:?}");
        person.is_exactly(world, "5.0.0", "5.0.0", &MODULES);
        assert!([0, 3].contains(&person.setup("--update").code));
        person.starts_here("5.0.1");
        person.is_exactly(world, "5.0.0", "5.0.0", &MODULES);
        person.is_exactly(world, "5.0.1", "5.0.1", &MODULES);
        has_only(person, &["5.0.0", "5.0.1"]);
        settings_are_whole(person);
    });
}

/// Somebody with 5.0.0 who has loaded 5.0.1 and not started it yet.
fn updated(world: &World) -> impl Fn(&Person) {
    let first = world.versions[0].list.clone();
    let newest = world.versions[1].list.clone();
    move |person| {
        world.publish(&first);
        person.setup("--modules engine").well();
        world.publish(&newest);
        person.setup("--update").well();
    }
}

#[test]
fn while_a_new_version_takes_over() {
    let world = World::small(&["5.0.0", "5.0.1"]);
    at_every_step(&world, updated(&world), Person::start_here, |person, world| {
        person.starts_here("5.0.1");
        person.is_exactly(world, "5.0.0", "5.0.0", &MODULES);
        settings_are_whole(person);
        assert_eq!(fs::read_to_string(person.settings().join("before-update/5.0.0/settings.hor")).unwrap(), "of the user");
        person.runs_well_here();
        person.setup("--go-back").well();
        person.starts_here("5.0.0");
    });
}

#[test]
fn while_the_version_before_comes_back_by_itself() {
    let world = World::small(&["5.0.0", "5.0.1"]);
    let prepare = |person: &Person| {
        updated(&world)(person);
        person.starts_here("5.0.1");
        fs::write(person.settings().join("settings.hor"), "spoiled").unwrap();
        person.starts_here("5.0.1");
    };
    at_every_step(&world, prepare, Person::start_here, |person, _| {
        person.starts_here("5.0.0");
        settings_are_whole(person);
        assert_eq!(fs::read_to_string(person.settings().join("before-update/5.0.1-did-not-start/settings.hor")).unwrap(), "spoiled");
        assert_eq!(person.state().returned.unwrap().from, "5.0.1");
    });
}

#[test]
fn while_modules_change() {
    let world = World::small(&["5.0.0"]);
    let install = |person: &Person| drop(person.setup("--modules engine,grounds").well());
    at_every_step(&world, install, |person, ends| person.setup_with("--add browser --remove grounds", ends), |person, world| {
        person.starts_here("5.0.0");
        person.setup("--add browser --remove grounds").well();
        person.starts_here("5.0.0");
        person.is_exactly(world, "5.0.0", "5.0.0", &["hexrs", "hidl", "engine", "browser"]);
        has_only(person, &["5.0.0"]);
    });
}

#[test]
fn while_repairing() {
    let world = World::small(&["5.0.0"]);
    let prepare = |person: &Person| {
        person.setup("--modules engine").well();
        fs::write(person.current().join("horizon-player.dat"), "damaged").unwrap();
    };
    at_every_step(&world, prepare, |person, ends| person.setup_with("--repair", ends), |person, world| {
        person.starts_here("5.0.0");
        person.setup("--repair").well();
        person.starts_here("5.0.0");
        person.setup("--repair").well();
        let current = person.state().current.unwrap();
        person.is_exactly(world, current.as_str(), "5.0.0", &MODULES);
        has_only(person, &[current.as_str()]);
    });
}

#[test]
fn while_uninstalling() {
    let world = World::small(&["5.0.0", "5.0.1"]);
    let prepare = |person: &Person| {
        updated(&world)(person);
        fs::write(person.root.join("mine.txt"), "mine").unwrap();
    };
    at_every_step(&world, prepare, |person, ends| person.setup_with("--uninstall", ends), |person, _| {
        // Either it still starts, or it says that it is being uninstalled.
        if person.starter("bin/hex").exists() {
            let said = person.start_here(&[]);
            assert!(said.code == 24 || said.out.starts_with("hex 5.0."), "{said:?}");
        }
        assert!([0, 24].contains(&person.setup("--uninstall").code));
        assert_eq!(files(&person.root), [PathBuf::from("mine.txt")]);
        assert!(person.entries().is_none());
        settings_are_whole(person);
    });
}

#[test]
fn whoever_stops_uninstalling_can_install_again() {
    let world = World::small(&["5.0.0"]);
    let install = |person: &Person| drop(person.setup("--modules engine").well());
    at_every_step(&world, install, |person, ends| person.setup_with("--uninstall", ends), |person, _| {
        person.setup("--modules engine").well();
        person.starts_here("5.0.0");
        let current = person.state().current.unwrap();
        person.is_exactly(&world, current.as_str(), "5.0.0", &MODULES);
    });
}

/// The earlier Hex or this one, but there is always one, and nothing of the person is touched.
#[track_caller]
fn one_of_them_starts(person: &Person) {
    person.kept_all(EARLIER);
    if person.state_is_there() && person.starter("bin/hex").exists() {
        person.starts_here("5.0.0");
    } else {
        person.earlier_is_whole(EARLIER);
    }
}

#[test]
fn while_the_earlier_hex_gets_this_one() {
    the_earlier_hex_gets_this_one(false);
}

#[test]
fn while_the_earlier_hex_gets_this_one_and_the_power_goes() {
    the_earlier_hex_gets_this_one(true);
}

/// It has the most steps, and with and without power together it would be the longest of all tests by far.
fn the_earlier_hex_gets_this_one(power: bool) {
    let world = World::small(&["5.0.0"]);
    let installer = world.offline();
    let update = |person: &Person, ends: &[(&str, String)]| {
        person.here(&person.update_of_earlier(&installer), ends)
    };
    let prepare = |person: &Person| person.has_earlier(EARLIER);
    let update_there = |person: &Person, ends: &[(&str, String)]| {
        // The list of apps names the folder of the person who was copied.
        person.earlier_is_listed(&[EARLIER]);
        update(person, ends)
    };
    at_every_step_with(&[power], &world, prepare, update_there, |person, world| {
        one_of_them_starts(person);
        // Somebody tries again. The earlier one is whole until this one has run.
        update(person, &[]).well();
        person.earlier_is_whole(EARLIER);
        person.starts_here("5.0.0");
        person.is_exactly(world, "5.0.0", "5.0.0", &ALL);
        has_only(person, &["5.0.0"]);
        settings_are_whole(person);
        person.setup("--finish").well();
        person.earlier_is_whole(EARLIER);
        person.runs_well_here();
        person.setup("--finish").well();
        person.earlier_is_gone(EARLIER);
        person.kept_all(EARLIER);
    });
}

#[test]
fn while_the_earlier_hex_is_removed() {
    let world = World::small(&["5.0.0"]);
    let prepare = |person: &Person| {
        person.has_earlier(EARLIER);
        person.has_leftovers();
        person.setup("--modules engine").well();
        person.runs_well_here();
    };
    let finish = |person: &Person, ends: &[(&str, String)]| {
        person.earlier_is_listed(&[EARLIER]);
        hexrs_setup::testing::replaces(&person.installed(), &person.trust(), vec![person.earlier(EARLIER)]);
        person.setup_with("--finish", ends)
    };
    at_every_step(&world, prepare, finish, |person, world| {
        person.starts_here("5.0.0");
        person.kept_all(EARLIER);
        person.setup("--finish").well();
        person.earlier_is_gone(EARLIER);
        person.kept_all(EARLIER);
        person.leftovers_are_gone();
        person.is_exactly(world, "5.0.0", "5.0.0", &MODULES);
        settings_are_whole(person);
    });
}

/// Real programs, each ended after 15 ms more. A turn takes some seconds, as Windows looks into every program before it starts, so three
/// tests share them.
fn an_update_is_ended_in(turns: impl Iterator<Item = u64>) {
    let world = World::with(&["5.0.0", "5.0.1"]);
    let first = world.versions[0].list.clone();
    for turn in turns {
        world.publish(&first);
        let person = Person::new(&world);
        person.setup("--modules engine").well();
        world.publish(&world.versions[1].list);
        let mut update = person.setup_command("--update").spawn().unwrap();
        std::thread::sleep(std::time::Duration::from_millis(15 * turn));
        let _ = update.kill();
        update.wait().unwrap();
        person.start("bin/hex").well();
        assert!([0, 3].contains(&person.setup("--update").code));
        person.starts("5.0.1");
        person.is_exactly(&world, "5.0.1", "5.0.1", &MODULES);
        has_only(&person, &["5.0.0", "5.0.1"]);
    }
}

#[test]
fn a_program_that_is_really_ended_from_outside() {
    an_update_is_ended_in((0..12).step_by(3));
}

#[test]
fn a_program_that_is_really_ended_from_outside_a_bit_later() {
    an_update_is_ended_in((1..12).step_by(3));
}

#[test]
fn a_program_that_is_really_ended_from_outside_still_later() {
    an_update_is_ended_in((2..12).step_by(3));
}

/// The same for the update of the earlier Hex, with 100 ms more in each turn.
fn the_earlier_update_is_ended_in(turns: impl Iterator<Item = u64>) {
    let mut world = World::new();
    // It removes the earlier Hex, and nobody here starts it.
    world.real_setup = true;
    world.release("5.0.0");
    let installer = world.offline();
    for turn in turns {
        let person = Person::new(&world);
        person.has_earlier(EARLIER);
        let mut update = person.update_of_earlier(&installer).spawn().unwrap();
        std::thread::sleep(std::time::Duration::from_millis(100 * turn));
        let _ = update.kill();
        update.wait().unwrap();
        person.earlier_is_whole(EARLIER);
        person.kept_all(EARLIER);
        if person.state_is_there() && person.starter("bin/hex").exists() {
            person.starts("5.0.0");
        } else {
            let said: Said = person.command(person.earlier(EARLIER).join(PROGRAM)).output().unwrap().into();
            assert!(said.well().out.starts_with("earlier 4.0.9 "));
        }
        Said::from(person.update_of_earlier(&installer).output().unwrap()).well();
        person.earlier_is_whole(EARLIER);
        person.runs_well_by_itself();
        until("the earlier Hex is removed", || person.state().earlier.is_empty());
        person.earlier_is_gone(EARLIER);
        person.kept_all(EARLIER);
        person.is_exactly(&world, "5.0.0", "5.0.0", &ALL);
    }
}

#[test]
fn the_update_of_the_earlier_hex_is_really_ended_from_outside() {
    the_earlier_update_is_ended_in((0..8).step_by(3));
}

#[test]
fn the_update_of_the_earlier_hex_is_really_ended_from_outside_a_bit_later() {
    the_earlier_update_is_ended_in((1..8).step_by(3));
}

#[test]
fn the_update_of_the_earlier_hex_is_really_ended_from_outside_still_later() {
    the_earlier_update_is_ended_in((2..8).step_by(3));
}

/// Whatever ends the installer, one of the two starts, and the next try goes on.
#[test]
fn while_a_hex_from_an_archive_is_replaced() {
    let world = World::small(&["5.2.0"]);
    let line = |person: &Person| format!("--take-over {} --modules engine", person.root.display());
    at_every_step(&world, |person| person.has_archive(&person.root), |person, ends| person.setup_with(&line(person), ends), |person, world| {
        person.archive_is_whole(&person.root);
        person.setup(&line(person)).well();
        person.archive_is_whole(&person.root);
        person.starts_here("5.2.0");
        person.is_exactly(world, "5.2.0", "5.2.0", &MODULES);
        settings_are_whole(person);
    });
    // The state has the whole path of the old folder, so a copy of an installation would remove the one that it comes from.
    let finishes = |person: &Person, ends: &[(&str, String)]| {
        person.setup(&line(person)).well();
        person.starts_here("5.2.0");
        person.runs_well_here();
        person.setup_with("--finish", ends)
    };
    at_every_step(&world, |person| person.has_archive(&person.root), finishes, |person, _| {
        person.starts_here("5.2.0");
        person.setup("--finish").well();
        person.archive_is_gone(&person.root);
        person.starts_here("5.2.0");
        settings_are_whole(person);
    });
}
