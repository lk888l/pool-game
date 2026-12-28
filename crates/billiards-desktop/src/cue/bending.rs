//! Only the ash between the ferrule and the splice deforms. Negative local Y
//! measures distance back from the tip, positive local X points up.
use super::{CueLine, Span, snooker::BUTT_START};
use crate::settings::CueKind;
use bevy::{mesh::VertexAttributeValues, prelude::*};

pub(super) const RINGS: u32 = 96;
pub(super) const FRONT_M: f32 = 0.36;
pub(super) const BACK_MIN_M: f32 = 0.25;
pub(super) const RING_STEP_M: f32 = BUTT_START / RINGS as f32;

/// Two smooth cubic spans have a shared horizontal tangent at the lowest
/// point. The supports stay over the table as wood slides through the bridge.
/// On a very long pull keep the brass rigid even if the tip passes the bridge.
#[derive(Component, Default, Clone, Copy, Debug, PartialEq)]
pub(crate) struct ShaftBend {
    pub amount_m: f32,
    start: f32,
    peak: f32,
}

impl ShaftBend {
    pub fn new(line: &CueLine, advance: f32, amount_m: f32) -> Self {
        if amount_m == 0. || line.kind != CueKind::Snooker {
            return Self::default();
        }
        let start = (line.bridge_depth() + advance).clamp(0.035, 0.40);
        Self {
            amount_m,
            start,
            peak: (start + FRONT_M).min(BUTT_START - BACK_MIN_M),
        }
    }

    pub fn shader(self) -> [f32; 4] {
        [self.amount_m, self.start, self.peak, BUTT_START]
    }

    /// Displacement down and its derivative with respect to axial depth.
    pub(crate) fn at(self, depth: f32) -> (f32, f32) {
        if self.amount_m == 0. || depth <= self.start || depth >= BUTT_START {
            return (0., 0.);
        }
        let base = if depth < self.peak {
            self.start
        } else {
            BUTT_START
        };
        let width = self.peak - base;
        let t = (depth - base) / width;
        (
            self.amount_m * t * t * (3. - 2. * t),
            self.amount_m * 6. * t * (1. - t) / width,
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
        let scale = if bend.amount_m == 0. { 1. } else { scale };
        if self.last == (bend, scale) {
            return;
        }
        self.last = (bend, scale);
        let mut mesh = meshes.get_mut(&mesh.0).expect("ash shaft");
        let sample = |y| bend.at(span.start + (0.5 * span.length - y) * scale);
        let Some(VertexAttributeValues::Float32x3(positions)) =
            mesh.attribute_mut(Mesh::ATTRIBUTE_POSITION)
        else {
            unreachable!()
        };
        for (p, &[x, y, _]) in positions.iter_mut().zip(&self.positions) {
            p[0] = x - sample(y).0;
        }
        // Inverse-transpose of x' = x - bend(depth). Circumferential
        // tangents (constant Y) and the end faces are invariant under it.
        let Some(VertexAttributeValues::Float32x3(normals)) =
            mesh.attribute_mut(Mesh::ATTRIBUTE_NORMAL)
        else {
            unreachable!()
        };
        for ((n, &original), p) in normals.iter_mut().zip(&self.normals).zip(&self.positions) {
            let slope = sample(p[1]).1 * scale;
            *n = if slope == 0. {
                original
            } else {
                let [x, y, z] = original;
                Vec3::new(x, y - slope * x, z).normalize().to_array()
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
                let bend = ShaftBend::new(&line, advance, 0.006);
                if kind != CueKind::Snooker {
                    assert_eq!(bend, ShaftBend::default());
                    continue;
                }
                for depth in [0., 0.013, bend.start, BUTT_START, 1.47] {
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
        for (advance, mm, scale) in [
            (-0.12, 6., 1.),
            (0.02, -1., 1.),
            (-0.12, 6., 0.72),
            (-0.12, 6., 1.),
            (0., 0., 1.),
        ] {
            let bend = ShaftBend::new(&line, advance, mm * 0.001);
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
            for (p, q) in pos.iter().zip(&ash.positions) {
                let depth = span.start + (span.length * 0.5 - p[1]) * scale;
                assert_eq!(p[1..], q[1..]);
                assert!((p[0] - q[0] + bend.at(depth).0).abs() < 1e-7);
                peak = peak.max((p[0] - q[0]).abs());
            }
            assert!((peak - bend.amount_m.abs()).abs() < 0.00001);
            if mm == 0. {
                assert_eq!(pos, ash.positions);
                assert_eq!(normals, ash.normals);
            }
        }
    }
}
