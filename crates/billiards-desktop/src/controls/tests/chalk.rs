use super::*;
use KeyCode::*;

fn powder(p: &Player, cue: CueKind, tip: CueTipOffset) -> f32 {
    p.app.world().resource::<Chalk>().face(cue).coverage(tip)
}

#[test]
fn repeat_at_the_same_contact_reduces_real_spin_and_g_restores_the_original_shot() {
    let mut p = Player::position_play();
    p.load_profile("(cue_speeds_mps: {Chinese: 0.6})");
    // Compare angular velocities after the same number of fixed ticks.
    let step = p.app.world().resource::<Time<Fixed>>().timestep();
    p.app
        .insert_resource(bevy::time::TimeUpdateStrategy::ManualDuration(step * 5));
    p.frame(&[KeyE], false, Vec2::new(96., -80.));
    p.frame(&[], false, Vec2::ZERO);
    let tip = p.controls().tip();
    let cue = CueKind::Chinese;
    let spin = |p: &Player| p.app.world().resource::<SimState>().balls["cue"].angular_velocity;
    p.key(KeyT);
    let full = p.clip().impact.shot;
    let initial = spin(&p);
    assert_eq!(full.tip_grip, 1.);
    let remaining = powder(&p, cue, tip);
    assert!(remaining < 1.);
    p.settle();
    p.key(F1);
    assert_eq!(p.controls().tip(), tip);
    assert_eq!(powder(&p, cue, tip), remaining);
    p.key(KeyT);
    let second = p.clip().impact.shot;
    assert_eq!(
        second,
        ShotCommand {
            tip_grip: 0.4 + 0.6 * remaining,
            ..full
        }
    );
    assert!(spin(&p)[1].abs() < initial[1].abs());
    assert!(powder(&p, cue, tip) < remaining);

    p.settle();
    p.key(F1);
    let address = p.cue_pose();
    p.key(KeyG);
    assert_eq!(p.cue_pose(), address);
    assert_eq!(powder(&p, cue, tip), 1.);
    p.key(KeyT);
    assert_eq!(p.clip().impact.shot, full);
    assert_eq!(spin(&p), initial);
}

#[test]
fn chalking_during_a_tip_edit_keeps_the_aim_and_replenishes_the_whole_face() {
    let mut p = Player::position_play();
    p.load_profile("(aim: (smoothing_ms: 0.))");
    let offset = Vec2::new(86., -72.);
    let mut tips = Vec::new();
    for delta in [offset, -offset] {
        p.frame(&[KeyE], false, delta);
        tips.push(p.controls().tip());
        p.key(KeyT);
        assert_eq!(p.clip().impact.shot.tip_grip, 1.);
        p.reset_layout();
    }
    let worn = |p: &Player| {
        tips.iter()
            .map(|&t| powder(p, CueKind::Chinese, t))
            .collect::<Vec<_>>()
    };
    let before = worn(&p);
    assert!(before.iter().all(|v| *v < 1.));
    p.key(F2);
    p.key(KeyG);
    p.key(Escape);
    assert_eq!(worn(&p), before);

    p.frame(&[KeyE], false, offset);
    p.frame(&[KeyE, KeyG], false, Vec2::ZERO);
    assert!(p.controls().adjusting_tip());
    assert_eq!(p.controls().tip(), tips[0]);
    assert_eq!(worn(&p), [1., 1.]);
    p.key(KeyT);
    assert_eq!(p.clip().impact.shot.tip, tips[0]);
    assert_eq!(p.clip().impact.shot.tip_grip, 1.);
}

#[test]
fn only_a_live_contact_consumes_chalk_even_when_replaying_or_cancelling() {
    use bevy::time::TimeUpdateStrategy::ManualDuration;
    use std::time::Duration;

    let mut p = Player::position_play();
    let remaining = |p: &Player| powder(p, CueKind::Chinese, CueTipOffset::CENTER);
    p.frame(&[KeyS], false, Vec2::Y * 40.);
    p.frame(&[], false, Vec2::ZERO);
    assert_eq!(remaining(&p), 1.);
    p.app.insert_resource(ManualDuration(Duration::ZERO));
    p.key(KeyT);
    assert_eq!(remaining(&p), 1.);
    p.reset_layout();
    p.app
        .insert_resource(ManualDuration(Duration::from_millis(20)));
    p.frame(&[], false, Vec2::ZERO);
    assert_eq!(remaining(&p), 1.);

    p.push(400.);
    let first = remaining(&p);
    assert!(first < 1.);
    p.frame(&[], false, Vec2::ZERO);
    p.settle();
    assert_eq!(remaining(&p), first);
    p.key(KeyR);
    p.key(KeyG);
    for _ in 0..40 {
        p.frame(&[], false, Vec2::ZERO);
    }
    assert_eq!(remaining(&p), first);
    p.key(KeyR);
    p.key(KeyG);
    assert_eq!(remaining(&p), 1.);
    let clip = p.clip();
    assert_eq!(clip.chalk_at(0.).coverage(clip.impact.shot.tip), 1.);
    assert_eq!(
        clip.chalk_at(clip.strike_time())
            .coverage(clip.impact.shot.tip),
        first
    );
}

#[test]
fn a_borrowed_break_cue_uses_its_own_chalk_and_can_be_refilled_while_balls_roll() {
    let mut p = Player::new();
    p.overview();
    p.frame(&[KeyB, ShiftLeft, KeyT], false, Vec2::ZERO);
    let tip = p.clip().impact.shot.tip;
    let ordinary = CueKind::Chinese;
    let borrowed = CueKind::Break;
    assert_eq!(powder(&p, ordinary, tip), 1.);
    assert!(powder(&p, borrowed, tip) < 1.);
    p.key(KeyG);
    assert_eq!(powder(&p, borrowed, tip), 1.);
    assert!(p.clip().chalk_at(p.clip().strike_time()).coverage(tip) < 1.);
}

#[test]
fn a_rail_correction_wears_the_shown_contact_instead_of_the_requested_draw() {
    let mut p = Player::position_play();
    let world = p.app.world_mut();
    let table = &world.resource::<Session>().setup().table;
    let rail = Point::new(table.ball_radius_m - 0.5 * table.length_m, 0.);
    assert!(world.resource_mut::<SimState>().place_ball("cue", rail));
    p.frame(&[KeyE], false, Vec2::Y * 112.);
    p.frame(&[], false, Vec2::ZERO);
    let requested = p.controls().requested().tip;
    let actual = p.controls().tip();
    assert!(requested.height < 0. && actual.height > 0.);
    p.push(700.);
    assert_eq!(p.clip().impact.shot.tip, actual);
    assert_eq!(powder(&p, CueKind::Chinese, requested), 1.);
    assert!(powder(&p, CueKind::Chinese, actual) < 1.);
}
