//! Stick impulse in the player's frame, followed by the slate reaction.
use bevy::prelude::*;
use bevy_rapier3d::prelude::Velocity;
use billiards_domain::{ClothSpec, ShotCommand};

/// Velocity immediately after the hit, including the initial bed impulse.
pub fn launch_velocity(shot: ShotCommand, radius: f32, cloth: &ClothSpec) -> Option<Velocity> {
    let mut v = launch(shot, radius, cloth.max_speed_mps)?;
    if v.linear.y < 0. {
        super::flight::bounce(&mut v, radius, cloth);
    }
    Some(v)
}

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
    // Keep total input speed fixed as the shaft rises. The two spin axes
    // are perpendicular to the shaft, including on a steep jump shot.
    let (down, run) = shot.elevation_rad.sin_cos();
    let roll = Vec3::Y.cross(forward) * tip.height;
    let side = (Vec3::Y * run + forward * down) * tip.side;
    Some(Velocity {
        linear: ((forward * cos - right * sin) * run - Vec3::Y * down) * speed,
        // Grip acts on the torque from the tip, before any slate impulse.
        angular: (roll + side) * (2.5 * speed / radius) * shot.tip_grip,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use billiards_domain::{CUE_SLOPE, CueTipOffset, Point};

    #[test]
    fn grip_scales_both_spin_axes_without_changing_speed_or_squirt() {
        for elevation_rad in [0., 0.5, billiards_domain::MAX_ELEVATION_RAD] {
            for (side, height) in [(0., 0.), (0.5, 0.), (0., -0.5), (-0.3, 0.4)] {
                let shot = ShotCommand {
                    tip: CueTipOffset { side, height },
                    elevation_rad,
                    ..ShotCommand::centered(Point::new(0.8, 0.6), 2.)
                };
                assert_eq!(shot.tip_grip, 1.);
                let full = launch(shot, 0.028575, 5.).unwrap();
                for tip_grip in [0., 0.4, 0.7] {
                    let worn = launch(ShotCommand { tip_grip, ..shot }, 0.028575, 5.).unwrap();
                    assert_eq!(worn.linear, full.linear);
                    assert_eq!(worn.angular, full.angular * tip_grip);
                }
            }
        }
    }

    #[test]
    fn launch_respects_the_players_frame_and_separates_squirt_from_spin() {
        let r = 0.028575;
        let shot = ShotCommand::centered(Point::new(0., 3.), 2.);
        let center = launch(shot, r, 5.).unwrap();
        assert_eq!(
            center.linear,
            2. * (Vec3::Z * shot.elevation_rad.cos() - Vec3::Y * shot.elevation_rad.sin())
        );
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
            assert!((v.angular.y * r - sign * 2.5 * shot.elevation_rad.cos()).abs() < 1e-5);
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
