//! A view is just the position of the pivot and the lens around it. Mouse
//! gestures and smoothing belong to the person controlling it, never to a clip.
mod follow;

pub use follow::ShotCamera;

use bevy::prelude::*;
use billiards_domain::TableSpec;
use billiards_sim::pocket::PocketPath;

use crate::surface;

// At 1x the eye is about 1.22 m behind the cue ball and 0.28 m above the cloth.
pub const DEFAULT_ELEVATION: f32 = 11.7_f32.to_radians();
pub const DEFAULT_DISTANCE: f32 = 1.25;
pub const DEFAULT_ZOOM: f32 = 0.6;
pub const MIN_ZOOM: f32 = 0.45;
pub const NEAR_M: f32 = 0.035;
pub const FAR_M: f32 = 22.0;

#[derive(Clone, Copy, PartialEq)]
pub enum Lens {
    Overview,
    Cue { fov: f32, near: f32 },
}

pub fn direction(yaw: f32) -> Vec3 {
    Vec3::new(yaw.cos(), 0., yaw.sin())
}

pub fn rotate(yaw: f32, elevation: f32, angles: Vec2) -> (f32, f32) {
    let mut yaw = yaw + angles.x;
    if yaw.abs() > std::f32::consts::TAU {
        yaw %= std::f32::consts::TAU;
    }
    (yaw, (elevation + angles.y).clamp(0.12, 1.12))
}

pub fn drag_zoom(zoom: f32, dy: f32) -> f32 {
    (zoom * (dy / 320.).exp2()).clamp(MIN_ZOOM, 2.)
}

pub fn scroll(distance: f32, lines: f32, minimum: f32) -> f32 {
    (distance - lines * 0.065).clamp(minimum, 2.70)
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct OrbitCamera {
    pub focus: Vec3,
    pub yaw: f32,
    pub elevation: f32,
    pub distance: f32,
    pub zoom: f32,
    // Wide and pocket presets frame their target centrally with a custom
    // field of view. A normal cue view keeps the original framing offset.
    preset_fov: Option<f32>,
}

impl OrbitCamera {
    pub fn cue(focus: Vec3, yaw: f32, elevation: f32, distance: f32, zoom: f32) -> Self {
        Self {
            focus,
            yaw,
            elevation,
            distance,
            zoom,
            preset_fov: None,
        }
    }

    pub fn address(focus: Vec3, yaw: f32) -> Self {
        Self::cue(
            focus,
            yaw,
            DEFAULT_ELEVATION,
            DEFAULT_DISTANCE,
            DEFAULT_ZOOM,
        )
    }

    /// Pull back as with W, keeping the pivot, sight line and scroll distance.
    pub fn wide(mut self) -> Self {
        self.zoom = MIN_ZOOM;
        self
    }

    fn looking_at(eye: Vec3, focus: Vec3, fov: f32) -> Self {
        let d = focus - eye;
        Self {
            focus,
            yaw: d.z.atan2(d.x),
            elevation: (-d.y).atan2(d.xz().length()),
            distance: d.length(),
            zoom: 1.,
            preset_fov: Some(fov.to_radians()),
        }
    }

    pub fn table(table: &TableSpec) -> Self {
        // Leave room for the replay timeline beside the two near pockets.
        let target =
            Vec3::Y * (table.height_m + table.ball_radius_m) + Vec3::Z * (0.05 * table.length_m);
        let eye = target + Vec3::new(-0.075, 0.89, 0.53) * table.length_m;
        Self::looking_at(eye, target, 46.)
    }

    pub fn pocket(table: &TableSpec, path: PocketPath, outside: bool) -> Self {
        let bed = Vec3::Y * table.height_m;
        let scale = table.ball_radius_m / 0.028575;
        if outside {
            // Include the rolled leather and the full run of the return wires.
            let at = bed
                + path.neck
                + (path.along * 0.15 + Vec3::Y * 0.024 + path.across * 0.057) * scale;
            let eye = at + (path.across * 0.68 - path.along * 0.15 + Vec3::Y * 0.104) * scale;
            Self::looking_at(eye, at, 38.5)
        } else {
            let at = bed + path.center - path.outward * (path.depth * 0.65);
            let eye = at + (Vec3::Y * 0.27 - path.outward * 0.26 + path.tangent * 0.065) * scale;
            Self::looking_at(eye, at, 34.)
        }
    }

    pub fn pan(&mut self, table: &TableSpec, delta: Vec2, fine: bool) {
        let forward = direction(self.yaw);
        let right = forward.cross(Vec3::Y);
        // Same direction and gain as moving the cue ball with M. Preserve the
        // focal plane even for the preset that looks under the pocket.
        self.focus += (right * delta.x - forward * delta.y) * if fine { 0.0003 } else { 0.0015 };
        let half = if self.preset_fov.is_some() {
            surface::outer_rail_size(table) * 0.5
        } else {
            Vec2::new(table.length_m, table.width_m) * 0.5
        };
        self.focus.x = self.focus.x.clamp(-half.x, half.x);
        self.focus.z = self.focus.z.clamp(-half.y, half.y);
    }

    pub fn dolly(&mut self, lines: f32) {
        // A pocket close-up starts much nearer than the cue's backswing.
        let minimum = if self.preset_fov.is_some() {
            0.12
        } else {
            0.80
        };
        self.distance = scroll(self.distance, lines, minimum);
    }

    // Below 1x pull the eye back without widening the lens. Above 1x use
    // optical magnification from the same position to enlarge distant balls.
    fn tan_half_fov(self) -> f32 {
        let fov = self.preset_fov.unwrap_or(20.0_f32.to_radians());
        (fov * 0.5).tan() / self.zoom.max(1.)
    }

    pub fn fov(self, aspect: f32) -> f32 {
        let scale = if self.preset_fov.is_some() {
            ((16. / 9.) / aspect.max(0.4)).max(1.)
        } else {
            1.
        };
        2. * (self.tan_half_fov() * scale).atan()
    }

    pub fn pose(self) -> Transform {
        let distance = self.distance / self.zoom.min(1.);
        let direction = direction(self.yaw);
        let (rise, run) = self.elevation.sin_cos();
        let eye = self.focus + (Vec3::Y * rise - direction * run) * distance;
        // Leave room for the table above the cue ball at steep angles.
        let offset = if self.preset_fov.is_some() {
            0.
        } else {
            let below_center =
                ((self.elevation - 0.125).max(0.) * 0.85).min(0.47) * self.zoom.min(1.);
            (below_center * self.tan_half_fov()).atan()
        };
        let (s, c) = (self.elevation - offset).sin_cos();
        Transform::from_translation(eye).looking_to(direction * c - Vec3::Y * s, Vec3::Y)
    }

    pub fn view(self, table: &TableSpec, aspect: f32) -> (Transform, Lens) {
        let pose = self.pose();
        // At maximum pullback the eye can pass through a wall. Clip the room
        // behind the player, leaving space for the full backswing and rails.
        let center_depth = (Vec3::Y * self.focus.y - pose.translation).dot(*pose.forward());
        let table_radius = surface::outer_rail_size(table).length() * 0.5 + table.ball_radius_m;
        let min_near = if self.preset_fov.is_some() {
            0.008
        } else {
            NEAR_M
        };
        let near = (self.distance / self.zoom.min(1.) - 2.)
            .min(center_depth - table_radius)
            .max(min_near);
        (
            pose,
            Lens::Cue {
                fov: self.fov(aspect),
                near,
            },
        )
    }
}
