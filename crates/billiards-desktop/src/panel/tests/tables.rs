use super::*;
use crate::{
    panel::table_picker::{Choice, Picker},
    restart::{RestartFailed, RestartGame},
    tables::{Finish, TableCatalog, TableSet},
};
use std::{
    fs,
    path::{Path, PathBuf},
};

const ID: &str = "chinese-nine-foot";

#[derive(Resource, Default)]
struct Restarts(u32);

fn start(path: &Path) -> App {
    let mut app = editor(path);
    let tables = TableCatalog::load(
        &crate::bundled_file("table-visuals.ron"),
        app.world().resource::<Settings>().table_styles(),
    )
    .unwrap();
    app.insert_resource(tables)
        .init_resource::<Restarts>()
        .add_observer(|_: On<RestartGame>, mut calls: ResMut<Restarts>| calls.0 += 1)
        .add_observer(table_picker::restart_failed);
    app
}

fn profile(name: &str, initial: &str) -> PathBuf {
    let path = std::env::temp_dir().join(format!("pool-tables-{name}-{}.ron", std::process::id()));
    fs::write(path.with_extension("player.ron"), initial).unwrap();
    path
}

fn table_set(app: &App) -> &TableSet {
    app.world().resource::<TableCatalog>().get(ID).unwrap()
}

fn active(app: &App) -> Finish {
    table_set(app).active().finish
}

fn is_open(app: &App) -> bool {
    app.world().resource::<Picker>().open()
}

#[test]
fn backing_out_of_the_picker_restores_the_f2_draft_without_gameplay_input() {
    let legacy = "(cue: Break, aim: (natural_cps: 1280.0))";
    let path = profile("back", legacy);
    let mut app = start(&path);
    assert_eq!(active(&app), Finish::Kx11);
    key(&mut app, KeyCode::F2);
    key(&mut app, KeyCode::Tab);
    key(&mut app, KeyCode::KeyC);
    click(&mut app, Action::OpenTables, 0.);
    assert!(is_open(&app));
    click(&mut app, Action::Table(Choice::Select(1)), 0.);
    for keycode in [
        KeyCode::KeyC,
        KeyCode::KeyS,
        KeyCode::KeyT,
        KeyCode::KeyK,
        KeyCode::Tab,
        KeyCode::KeyR,
    ] {
        key(&mut app, keycode);
    }
    assert!(app.world().resource::<Settings>().calibration.is_none());
    assert_eq!(
        app.world().resource::<Session>().phase(),
        SessionPhase::Ready
    );
    key(&mut app, KeyCode::Escape);
    assert!(!is_open(&app));
    let draft = app.world().resource::<Settings>().draft.as_ref().unwrap();
    assert_eq!((draft.page, draft.cue), (1, CueKind::Jump));
    key(&mut app, KeyCode::Escape);
    assert_eq!(app.world().resource::<Settings>().cue(), CueKind::Break);
    assert_eq!(app.world().resource::<Restarts>().0, 0);
    let file = path.with_extension("player.ron");
    assert_eq!(fs::read_to_string(&file).unwrap(), legacy);
    fs::remove_file(file).unwrap();
}

#[test]
fn deferred_save_is_scoped_to_this_table_and_only_changes_the_next_launch() {
    let path = profile(
        "later",
        r#"(cue: Snooker, aim: (natural_cps: 1420.), table_styles: {"another-table": "custom"})"#,
    );
    let mut app = start(&path);
    let generation = app.world().resource::<Session>().generation();
    key(&mut app, KeyCode::F2);
    key(&mut app, KeyCode::KeyT);
    key(&mut app, KeyCode::ArrowRight);
    key(&mut app, KeyCode::F2);
    assert!(!is_open(&app));
    assert!(app.world().resource::<Settings>().draft.is_none());
    assert_eq!(app.world().resource::<Restarts>().0, 0);
    assert_eq!(app.world().resource::<Session>().generation(), generation);
    assert_eq!(active(&app), Finish::Kx11);
    let notice = app.world().resource::<Picker>();
    let now = app.world().resource::<Time<Real>>().elapsed_secs_f64();
    assert_eq!(notice.saved_table(now, true), Some("乔氏 Q8 金腿"));
    assert!(notice.saved_table(now + 4., true).is_none());
    let saved = Settings::load(&path);
    assert_eq!(saved.cue(), CueKind::Snooker);
    assert_eq!(saved.aim().natural_cps, 1420.);
    assert_eq!(saved.table_styles()[ID], "q8");
    assert_eq!(saved.table_styles()["another-table"], "custom");
    let mut reopened = start(&path);
    assert_eq!(active(&reopened), Finish::Q8);
    key(&mut reopened, KeyCode::F2);
    key(&mut reopened, KeyCode::KeyT);
    key(&mut reopened, KeyCode::Enter);
    assert_eq!(reopened.world().resource::<Restarts>().0, 0);
    key(&mut reopened, KeyCode::F2);
    key(&mut reopened, KeyCode::Home);
    key(&mut reopened, KeyCode::Enter);
    assert_eq!(active(&reopened), Finish::Q8);
    assert_eq!(active(&start(&path)), Finish::Kx11);
    assert_eq!(
        Settings::load(&path).table_styles()["another-table"],
        "custom"
    );
    fs::remove_file(path.with_extension("player.ron")).unwrap();
}

#[test]
fn restart_is_requested_once_after_save_and_launch_failure_is_recoverable() {
    let path = profile("restart", "()");
    let mut app = start(&path);
    key(&mut app, KeyCode::F2);
    key(&mut app, KeyCode::KeyC);
    click(&mut app, Action::OpenTables, 0.);
    click(&mut app, Action::Table(Choice::Select(1)), 0.);
    click(&mut app, Action::Table(Choice::Confirm), 0.);
    app.update();
    assert_eq!(app.world().resource::<Restarts>().0, 1);
    assert_eq!(active(&app), Finish::Kx11);
    assert_eq!(active(&start(&path)), Finish::Q8);
    assert_eq!(Settings::load(&path).cue(), CueKind::American);
    app.world_mut().trigger(RestartFailed);
    assert!(is_open(&app));
    key(&mut app, KeyCode::F2);
    assert!(!is_open(&app));
    assert_eq!(app.world().resource::<Restarts>().0, 1);
    fs::remove_file(path.with_extension("player.ron")).unwrap();
}

#[test]
fn invalid_profile_does_not_restart_or_apply_a_partial_change() {
    let path = profile("invalid", "bad profile");
    let mut app = start(&path);
    let original = app.world().resource::<Session>().setup().cloth.clone();
    for k in [
        KeyCode::F2,
        KeyCode::ArrowLeft,
        KeyCode::KeyT,
        KeyCode::ArrowRight,
        KeyCode::Enter,
    ] {
        key(&mut app, k);
    }
    assert!(is_open(&app));
    let settings = app.world().resource::<Settings>();
    assert!(settings.save_failed && settings.table_styles().is_empty());
    assert_eq!(app.world().resource::<Session>().setup().cloth, original);
    assert_ne!(settings.draft.as_ref().unwrap().cloth, original);
    assert_eq!(app.world().resource::<Restarts>().0, 0);
    let file = path.with_extension("player.ron");
    assert_eq!(fs::read_to_string(&file).unwrap(), "bad profile");
    fs::remove_file(file).unwrap();
}

#[test]
fn missing_save_directory_can_be_fixed_and_retried_without_losing_the_selection() {
    let dir = std::env::temp_dir().join(format!("pool-missing-{}", std::process::id()));
    let path = dir.join("custom.ron");
    let mut app = start(&path);
    assert_eq!(active(&app), Finish::Kx11);
    // Left from the first card wraps to the last installed style.
    let expected = table_set(&app).styles().last().unwrap().id.clone();
    assert_ne!(expected, "kx11");
    for k in [
        KeyCode::F2,
        KeyCode::KeyT,
        KeyCode::ArrowLeft,
        KeyCode::Enter,
    ] {
        key(&mut app, k);
    }
    assert!(is_open(&app));
    assert!(app.world().resource::<Settings>().save_failed);
    assert_eq!(app.world().resource::<Restarts>().0, 0);
    fs::create_dir(&dir).unwrap();
    key(&mut app, KeyCode::Enter);
    assert!(!is_open(&app));
    assert!(!app.world().resource::<Settings>().save_failed);
    assert_eq!(app.world().resource::<Restarts>().0, 1);
    assert_eq!(Settings::load(&path).table_styles()[ID], expected);
    assert_eq!(table_set(&start(&path)).active().id, expected);
    fs::remove_file(path.with_extension("player.ron")).unwrap();
    fs::remove_dir(dir).unwrap();
}

#[test]
fn duya_can_be_selected_reloaded_and_reset_without_changing_the_cue() {
    let path = profile("duya", "(cue: Break)");
    let mut app = start(&path);
    for k in [
        KeyCode::F2,
        KeyCode::KeyT,
        KeyCode::ArrowRight,
        KeyCode::ArrowRight,
        KeyCode::Enter,
    ] {
        key(&mut app, k);
    }
    assert_eq!(app.world().resource::<Restarts>().0, 1);
    assert_eq!(Settings::load(&path).table_styles()[ID], "duya");
    let mut reopened = start(&path);
    assert_eq!(active(&reopened), Finish::Duya);
    for k in [KeyCode::F2, KeyCode::KeyT, KeyCode::Home, KeyCode::F2] {
        key(&mut reopened, k);
    }
    assert_eq!(reopened.world().resource::<Restarts>().0, 0);
    assert_eq!(active(&reopened), Finish::Duya);
    assert_eq!(active(&start(&path)), Finish::Kx11);
    assert_eq!(Settings::load(&path).cue(), CueKind::Break);
    fs::remove_file(path.with_extension("player.ron")).unwrap();
}

#[test]
fn home_in_the_picker_restores_kx11_without_resetting_the_cue() {
    let path = profile(
        "home",
        r#"(cue: Break, table_styles: {"chinese-nine-foot": "q8"})"#,
    );
    let mut app = start(&path);
    assert_eq!(active(&app), Finish::Q8);
    for k in [KeyCode::F2, KeyCode::KeyT, KeyCode::Home, KeyCode::Enter] {
        key(&mut app, k);
    }
    assert_eq!(app.world().resource::<Restarts>().0, 1);
    assert_eq!(Settings::load(&path).cue(), CueKind::Break);
    assert_eq!(active(&start(&path)), Finish::Kx11);
    fs::remove_file(path.with_extension("player.ron")).unwrap();
}
