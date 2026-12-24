use super::*;
use KeyCode::*;

fn after_soft_shot() -> Player {
    let mut p = Player::position_play();
    p.push(200.);
    p.frame(&[], false, Vec2::ZERO);
    p.settle();
    p
}

#[test]
fn replay_can_open_before_the_next_shots_first_fixed_step() {
    use bevy::time::TimeUpdateStrategy::ManualDuration;
    use std::time::Duration;

    let mut p = after_soft_shot();
    let first = p.clip().impact;
    let release = p.clip().cue_release();
    p.frame(&[KeyS], false, Vec2::Y * 20.);
    p.app.insert_resource(ManualDuration(Duration::ZERO));
    p.held_motion(-Vec2::Y * 20.);
    let second = p.controls().last_shot.unwrap();
    assert_ne!(first.shot, second);
    assert!(
        p.app
            .world()
            .resource::<Session>()
            .active_report()
            .is_none()
    );
    p.app
        .world_mut()
        .resource_mut::<Messages<CueImpact>>()
        .clear();
    p.key(KeyR);
    let playing = |p: &Player| {
        let (clip, _) = p.app.world().resource::<Replay>().active().unwrap();
        assert_eq!(clip.impact, first);
        assert_eq!(clip.cue_release(), release);
    };
    playing(&p);
    p.app
        .insert_resource(ManualDuration(Duration::from_millis(20)));
    p.frame(&[], false, Vec2::ZERO);
    playing(&p);
    assert_eq!(p.clip().impact.shot, second);
    assert_eq!(p.clip().cue_release(), Some(0.));
    assert!(p.app.world().resource::<Messages<CueImpact>>().is_empty());

    p.reset_layout();
    p.key(KeyR);
    let replay = p.app.world().resource::<Replay>();
    assert!(replay.active().is_none() && replay.notice > 0.);
}

#[test]
fn replay_stays_on_the_first_shot_while_a_live_scratch_settles() {
    let mut p = after_soft_shot();
    let first = p.clip().impact;
    let end = p.clip().pose("cue", p.clip().duration()).unwrap();
    let release = p.clip().cue_release().unwrap();

    let world = p.app.world_mut();
    assert!(
        world
            .resource_mut::<SimState>()
            .place_ball("cue", Point::default())
    );
    world.resource_mut::<Controls>().yaw = std::f32::consts::FRAC_PI_2;
    p.key(KeyT);
    let second = p.clip().impact;
    assert_ne!(first, second);
    let live = p.ball("cue");
    p.key(KeyR);
    let (clip, player) = p.app.world().resource::<Replay>().active().unwrap();
    assert_eq!(clip.impact, first);
    assert_eq!(player.time, 0.);
    assert_eq!(clip.cue_release(), Some(release));
    p.key(KeyR);
    assert!(p.app.world().resource::<Replay>().active().is_none());
    assert!(p.ball("cue").z > live.z);
    assert_eq!(
        p.app.world().resource::<Session>().phase(),
        SessionPhase::InMotion
    );

    p.key(KeyR);
    p.key(Space);
    p.settle();
    p.frame(&[], false, Vec2::ZERO);
    let world = p.app.world();
    let (clip, player) = world.resource::<Replay>().active().unwrap();
    assert!(player.paused && player.time == 0.);
    assert_eq!(clip.impact, first);
    assert_eq!(clip.pose("cue", clip.duration()), Some(end));
    assert!(clip.pots.is_empty());
    assert_eq!(
        world.resource::<Session>().last_report().unwrap().command,
        second.shot
    );
    assert_eq!(p.ball("cue"), Point::default());

    p.key(Escape);
    assert!(p.app.world().resource::<Replay>().active().is_none());
    assert_eq!(p.ball("cue"), Point::default());
    p.key(KeyR);
    p.key(KeyF);
    let (clip, player) = p.app.world().resource::<Replay>().active().unwrap();
    assert_eq!(clip.impact, second);
    assert_eq!(clip.pots.len(), 1);
    assert_eq!(player.speed, 0.25);
    assert!(clip.pose("cue", clip.duration()).unwrap().position.y < -0.24);
}

#[test]
fn only_the_replayed_shot_sounds_while_live_contacts_are_recorded() {
    let mut p = after_soft_shot();
    let first = p.clip().impact;
    let strike = p.clip().strike_time();
    p.key(KeyT);
    p.key(KeyR);
    let world = p.app.world_mut();
    world.resource_mut::<Messages<CueImpact>>().clear();
    world.resource_mut::<Messages<TableImpact>>().clear();
    world.resource_mut::<Replay>().player.as_mut().unwrap().time = strike - 0.01;
    p.frame(&[], false, Vec2::ZERO);
    let mut sounds = p.app.world_mut().resource_mut::<Messages<CueImpact>>();
    assert_eq!(sounds.drain().collect::<Vec<_>>(), [first]);

    // Run fixed steps without frame-level message cleanup so a stray sound cannot expire.
    p.key(Space);
    p.settle();
    let world = p.app.world();
    let report = world.resource::<Session>().last_report().unwrap();
    assert!(!report.impacts.is_empty());
    assert_eq!(p.clip().contacts, report.impacts);
    assert!(world.resource::<Messages<TableImpact>>().is_empty());
}
