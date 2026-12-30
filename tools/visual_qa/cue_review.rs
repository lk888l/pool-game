// Reproduce the player's low view into the north windows. The benchmark uses
// exactly the same free-play pose, without screenshot readback or input timing.
fn cue_review(
    mut review: ResMut<Review>,
    mut controls: ResMut<controls::Controls>,
    mut settings: ResMut<crate::settings::Settings>,
    mut keys: ResMut<ButtonInput<KeyCode>>,
    mut motion: ResMut<AccumulatedMouseMotion>,
    mut commands: Commands,
    mut exit: MessageWriter<AppExit>,
) {
    use crate::camera::{DEFAULT_ELEVATION, DEFAULT_ZOOM, MIN_ZOOM};
    use crate::settings::CueKind;
    use KeyCode::*;
    const WINDOW: f32 = -87.6_f32.to_radians();
    const LOW: f32 = 0.12;

    if !review.full_size || !matches!(review.mode.as_str(), "cue-finish" | "benchcue") {
        return;
    }
    // Compare the same playable designs across current and historical builds.
    #[cfg(feature = "review-playable-cues")]
    let cues = CueKind::PLAYABLE;
    #[cfg(not(feature = "review-playable-cues"))]
    let cues = [
        CueKind::Snooker,
        CueKind::American,
        CueKind::Break,
        CueKind::Jump,
    ];
    let select = |settings: &mut crate::settings::Settings, cue| {
        #[cfg(feature = "review-playable-cues")]
        settings.restore_cue(cue);
        #[cfg(not(feature = "review-playable-cues"))]
        settings.restore_cue(cue, false);
    };
    if settings.cue() != CueKind::Break && matches!(review.stage, Stage::Load) {
        select(&mut settings, CueKind::Break);
    }
    controls.yaw = WINDOW;
    controls.elevation = LOW;
    controls.zoom = DEFAULT_ZOOM;
    if review.mode == "benchcue" || review.elapsed < 8. {
        return;
    }

    const VIEWS: [(&str, f32, f32, f32); 7] = [
        ("window", WINDOW, LOW, DEFAULT_ZOOM),
        ("away", -WINDOW, LOW, DEFAULT_ZOOM),
        ("oblique", -55_f32.to_radians(), LOW, DEFAULT_ZOOM),
        ("address", 0., DEFAULT_ELEVATION, DEFAULT_ZOOM),
        ("close", WINDOW, DEFAULT_ELEVATION, 1.5),
        ("lamp", 0., 48_f32.to_radians(), DEFAULT_ZOOM),
        ("high", 0., 1.12, DEFAULT_ZOOM),
    ];
    // Compare the first frame after a cue switch with the settled material.
    const HOLD: usize = 12;
    let stills = VIEWS.len() * HOLD;
    // Sample both sides of the 1x transition from dolly to optical zoom.
    const ZOOM_STEPS: usize = 63;
    let per_cue = stills + if review.quick { 0 } else { 360 + ZOOM_STEPS };
    let i = review.snapshots;
    if let Some(&kind) = cues.get(i / per_cue) {
        review.stage = Stage::Aim;
        let j = i % per_cue;
        if j == 0 {
            select(&mut settings, kind);
            frame(&mut commands, &review, format!("cue-{kind:?}-switch"));
        }
        if j < stills {
            let (view, yaw, elevation, zoom) = VIEWS[j / HOLD];
            controls.yaw = yaw;
            controls.elevation = elevation;
            controls.zoom = zoom;
            if (j + 1).is_multiple_of(HOLD) {
                assert_eq!(settings.cue(), kind);
                assert!(!controls.blocked());
                frame(&mut commands, &review, format!("cue-{kind:?}-{view}"));
            }
        } else {
            // Keep only a strip inside the front shaft. Saving whole frames at
            // one-degree intervals for every cue would take over 10 GiB.
            let step = j - stills;
            if step < 360 {
                controls.yaw = (step as f32 - 180.).to_radians();
            } else {
                controls.zoom = MIN_ZOOM + (step - 360) as f32 * 0.025;
            }
            let path = review.output.join(format!("cue-{kind:?}-{step:03}.strip"));
            commands.spawn(Screenshot::primary_window()).observe(
                move |shot: On<ScreenshotCaptured>| {
                    let img = shot.image.clone().try_into_dynamic().unwrap();
                    assert_eq!((img.width(), img.height()), (1920, 1080));
                    let shaft = img.crop_imm(955, 555, 10, 44).into_rgb8();
                    fs::write(&path, shaft.as_raw()).unwrap();
                },
            );
        }
    } else {
        // Exercise the real angle and stroke inputs after the sweep.
        review.stage = Stage::Backswing;
        controls.yaw = std::f32::consts::PI;
        match i - cues.len() * per_cue {
            0 => {
                commands.insert_resource(bevy::time::TimeUpdateStrategy::ManualDuration(
                    std::time::Duration::from_millis(20),
                ));
                select(&mut settings, CueKind::Snooker);
                keys.press(KeyB);
                motion.delta.y = -400.;
            }
            1 => keys.release(KeyB),
            12 => {
                assert!((controls.cue_angle() - billiards_domain::MAX_ELEVATION_RAD).abs() < 1e-5);
                frame(&mut commands, &review, "cue-raised".into());
            }
            13..=17 => {
                keys.press(KeyS);
                motion.delta.y = 55.;
            }
            18 => {
                assert!(controls.cue_gap() > 0.1);
                frame(&mut commands, &review, "cue-draw".into());
            }
            19..=23 => motion.delta.y = -65.,
            24 => {
                assert!(controls.last_shot.is_some());
                frame(&mut commands, &review, "cue-strike".into());
            }
            25.. => {
                if review.output.join("cue-strike.rgba").is_file() {
                    exit.write(AppExit::Success);
                }
                return;
            }
            _ => {}
        }
    }
    review.snapshots += 1;
}
