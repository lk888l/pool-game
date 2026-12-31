use super::*;
use KeyCode::*;

fn active(p: &Player) -> Option<Scope> {
    let world = p.app.world();
    p.controls().active_guide(
        world.resource(),
        world.resource(),
        world.resource(),
        world.resource(),
    )
}

fn preview(p: &Player) -> ShotCommand {
    let world = p.app.world();
    p.controls().guide_shot(
        world.resource::<Session>().setup(),
        world.resource(),
        world.resource(),
    )
}

#[test]
fn l_cycles_in_both_views_and_only_lasts_for_this_run() {
    let mut p = Player::new();
    assert_eq!(active(&p), None);
    p.key(KeyL);
    assert_eq!(active(&p), Some(Scope::First));
    p.overview();
    p.key(KeyL);
    assert_eq!(active(&p), Some(Scope::All));
    p.key(F3);
    p.reset_layout();
    assert_eq!(active(&p), Some(Scope::All));
    p.key(KeyL);
    assert_eq!(active(&p), None);
    p.key(KeyL);
    assert_eq!(active(&p), Some(Scope::First));
    assert_eq!(Player::new().controls().guide, None);
}

#[test]
fn placing_configuring_playing_and_replaying_hide_the_preview() {
    let mut p = Player::position_play();
    p.key(KeyL);
    p.key(KeyM);
    assert_eq!(active(&p), None);
    p.frame(&[], false, Vec2::ZERO);
    assert_eq!(active(&p), Some(Scope::First));
    p.key(F2);
    p.key(KeyL);
    assert_eq!(active(&p), None);
    p.key(Escape);
    p.frame(&[], false, Vec2::ZERO);
    assert_eq!(active(&p), Some(Scope::First));
    p.key(KeyT);
    assert_eq!(active(&p), None);
    assert_eq!(p.controls().last_shot.unwrap().speed_mps, 2.);
    p.key(KeyL);
    p.settle();
    for _ in 0..25 {
        p.frame(&[], false, Vec2::ZERO);
    }
    assert_eq!(active(&p), Some(Scope::First));
    p.key(KeyR);
    p.key(KeyL);
    assert_eq!(active(&p), None);
    p.key(KeyR);
    assert_eq!(active(&p), Some(Scope::First));
}

#[test]
fn half_limit_is_independent_of_draw_and_uses_live_cue_and_cloth() {
    let mut p = Player::position_play();
    p.key(KeyL);
    assert_eq!(preview(&p).speed_mps, 3.25);
    p.key(KeyB);
    p.frame(&[], false, Vec2::ZERO);
    assert_eq!(preview(&p).speed_mps, 6.);
    p.load_profile("(cue: American, cue_speeds_mps: {American: 5.})");
    p.key(KeyL);
    let expected = preview(&p);
    assert_eq!(expected.speed_mps, 2.5);
    p.frame(&[KeyS], false, Vec2::Y * 60.);
    p.held_motion(Vec2::Y * 120.);
    assert_eq!(preview(&p), expected);
    let world = p.app.world();
    let mut setup = world.resource::<Session>().setup().clone();
    setup.cloth.max_speed_mps = 3.5;
    let slower = p
        .controls()
        .guide_shot(&setup, world.resource(), world.resource());
    assert_eq!(slower.speed_mps, 1.75);
}

#[test]
fn uses_resolved_contact_side_spin_elevation_and_chalk_without_wearing_it() {
    let mut p = Player::new();
    p.load_profile("(aim: (side_spin_mode: BridgePivot, squirt_scale: 1.3))");
    let table = &p.app.world().resource::<Session>().setup().table;
    let mass = table.ball_mass_kg;
    let at = Point::new(table.ball_radius_m - 0.5 * table.length_m, 0.);
    assert!(
        p.app
            .world_mut()
            .resource_mut::<SimState>()
            .place_ball("cue", at)
    );
    p.frame(&[KeyE], false, Vec2::new(64., 96.));
    p.frame(&[], false, Vec2::ZERO);
    assert!(p.controls().auto_adjusted());
    let unworn = preview(&p);
    let cue = CueKind::Snooker;
    let [_, worn] = p
        .app
        .world_mut()
        .resource_mut::<Chalk>()
        .strike(cue, unworn);
    p.key(KeyL);
    let shot = preview(&p);
    assert!(shot.tip_grip < unworn.tip_grip);
    assert!(p.app.world().resource::<Chalk>().face(cue).unchanged(&worn));
    assert_ne!(shot.direction.z, 0.);
    assert_eq!(shot.squirt_scale, 1.3);
    assert_eq!(shot.tip, p.controls().tip());
    assert_eq!(shot.elevation_rad, p.controls().cue_angle());
    assert_eq!(
        shot.speed_mps,
        3.25 * shot.tip.speed_factor_for_cue(mass, cue.mass_kg())
    );
    p.key(KeyT);
    let actual = p.controls().last_shot.unwrap();
    assert_eq!(
        actual,
        ShotCommand {
            speed_mps: 2.,
            ..shot.normalized().unwrap()
        }
    );
}
