//! How long the cards in the corner stay, and what they do when they go.

use std::fs;

use glam::Vec2;
use horizon_input::{InputEvent, Key};

use crate::app::shell::{NoticeAction, NoticeSeverity};
use crate::app::shortcut_tests::{app, with_a_file};
use crate::app::typing_tests::Window;
use crate::bridge::AppAction;

const CARD: &str = "Something isn't as it should be.";
const START: u64 = 600_000;

/// Sets the clock and gives the cards the frames they need to go.
fn at(window: &mut Window, ms: u64) {
    app(window).test_clock = Some(ms);
    window.frame();
    window.frame();
}

fn stands(window: &mut Window) -> bool {
    app(window).shell_cards().iter().any(|card| card == CARD)
}

/// A window at [`START`] with a warning, which stays for eleven seconds.
fn with_a_warning(name: &str) -> (Window, std::path::PathBuf) {
    let (mut window, folder) = with_a_file(name);
    at(&mut window, START);
    app(&mut window).shell_clear_cards_test();
    app(&mut window).shell_notify(NoticeSeverity::Warning, CARD, Vec::new());
    window.frame();
    assert!(stands(&mut window));
    (window, folder)
}

#[test]
fn a_card_counts_seconds_and_not_frames() {
    let (mut window, folder) = with_a_warning("card-time");
    // Many more than eleven seconds have at 60 in each.
    for _ in 0..700 {
        window.frame();
    }
    assert!(stands(&mut window), "it goes earlier the faster the screen is");

    // A window that rests is woken when the card has to go, and not before.
    app(&mut window).set_status(String::new(), false);
    window.frame();
    assert_eq!(app(&mut window).shell_message_ends_ms(), Some(START + 11_000));
    at(&mut window, START + 10_900);
    assert!(stands(&mut window));
    at(&mut window, START + 11_000);
    assert!(!stands(&mut window));
    drop(window);
    let _ = fs::remove_dir_all(&folder);
}

#[test]
fn a_card_waits_for_whoever_reads_it() {
    let (mut window, folder) = with_a_warning("card-read");
    let on_it = app(&mut window).shell_card_bounds().center();
    let mut now = START;
    let away = [InputEvent::moved(on_it), InputEvent::Focus(false)];
    let back = [InputEvent::moved(Vec2::new(400.0, 300.0)), InputEvent::Focus(true)];
    for (away, back) in away.into_iter().zip(back) {
        window.0.push_input(away.clone());
        window.frame();
        now += 60_000;
        at(&mut window, now);
        assert!(stands(&mut window), "{away:?}");
        // Afterwards it has all of its time.
        window.0.push_input(back);
        at(&mut window, now);
        now += 10_000;
        at(&mut window, now);
        assert!(stands(&mut window), "after {away:?}");
        app(&mut window).shell_notify(NoticeSeverity::Warning, CARD, Vec::new());
    }
    at(&mut window, now + 11_000);
    assert!(!stands(&mut window));
    drop(window);
    let _ = fs::remove_dir_all(&folder);
}

#[test]
fn a_question_stays_until_somebody_answers() {
    let (mut window, folder) = with_a_file("card-question");
    let project = folder.join("project");
    at(&mut window, START);
    app(&mut window).shell_clear_cards_test();
    let asked = |window: &mut Window| app(window).shell_cards().iter().filter(|card| card.contains("executes code from")).count();
    let mut now = START;
    for _ in 0..2 {
        app(&mut window).testing_run_command("test.run_all");
        now += 3_600_000;
        at(&mut window, now);
        assert_eq!(asked(&mut window), 1, "{:?}", app(&mut window).shell_cards());
    }

    // Closed it is a no for now, and whoever starts the tests again is asked again.
    app(&mut window).shell_press_card(None);
    at(&mut window, now);
    assert!(app(&mut window).tools_state.after_trust.is_none());
    assert_eq!(asked(&mut window), 0);
    app(&mut window).testing_run_command("test.run_all");
    at(&mut window, now);
    assert_eq!(asked(&mut window), 1);

    // The keyboard can say yes too, but not in one stroke. The keys go to the card, where Enter would be the careful answer.
    assert!(!app(&mut window).tools.policy.trusts(&project));
    app(&mut window).dispatch(AppAction::RunCommand("notifications.accept".to_owned()));
    at(&mut window, now);
    assert!(!app(&mut window).tools.policy.trusts(&project));
    assert_eq!(asked(&mut window), 1);
    window.key(Key::Enter, None);
    at(&mut window, now);
    assert!(!app(&mut window).tools.policy.trusts(&project));
    assert_eq!(asked(&mut window), 0);
    app(&mut window).testing_run_command("test.run_all");
    at(&mut window, now);
    app(&mut window).dispatch(AppAction::RunCommand("notifications.accept".to_owned()));
    window.key(Key::Left, None);
    window.key(Key::Enter, None);
    at(&mut window, now);
    assert!(app(&mut window).tools.policy.trusts(&project));
    assert_eq!(asked(&mut window), 0);
    drop(window);
    let _ = fs::remove_dir_all(&folder);
}

#[test]
fn a_new_question_is_not_lost_with_the_card_of_the_old_one() {
    let (mut window, folder) = with_a_file("card-next-question");
    at(&mut window, START);
    let elsewhere = folder.join("elsewhere");
    app(&mut window).testing_run_command("test.run_all");
    at(&mut window, START);
    app(&mut window).tools_ask_for_trust("The program", vec![elsewhere], |_| {});
    // Until the first card has faded.
    for frame in 1..60 {
        at(&mut window, START + frame * 20);
    }
    let cards = app(&mut window).shell_cards();
    assert_eq!(cards.iter().filter(|card| card.contains("executes code from")).count(), 1, "{cards:?}");
    assert!(cards.iter().any(|card| card.contains("elsewhere")), "{cards:?}");
    assert!(app(&mut window).tools_state.after_trust.is_some());
    drop(window);
    let _ = fs::remove_dir_all(&folder);
}

#[test]
fn an_error_with_buttons_stays_until_a_start_works() {
    let (mut window, folder) = with_a_file("card-refused");
    at(&mut window, START);
    let button = || vec![NoticeAction::new("Show Problems", AppAction::RunCommand("tests.nothing".to_owned()))];
    app(&mut window).tools_say_refused(NoticeSeverity::Error, CARD.to_owned(), button());
    // It comes up first, since an hour before that doesn't count.
    at(&mut window, START);
    at(&mut window, START + 3_600_000);
    assert!(stands(&mut window));
    // Refused again for the same reason there is still one card.
    app(&mut window).tools_say_refused(NoticeSeverity::Error, CARD.to_owned(), button());
    at(&mut window, START + 3_600_000);
    assert_eq!(app(&mut window).shell_cards().iter().filter(|card| *card == CARD).count(), 1);
    app(&mut window).tools_start_goes_on();
    assert!(!stands(&mut window));
    drop(window);
    let _ = fs::remove_dir_all(&folder);
}

#[test]
fn what_the_bell_says_again_has_its_buttons() {
    let (mut window, folder) = with_a_file("card-bell");
    at(&mut window, START);
    let button = || vec![NoticeAction::new("Show Output", AppAction::RunCommand("tests.nothing".to_owned()))];
    app(&mut window).shell_notify(NoticeSeverity::Warning, CARD, button());
    window.frame();
    let said = app(&mut window).shell_said().lines().position(|line| line == CARD).expect("the notice");
    app(&mut window).dispatch(AppAction::RunCommand("notifications.close_all".to_owned()));
    window.frame();
    assert!(!stands(&mut window));
    for _ in 0..2 {
        app(&mut window).dispatch(AppAction::RunCommand(format!("notifications.said:{said}")));
        window.frame();
        assert_eq!(app(&mut window).shell_cards().iter().filter(|card| *card == CARD).count(), 1);
    }
    app(&mut window).shell_press_card(Some("Show Output"));
    drop(window);
    let _ = fs::remove_dir_all(&folder);
}
