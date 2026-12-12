//! Planar launch with three-axis spin. The ball stays on the cloth even though
//! the shaft is slightly elevated to clear the rail.
use bevy::prelude::*;
use bevy_rapier3d::prelude::Velocity;
use billiards_domain::{CUE_SLOPE, ShotCommand};

/// Alciatore TP A-31, as in pooltool's stick_ball/squirt model. All cues have
/// the same nominal effective end mass (1/30 of the ball mass). Right english
/// deflects the ball left, i.e. a positive rotation around world Y.
fn squirt_angle(side: f32) -> f32 {
    const MASS_RATIO: f32 = 30.0;
    let depth_sq = 1.0 - side * side;
    (2.5 * side * depth_sq.sqrt()).atan2(1.0 + MASS_RATIO + 2.5 * depth_sq)
}

pub(super) fn launch(shot: ShotCommand, radius: f32, max_speed: f32) -> Option<Velocity> {
    if !shot.is_valid() {
        return None;
    }
    let d = shot.direction;
    let forward = Vec3::new(d.x, 0., d.z).try_normalize()?;
    let speed = shot.speed_mps.min(max_speed);
    let tip = shot.tip;
    let angle = squirt_angle(tip.side) * shot.squirt_scale;
    let (sin, cos) = angle.sin_cos();
    let right = forward.cross(Vec3::Y);

    // Torque is about the original shaft line. For a solid sphere, I = 2mR²/5.
    // The horizontal component of the impulse is m * speed, so the full
    // impulse is larger by sec(elevation). Off-axis contact on a tilted cue
    // introduces a small spin about 'forward'. Cloth slip then curves the path
    // back towards the tip side, with no artificial lateral force during roll.
    let roll = Vec3::Y.cross(forward) * (tip.height * CUE_SLOPE.hypot(1.0));
    let side = (Vec3::Y + forward * CUE_SLOPE) * tip.side;
    Some(Velocity {
        linear: (forward * cos - right * sin) * speed,
        angular: (roll + side) * (2.5 * speed / radius),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use billiards_domain::{CueTipOffset, Point};

    #[test]
    fn launch_respects_the_players_frame_and_separates_squirt_from_spin() {
        let r = 0.028575;
        let shot = ShotCommand::centered(Point::new(0., 3.), 2.);
        let center = launch(shot, r, 5.).unwrap();
        assert_eq!(center.linear, 2. * Vec3::Z);
        assert_eq!(center.angular, Vec3::ZERO);
        for sign in [-1., 1.] {
            let shot = ShotCommand {
                tip: CueTipOffset {
                    side: sign * 0.5,
                    height: 0.,
                },
                ..shot
            };
            let v = launch(shot, r, 5.).unwrap();
            let angle = v.linear.x.atan2(v.linear.z).to_degrees();
            assert!((angle - sign * 1.886).abs() < 0.001);
            assert!((v.linear.length() - 2.).abs() < 1e-6);
            assert!((v.angular.y * r - sign * 2.5).abs() < 1e-5);
            assert!((v.angular.z - v.angular.y * CUE_SLOPE).abs() < 1e-5);
            let straight = launch(
                ShotCommand {
                    squirt_scale: 0.,
                    ..shot
                },
                r,
                5.,
            )
            .unwrap();
            assert_eq!(straight.angular, v.angular);
            assert_eq!(straight.linear, center.linear);
            let mixed = launch(
                ShotCommand {
                    tip: CueTipOffset {
                        side: 0.3,
                        height: sign * 0.4,
                    },
                    ..shot
                },
                r,
                5.,
            )
            .unwrap();
            assert!(mixed.angular.y > 0. && mixed.angular.x * sign > 0.);
        }
    }
}
