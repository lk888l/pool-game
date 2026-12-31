//! Only the ash between the ferrule and the splice deforms. Negative local Y
//! measures distance back from the tip, +X points up and -Z points right.
use super::{
    CueLine, Span,
    snooker::{BUTT_START, FERRULE_END},
};
use crate::settings::CueKind;
use bevy::{mesh::VertexAttributeValues, prelude::*};

pub(super) const RINGS: u32 = 96;
pub(super) const FRONT_M: f32 = 0.36;
pub(super) const BACK_MIN_M: f32 = 0.25;
pub(super) const RING_STEP_M: f32 = BUTT_START / RINGS as f32;

/// The tip moves sideways ahead of the bridge, while the wood behind it
/// bows vertically. Both cubics meet the support with zero displacement
/// and slope. The wood slides through the bridge during follow-through.
#[derive(Component, Default, Clone, Copy, Debug, PartialEq)]
pub(crate) struct ShaftBend {
    pub amount_m: f32,
    pub side_m: f32,
    pub(super) bridge: f32,
    peak: f32,
}

impl ShaftBend {
    pub fn new(line: &CueLine, advance: f32, amount_m: f32, side_m: f32) -> Self {
        if (amount_m == 0. && side_m == 0.) || line.kind != CueKind::Snooker {
            return Self::default();
        }
        let bridge = (line.bridge_depth() + advance).clamp(0.035, 0.40);
        Self {
            amount_m,
            side_m,
            bridge,
            peak: (bridge + FRONT_M).min(BUTT_START - BACK_MIN_M),
        }
    }

    pub fn shader(self) -> [f32; 4] {
        [self.amount_m, self.bridge, self.peak, BUTT_START]
    }

    pub fn side_shader(self, right: Vec3) -> [f32; 4] {
        [self.side_m, FERRULE_END, right.x, right.z]
    }

    /// The chalk, leather and brass translate together. From the ferrule
    /// to the bridge, return displacement right and slope per metre back.
    pub(crate) fn side_at(self, depth: f32) -> (f32, f32) {
        if self.side_m == 0. || depth >= self.bridge {
            return (0., 0.);
        }
        if depth <= FERRULE_END {
            return (self.side_m, 0.);
        }
        Self::cubic(self.side_m, depth - self.bridge, FERRULE_END - self.bridge)
    }

    /// Displacement down and its derivative with respect to axial depth.
    pub(crate) fn at(self, depth: f32) -> (f32, f32) {
        if self.amount_m == 0. || depth <= self.bridge || depth >= BUTT_START {
            return (0., 0.);
        }
        let base = if depth < self.peak {
            self.bridge
        } else {
            BUTT_START
        };
        Self::cubic(self.amount_m, depth - base, self.peak - base)
    }

    fn cubic(amount: f32, distance: f32, width: f32) -> (f32, f32) {
        let t = distance / width;
        (
            amount * t * t * (3. - 2. * t),
            amount * 6. * t * (1. - t) / width,
        )
    }
}

/// Retain the exact straight vertices. Re-evaluating an arbitrary replay
/// instant never accumulates error or re-generates wood UVs and tangents.
#[derive(Component)]
pub(crate) struct AshMesh {
    positions: Vec<[f32; 3]>,
    normals: Vec<[f32; 3]>,
    last: (ShaftBend, f32),
}

impl AshMesh {
    pub fn new(mesh: &Mesh) -> Self {
        let data = |id| match mesh.attribute(id).unwrap() {
            VertexAttributeValues::Float32x3(v) => v.clone(),
            _ => unreachable!(),
        };
        Self {
            positions: data(Mesh::ATTRIBUTE_POSITION),
            normals: data(Mesh::ATTRIBUTE_NORMAL),
            last: (ShaftBend::default(), 1.),
        }
    }

    pub fn update(
        &mut self,
        meshes: &mut Assets<Mesh>,
        mesh: &Mesh3d,
        span: &Span,
        scale: f32,
        bend: ShaftBend,
    ) {
        // Camera clipping shortens only the visible piece. Evaluate its new
        // depths so the support does not slide toward the tip at high zoom.
        let scale = if bend == ShaftBend::default() {
            1.
        } else {
            scale
        };
        if self.last == (bend, scale) {
            return;
        }
        self.last = (bend, scale);
        let mut mesh = meshes.get_mut(&mesh.0).expect("ash shaft");
        let depth = |y| span.start + (0.5 * span.length - y) * scale;
        let Some(VertexAttributeValues::Float32x3(positions)) =
            mesh.attribute_mut(Mesh::ATTRIBUTE_POSITION)
        else {
            unreachable!()
        };
        for (p, &[x, y, z]) in positions.iter_mut().zip(&self.positions) {
            let d = depth(y);
            p[0] = x - bend.at(d).0;
            p[2] = z - bend.side_at(d).0;
        }
        // Inverse-transpose of both shears. Circumferential tangents
        // (constant Y) and the end faces are invariant under them.
        let Some(VertexAttributeValues::Float32x3(normals)) =
            mesh.attribute_mut(Mesh::ATTRIBUTE_NORMAL)
        else {
            unreachable!()
        };
        for ((n, &original), p) in normals.iter_mut().zip(&self.normals).zip(&self.positions) {
            let d = depth(p[1]);
            let [x, y, z] = original;
            let correction = (bend.at(d).1 * x + bend.side_at(d).1 * z) * scale;
            *n = if correction == 0. {
                original
            } else {
                Vec3::new(x, y - correction, z).normalize().to_array()
            };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use billiards_domain::{CueTipOffset, DEFAULT_ELEVATION_RAD};

    #[test]
    fn snooker_supports_are_smooth_and_only_the_ash_bows() {
        for kind in CueKind::ALL {
            let line = CueLine::new(
                Vec3::X,
                0.028575,
                CueTipOffset::CENTER,
                kind,
                DEFAULT_ELEVATION_RAD,
            );
            for advance in [-0.459, -0.20, -0.09, 0., 0.12] {
                let bend = ShaftBend::new(&line, advance, 0.006, 0.);
                if kind != CueKind::Snooker {
                    assert_eq!(bend, ShaftBend::default());
                    continue;
                }
                for depth in [0., 0.013, bend.bridge, BUTT_START, 1.47] {
                    assert_eq!(bend.at(depth), (0., 0.));
                }
                assert_eq!(bend.at(bend.peak), (0.006, 0.));
                for i in 0..1000 {
                    let x = i as f32 / 1000.;
                    let (y, slope) = bend.at(x);
                    assert!((0. ..=0.006001).contains(&y));
                    let derivative = (bend.at(x + 0.0001).0 - bend.at(x - 0.0001).0) / 0.0002;
                    assert!((derivative - slope).abs() < 0.00005);
                }
            }
        }
    }

    #[test]
    fn snooker_tip_is_rigid_and_the_side_bend_ends_smoothly_at_the_bridge() {
        for kind in CueKind::ALL {
            let line = CueLine::new(
                Vec3::Z,
                0.028575,
                CueTipOffset {
                    side: -0.3,
                    height: 0.4,
                },
                kind,
                DEFAULT_ELEVATION_RAD,
            );
            for advance in [0., 0.025, 0.125] {
                let bend = ShaftBend::new(&line, advance, -0.001, -0.0026);
                if kind != CueKind::Snooker {
                    assert_eq!(bend, ShaftBend::default());
                    continue;
                }
                assert_eq!(bend.bridge, line.bridge_depth() + advance);
                for d in [0., 0.0049, FERRULE_END] {
                    assert_eq!(bend.side_at(d), (-0.0026, 0.));
                }
                for d in [bend.bridge, bend.peak, BUTT_START, 1.47] {
                    assert_eq!(bend.side_at(d), (0., 0.));
                }
                for i in 0..=500 {
                    let d = FERRULE_END.lerp(bend.bridge, i as f32 / 500.);
                    let (offset, slope) = bend.side_at(d);
                    assert!((-0.002601..=0.).contains(&offset));
                    let finite = (bend.side_at(d + 0.0001).0 - bend.side_at(d - 0.0001).0) / 0.0002;
                    assert!((finite - slope).abs() < 0.00005);
                    assert!(bend.at(d).0.abs() < 1e-8);
                }
            }
        }
    }

    #[test]
    fn snooker_rings_remain_joined_and_repeated_seeks_restore_the_exact_mesh() {
        use crate::cue::{Finish, TextureSpan, sections};

        let profile = sections(CueKind::Snooker);
        let mut shafts = profile
            .iter()
            .filter(|s| s.is_snooker_shaft(CueKind::Snooker));
        let shaft = shafts.next().unwrap();
        assert!(shafts.next().is_none());
        let span = Span {
            start: shaft.start,
            length: shaft.end - shaft.start,
            snooker_head: false,
        };
        let artwork = TextureSpan::for_finish(&profile, Finish::Inlay);
        let straight = shaft.mesh(CueKind::Snooker, Some(artwork));
        let mut ash = AshMesh::new(&straight);
        // The full cue uses one wood map. Interior rings must not stretch
        // that entire map over the shaft, or the splice becomes visible.
        let Some(VertexAttributeValues::Float32x2(uvs)) = straight.attribute(Mesh::ATTRIBUTE_UV_0)
        else {
            unreachable!()
        };
        for ((p, n), uv) in ash.positions.iter().zip(&ash.normals).zip(uvs) {
            if n[1].abs() < 0.9 {
                let depth = span.start + span.length * 0.5 - p[1];
                assert!((uv[1] - artwork.v(depth)).abs() < 1e-6);
            }
        }
        let mut assets = Assets::<Mesh>::default();
        let handle = Mesh3d(assets.add(straight));
        let line = CueLine::new(
            Vec3::X,
            0.028575,
            CueTipOffset::CENTER,
            CueKind::Snooker,
            DEFAULT_ELEVATION_RAD,
        );
        for (advance, mm, side_mm, scale) in [
            (-0.12, 6., 0., 1.),
            (0.02, -1., 2., 1.),
            (0.06, 0., -0.5, 0.33),
            (-0.12, 6., 0., 0.72),
            (0.02, -1., 2., 1.),
            (-0.12, 6., 0., 1.),
            (0., 0., 0., 1.),
        ] {
            let bend = ShaftBend::new(&line, advance, mm * 0.001, side_mm * 0.001);
            ash.update(&mut assets, &handle, &span, scale, bend);
            let mesh = assets.get(&handle.0).unwrap();
            let pos = mesh
                .attribute(Mesh::ATTRIBUTE_POSITION)
                .unwrap()
                .as_float3()
                .unwrap();
            let normals = mesh
                .attribute(Mesh::ATTRIBUTE_NORMAL)
                .unwrap()
                .as_float3()
                .unwrap();
            assert_eq!(pos.len(), ash.positions.len());
            let mut peak = 0_f32;
            for (i, (p, q)) in pos.iter().zip(&ash.positions).enumerate() {
                let depth = span.start + (span.length * 0.5 - p[1]) * scale;
                assert_eq!(p[1], q[1]);
                assert!((p[0] - q[0] + bend.at(depth).0).abs() < 1e-7);
                assert!((p[2] - q[2] + bend.side_at(depth).0).abs() < 1e-7);
                // A transformed axial tangent must remain perpendicular
                // to the normal, including a clipped near-camera section.
                let original = Vec3::from_array(ash.normals[i]);
                let tangent = original.cross(Vec3::Y).cross(original);
                let shear = Vec3::new(bend.at(depth).1, 0., bend.side_at(depth).1);
                let tangent = tangent + shear * scale * tangent.y;
                assert!(tangent.dot(Vec3::from_array(normals[i])).abs() < 1e-6);
                peak = peak.max((p[0] - q[0]).abs());
            }
            assert!((peak - bend.amount_m.abs()).abs() < 0.00001);
            if mm == 0. && side_mm == 0. {
                assert_eq!(pos, ash.positions);
                assert_eq!(normals, ash.normals);
            }
        }
    }
}
