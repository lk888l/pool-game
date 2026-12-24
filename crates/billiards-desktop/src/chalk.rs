//! Local powder on each cue's spherical crown, in the player's shaft frame.
use crate::settings::CueKind;
use bevy::prelude::*;
use billiards_domain::{CueTipOffset, ShotCommand};
use std::sync::Arc;

/// Looking through the shaft towards the ball, +X is right and +Y is up.
/// The two spheres share a tangent, so their contact normals are opposite.
pub fn contact(tip: CueTipOffset) -> Vec2 {
    -Vec2::new(tip.side, tip.height) * CueKind::CROWN_RATIO
}

pub const SIZE: usize = 64;
const DRY_GRIP: f32 = 0.40;
// Radii in units of tip radius. The scuff extends past the loaded centre.
pub const CONTACT_RADIUS: f32 = 0.16;
const SCUFF_RADIUS: f32 = 0.36;

/// Shared immutable snapshots let a replay show both sides of the hit even
/// after a refill or a subsequent live stroke.
#[derive(Clone)]
pub struct Face(Arc<[f32]>);

impl Default for Face {
    fn default() -> Self {
        Self(vec![1.; SIZE * SIZE].into())
    }
}

fn position(i: usize) -> Vec2 {
    let xy = Vec2::new((i % SIZE) as f32, (i / SIZE) as f32);
    ((xy + 0.5) * (2. / SIZE as f32) - 1.) * Vec2::new(1., -1.)
}

/// A smooth, finite footprint. A shot at the rim only loads actual leather.
fn footprint(at: Vec2, radius: f32) -> impl Iterator<Item = (usize, f32)> {
    (0..SIZE * SIZE).filter_map(move |i| {
        let p = position(i);
        let weight = 1. - p.distance_squared(at) / (radius * radius);
        (weight > 0. && p.length_squared() <= 1.).then_some((i, weight))
    })
}

impl Face {
    pub fn samples(&self) -> impl Iterator<Item = (Vec2, f32)> {
        self.0
            .iter()
            .enumerate()
            .map(|(i, &level)| (position(i), level))
    }

    pub fn unchanged(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }

    /// Sample a vertex on the 3D crown. Keep rim vertices on the leather side
    /// of the last texel even where the edge crosses a corner of the grid.
    pub fn level_at(&self, point: Vec2) -> f32 {
        let p = point.clamp_length_max(1. - 2. / SIZE as f32);
        let xy = (p * Vec2::new(1., -1.) + 1.) * (SIZE as f32 * 0.5);
        self.0[xy.y as usize * SIZE + xy.x as usize]
    }

    /// Pressure-weighted fraction under the current contact. Dividing by the
    /// same weights keeps full chalk exactly 1, including at the outer edge.
    pub fn coverage(&self, tip: CueTipOffset) -> f32 {
        let mut total = 0.;
        let mut powder = 0.;
        for (i, weight) in footprint(contact(tip), CONTACT_RADIUS) {
            total += weight;
            powder += self.0[i] * weight;
        }
        powder / total
    }

    pub fn grip(&self, tip: CueTipOffset) -> f32 {
        DRY_GRIP + (1. - DRY_GRIP) * self.coverage(tip)
    }

    fn wear(&mut self, shot: ShotCommand) {
        let at = contact(shot.tip);
        let offset = shot.tip.side.hypot(shot.tip.height) / CueTipOffset::MAX_RADIUS;
        // Gameplay tuning: harder and more eccentric blows remove more powder.
        let loss = 0.18 + 0.025 * shot.speed_mps.min(10.) + 0.08 * offset * offset;
        let levels = Arc::make_mut(&mut self.0);
        for (i, weight) in footprint(at, SCUFF_RADIUS) {
            levels[i] = (levels[i] - loss * weight * weight).max(0.);
        }
    }
}

#[derive(Resource, Default)]
pub struct Chalk([Face; CueKind::ALL.len()]);

impl Chalk {
    pub fn face(&self, cue: CueKind) -> &Face {
        &self.0[cue as usize]
    }

    pub fn refill(&mut self, cue: CueKind) {
        self.0[cue as usize] = Face::default();
    }

    /// Only called on the first physical tick of a live shot.
    pub fn strike(&mut self, cue: CueKind, shot: ShotCommand) -> [Face; 2] {
        let face = &mut self.0[cue as usize];
        let before = face.clone();
        face.wear(shot);
        [before, face.clone()]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use billiards_domain::Point;

    fn shot(side: f32, height: f32) -> ShotCommand {
        ShotCommand {
            tip: CueTipOffset { side, height },
            ..ShotCommand::centered(Point::new(1., 0.), 2.)
        }
    }

    #[test]
    fn scuffs_follow_the_opposite_crown_normal_and_overlap_continuously() {
        for (x, y) in [(1., 0.), (-1., 0.), (0., 1.), (0., -1.), (0.6, 0.8)] {
            let strike = shot(x * 0.5, y * 0.5);
            let mut face = Face::default();
            assert_eq!(face.grip(strike.tip), 1.);
            face.wear(strike);
            let (worst, _) = face.samples().min_by(|a, b| a.1.total_cmp(&b.1)).unwrap();
            assert!(worst.distance(Vec2::new(-x, -y) * 0.9) < 0.025);
            let here = face.coverage(strike.tip);
            let near = face.coverage(shot(x * 0.4, y * 0.4).tip);
            assert!(0. < here && here < near && near < 1.);
            assert_eq!(face.coverage(CueTipOffset::CENTER), 1.);
            assert_eq!(face.coverage(shot(-x * 0.5, -y * 0.5).tip), 1.);
        }
    }

    #[test]
    fn grip_is_bounded_and_only_the_current_tip_is_refilled() {
        let mut chalk = Chalk::default();
        let shot = shot(0.24, -0.32);
        for cue in CueKind::ALL {
            let mut previous = chalk.face(cue).grip(shot.tip);
            assert_eq!(previous, 1.);
            for _ in 0..10 {
                let [before, after] = chalk.strike(cue, shot);
                assert_eq!(before.grip(shot.tip), previous);
                let next = after.grip(shot.tip);
                assert!((DRY_GRIP..=previous).contains(&next));
                assert!(next < previous || previous == DRY_GRIP);
                previous = next;
            }
            assert_eq!(previous, DRY_GRIP);
        }
        chalk.refill(CueKind::Break);
        for cue in CueKind::ALL {
            let full = cue == CueKind::Break;
            assert_eq!(
                chalk.face(cue).coverage(shot.tip),
                if full { 1. } else { 0. }
            );
            assert_eq!(
                chalk.face(cue).grip(shot.tip),
                if full { 1. } else { DRY_GRIP }
            );
        }
    }

    #[test]
    fn harder_and_off_centre_shots_use_more_powder() {
        let left = |shot: ShotCommand| {
            let mut face = Face::default();
            face.wear(shot);
            face.coverage(shot.tip)
        };
        let centre = shot(0., 0.);
        let high = shot(0., 0.4);
        assert!(left(centre) < 1.);
        assert!(left(centre) > left(high));
        assert!(
            left(high)
                > left(ShotCommand {
                    speed_mps: 11.,
                    ..high
                })
        );
    }
}
