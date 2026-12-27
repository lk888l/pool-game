use super::*;
use KeyCode::*;
use billiards_game::Rack;

fn rack(p: &Player) -> Rack {
    p.app.world().resource::<Session>().current_rack().unwrap()
}

#[test]
fn snake_shortcuts_require_the_practice_page_on_each_visit() {
    let mut p = Player::new();
    let generation = |p: &Player| p.app.world().resource::<Session>().generation();
    let opening = generation(&p);
    p.key(KeyP);
    p.overview();
    for key in [Digit1, Digit2, Numpad1, Numpad2] {
        p.key(key);
    }
    p.frame(&[KeyH, KeyP], false, Vec2::ZERO);
    assert!(!p.controls().practice_racks);
    // Switching pages consumes the frame, even if a number arrives with P.
    p.frame(&[KeyP, Digit1], false, Vec2::ZERO);
    p.held_motion(Vec2::ZERO);
    assert!(p.controls().practice_racks);
    for key in [Digit8, Numpad9, Digit6, Numpad4] {
        p.key(key);
    }
    assert_eq!(generation(&p), opening);
    for (key, expected) in [
        (Digit1, Rack::SnakeHorizontal),
        (Digit2, Rack::SnakeVertical),
        (Numpad1, Rack::SnakeHorizontal),
        (Numpad2, Rack::SnakeVertical),
    ] {
        p.key(key);
        assert_eq!(rack(&p), expected);
        assert!(p.controls().overhead() && p.controls().practice_racks);
    }
    let vertical = generation(&p);
    p.key(KeyO);
    p.overview();
    p.key(Digit1);
    assert!(!p.controls().practice_racks);
    assert_eq!(generation(&p), vertical);
    p.key(Digit9);
    assert_eq!(rack(&p), Rack::Nine);
}

#[test]
fn hidden_rack_buttons_cannot_receive_clicks() {
    let mut p = Player::new();
    p.overview();
    // Simulate stale hover data on the other page as well as a visible button.
    for item in [Rack::SnakeHorizontal, Rack::Four] {
        p.app.world_mut().spawn((
            crate::hud::RackButton(item),
            bevy::ui::RelativeCursorPosition {
                cursor_over: true,
                normalized: Some(Vec2::ZERO),
            },
        ));
    }
    p.frame(&[], true, Vec2::ZERO);
    assert_eq!(rack(&p), Rack::Four);
    p.key(KeyP);
    assert_eq!(rack(&p), Rack::Four);
    p.frame(&[], true, Vec2::ZERO);
    assert_eq!(rack(&p), Rack::SnakeHorizontal);
    p.key(KeyP);
    assert_eq!(rack(&p), Rack::SnakeHorizontal);
    p.frame(&[], true, Vec2::ZERO);
    assert_eq!(rack(&p), Rack::Four);
}

#[test]
fn edited_snake_can_be_reracked_replayed_and_retried_after_switching_sets() {
    let mut p = Player::new();
    p.overview();
    p.key(KeyP);
    p.key(Digit2);
    let initial = p.ball("15");
    let target = Point::new(0.55, 0.25);
    p.point_at(initial, true);
    p.point_at(target, true);
    p.point_at(target, false);
    assert!((p.ball("15") - target).length() < 1e-5);
    p.key(Digit2);
    assert_eq!(p.ball("15"), initial);
    let cue = p.ball("cue");
    let yaw = p.controls().yaw;
    p.key(KeyT);
    p.key(KeyP);
    p.key(Digit1);
    assert!(p.controls().practice_racks);
    assert_eq!(rack(&p), Rack::SnakeVertical);
    p.settle();
    p.key(KeyP);
    p.key(Digit4);
    assert_eq!(rack(&p), Rack::Four);
    p.key(KeyR);
    let (clip, _) = p.app.world().resource::<Replay>().active().unwrap();
    assert_eq!(clip.rack_template(0.), None);
    assert_eq!(clip.pose("15", 0.).unwrap().position.z, initial.z);
    p.key(KeyR);
    p.key(F1);
    assert_eq!(rack(&p), Rack::SnakeVertical);
    assert_eq!(p.ball("cue"), cue);
    assert_eq!(p.ball("15"), initial);
    assert_eq!(p.controls().yaw, yaw);
    assert!(!p.controls().overview);
}
