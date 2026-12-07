use bevy::prelude::*;
use bevy_rapier3d::prelude::Velocity;
use billiards_domain::ClothSpec;

const G: f32 = 9.81;
// pooltool's pool-ball calibration uses μ_spin/R = 4/9 m⁻¹. The corresponding
// spin deceleration 5 μ_spin g / (2 R) is 10.9 rad/s² for g = 9.81 m/s².
// https://pooltool.readthedocs.io/en/stable/_modules/pooltool/objects/ball/params.html
// https://ekiefl.github.io/2020/04/24/pooltool-theory/#case-2-spinning
const SPIN_DECEL: f32 = 2.5 * (4.0 / 9.0) * G;

/// Apply cloth traction at the contact point of a homogeneous sphere (I = 2mR²/5).
/// Only the elapsed part of a tick spent sliding receives sliding friction.
pub(crate) fn advance(velocity: &mut Velocity, radius: f32, cloth: &ClothSpec, dt: f32) {
    // Torsional friction acts about the table normal during sliding, rolling and
    // spinning in place. Vertical spin does not contribute to contact-point slip.
    let spin = velocity.angular.y;
    let remaining_spin = (spin.abs() - SPIN_DECEL * dt).max(0.0).copysign(spin);
    velocity.angular.y = remaining_spin;
    let contact_arm = Vec3::NEG_Y * radius;
    let slip = velocity.linear + velocity.angular.cross(contact_arm);
    let slip_speed = slip.length();
    let slide_accel = cloth.slide_friction * G;
    let mut rolling_time = dt;
    if slip_speed > 1.0e-6 {
        if slide_accel == 0.0 {
            return;
        }
        let time_to_roll = (2.0 / 7.0) * slip_speed / slide_accel;
        let sliding_time = dt.min(time_to_roll);
        let delta_v = -slip * (slide_accel * sliding_time / slip_speed);
        velocity.linear += delta_v;
        velocity.angular += contact_arm.cross(delta_v) * (2.5 / radius.powi(2));
        if time_to_roll > dt {
            return;
        }
        rolling_time -= sliding_time;
    }

    let speed = velocity.linear.length();
    if speed > 0.0 {
        let remaining_speed = (speed - cloth.roll_friction * G * rolling_time).max(0.0);
        velocity.linear *= remaining_speed / speed;
    }
    velocity.angular = Vec3::Y.cross(velocity.linear) / radius + Vec3::Y * remaining_spin;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vertical_spin_survives_rolling_and_decays_to_rest_in_either_direction() {
        let cloth = ClothSpec {
            id: "test".into(),
            slide_friction: 0.2,
            roll_friction: 0.01,
            ball_restitution: 0.95,
            rail_restitution: 0.85,
            max_speed_mps: 5.0,
        };
        let radius = 0.028575;
        for spin in [-12.0_f32, 12.0] {
            let linear = Vec3::X * 0.05;
            let mut velocity = Velocity {
                linear,
                angular: Vec3::Y.cross(linear) / radius + Vec3::Y * spin,
            };
            advance(&mut velocity, radius, &cloth, crate::DT);
            let expected = (12.0 - 10.9 * crate::DT).copysign(spin);
            assert!((velocity.angular.y - expected).abs() < 1.0e-5);
            assert!(
                (velocity.linear + velocity.angular.cross(Vec3::NEG_Y * radius)).length() < 1.0e-6
            );
            for _ in 1..150 {
                advance(&mut velocity, radius, &cloth, crate::DT);
            }
            assert_eq!(velocity.linear, Vec3::ZERO);
            assert!(velocity.angular.y * spin > 0.0);
            for _ in 150..300 {
                advance(&mut velocity, radius, &cloth, crate::DT);
            }
            assert_eq!(velocity.angular, Vec3::ZERO);
        }
    }
}
