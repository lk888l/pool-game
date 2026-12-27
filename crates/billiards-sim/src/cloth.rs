use bevy::prelude::*;
use bevy_rapier3d::prelude::Velocity;
use billiards_domain::ClothSpec;

const G: f32 = super::GRAVITY;

/// Below this rolling speed, wool pile indentation increases rolling drag
/// smoothly so a solid ball settles decisively into the baize instead of
/// drifting linearly to a stop.
pub const NAP_SETTLE_MPS: f64 = 0.22;
pub const NAP_SETTLE_GAIN: f64 = 0.65;

/// Instantaneous rolling deceleration in m/s², shared between the analytic
/// free-motion step and the microstepped contact traction loop.
pub(crate) fn roll_decel_f64(cloth: &ClothSpec, speed: f64) -> f64 {
    let base = cloth.roll_friction as f64 * G as f64;
    if speed >= NAP_SETTLE_MPS {
        return base;
    }
    let u = 1.0 - (speed.max(0.0) / NAP_SETTLE_MPS);
    base * (1.0 + NAP_SETTLE_GAIN * u * u)
}

/// Apply cloth traction at the contact point of a homogeneous sphere (I = 2mR²/5).
/// Only the elapsed part of a tick spent sliding receives sliding friction.
/// Store the final velocities and return the time averages for the swept
/// motion, plus whether the ball is still sliding at the end of the tick.
pub(crate) fn advance(
    velocity: &mut Velocity,
    radius: f32,
    cloth: &ClothSpec,
    dt: f32,
    after_rail: bool,
) -> (Velocity, bool) {
    if dt <= 0. {
        return (*velocity, false);
    }
    // Torsional friction acts about the table normal during sliding, rolling and
    // spinning in place. Vertical spin does not contribute to contact-point slip.
    let spin = velocity.angular.y;
    let remaining_spin = (spin.abs() - cloth.spin_decel_rad_s2 * dt)
        .max(0.0)
        .copysign(spin);
    velocity.angular.y = remaining_spin;
    let spin_time = dt.min(spin.abs() / cloth.spin_decel_rad_s2);
    let spin_mean = (spin + remaining_spin) * (0.5 * spin_time / dt);
    let mut mean = Velocity::zero();
    mean.angular.y = spin_mean;
    let contact_arm = Vec3::NEG_Y * radius;
    let slip = velocity.linear + velocity.angular.cross(contact_arm);
    let slip_speed = slip.length();
    let mut rolling_time = dt;
    if slip_speed > 1.0e-6 {
        // A rebound can reverse travel while the ball still spins the old way.
        // Scale the shared impulse so translation and roll reach no-slip together.
        let scale = if after_rail {
            cloth.rail_roll_loss_scale
        } else {
            1.0
        };
        let slide_accel = cloth.slide_friction * G * scale;
        let time_to_roll = (2.0 / 7.0) * slip_speed / slide_accel;
        let sliding_time = dt.min(time_to_roll);
        let delta_v = -slip * (slide_accel * sliding_time / slip_speed);
        let delta_w = contact_arm.cross(delta_v) * (2.5 / radius.powi(2));
        let fraction = sliding_time / dt;
        mean.linear = (velocity.linear + 0.5 * delta_v) * fraction;
        mean.angular += (velocity.angular.with_y(0.) + 0.5 * delta_w) * fraction;
        velocity.linear += delta_v;
        velocity.angular += delta_w;
        if time_to_roll > dt {
            return (mean, true);
        }
        rolling_time -= sliding_time;
    }

    let speed = velocity.linear.length();
    if speed > 0.0 {
        let speed_f64 = speed as f64;
        let a0 = roll_decel_f64(cloth, speed_f64);
        let drag =
            roll_decel_f64(cloth, (speed_f64 - 0.5 * a0 * rolling_time as f64).max(0.0)) as f32;
        let remaining_speed = (speed - drag * rolling_time).max(0.0);
        // Only integrate up to the instant of rest. The last fraction of a
        // tick matters for very slow shots on the edge of a pocket.
        let moving_time = if drag > 0.0 {
            rolling_time.min(speed / drag)
        } else {
            rolling_time
        };
        let roll = velocity.linear * (0.5 * (1. + remaining_speed / speed) * moving_time / dt);
        mean.linear += roll;
        mean.angular += Vec3::Y.cross(roll) / radius;
        velocity.linear *= remaining_speed / speed;
    }
    velocity.angular = Vec3::Y.cross(velocity.linear) / radius + Vec3::Y * remaining_spin;
    (mean, false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vertical_spin_survives_rolling_and_decays_to_rest_in_either_direction() {
        let cloth = ClothSpec {
            bed_restitution: 0.6,
            bed_friction: 0.2,
            id: "test".into(),
            slide_friction: 0.2,
            roll_friction: 0.01,
            spin_decel_rad_s2: 10.9,
            ball_restitution: 0.95,
            ball_restitution_drop: 0.0,
            ball_friction: Default::default(),
            ball_friction_scale: 1.0,
            rail_restitution: 0.80,
            rail_restitution_drop: 0.10,
            rail_friction: 0.14,
            rail_roll_loss_scale: 1.0,
            impact_range_mps: [2.0, 5.0],
            ball_impact_range_mps: None,
            material: Default::default(),
            max_speed_mps: 5.0,
        };
        let radius = 0.028575;
        for spin in [-12.0_f32, 12.0] {
            let linear = Vec3::X * 0.05;
            let mut velocity = Velocity {
                linear,
                angular: Vec3::Y.cross(linear) / radius + Vec3::Y * spin,
            };
            advance(&mut velocity, radius, &cloth, crate::DT, false);
            let expected = (12.0 - 10.9 * crate::DT).copysign(spin);
            assert!((velocity.angular.y - expected).abs() < 1.0e-5);
            assert!(
                (velocity.linear + velocity.angular.cross(Vec3::NEG_Y * radius)).length() < 1.0e-6
            );
            for _ in 1..150 {
                advance(&mut velocity, radius, &cloth, crate::DT, false);
            }
            assert_eq!(velocity.linear, Vec3::ZERO);
            assert!(velocity.angular.y * spin > 0.0);
            for _ in 150..300 {
                advance(&mut velocity, radius, &cloth, crate::DT, false);
            }
            assert_eq!(velocity.angular, Vec3::ZERO);
        }
    }
}
