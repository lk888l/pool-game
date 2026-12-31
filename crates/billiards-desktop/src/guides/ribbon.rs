//! Ribbons share the scene's depth buffer so the balls cover their paths.
//! The first segment is measured on the cloth. Full paths are measured in
//! screen pixels, including in the perspective view from behind the cue.
use super::*;
use crate::ball_set;
use bevy::{
    asset::RenderAssetUsages, camera::visibility::NoFrustumCulling, light::NotShadowCaster,
    mesh::Indices, render::render_resource::PrimitiveTopology,
};
use billiards_domain::BallRole;

const THIN_PX: f32 = 2.;
const SPREAD: f32 = 0.032;

// Compress the 240 Hz samples on the worker. A distance to the finite
// segment (rather than its supporting line) preserves draw reversals.
pub(super) fn simplify(points: &mut Vec<Vec3>) {
    if points.len() < 3 {
        return;
    }
    const ERROR_M: f32 = 0.0001;
    let mut ends = vec![points.len() - 1];
    let (mut start, mut write) = (0, 0);
    while let Some(&end) = ends.last() {
        let a = points[start];
        let segment = points[end] - a;
        let length_sq = segment.length_squared().max(f32::MIN_POSITIVE);
        let mut worst = ERROR_M * ERROR_M;
        let mut split = None;
        for (i, &p) in points[start + 1..end].iter().enumerate() {
            let t = ((p - a).dot(segment) / length_sq).clamp(0., 1.);
            let error = p.distance_squared(a + segment * t);
            if error > worst {
                worst = error;
                split = Some(start + i + 1);
            }
        }
        if let Some(mid) = split {
            ends.push(mid);
        } else {
            write += 1;
            points[write] = points[end];
            start = end;
            ends.pop();
        }
    }
    points.truncate(write + 1);
}

#[derive(Component)]
pub(super) struct Guide;

pub(super) fn spawn(mut commands: Commands, mut materials: ResMut<Assets<StandardMaterial>>) {
    commands.spawn((
        Guide,
        Name::new("Shot guides"),
        Mesh3d::default(),
        MeshMaterial3d(materials.add(StandardMaterial {
            unlit: true,
            alpha_mode: AlphaMode::Blend,
            cull_mode: None,
            ..default()
        })),
        Visibility::Hidden,
        NoFrustumCulling,
        NotShadowCaster,
    ));
}

#[derive(Clone, Copy, PartialEq)]
pub(super) struct Screen {
    clip: Mat4,
    world: Mat4,
    half_size: Vec2,
}

impl Screen {
    fn new(clip: Mat4, size: Vec2) -> Self {
        Self {
            clip,
            world: clip.inverse(),
            half_size: size * 0.5,
        }
    }

    fn direction(self, a: Vec3, b: Vec3) -> Vec2 {
        let a = self.clip * a.extend(1.);
        let b = self.clip * b.extend(1.);
        // Homogeneous difference stays finite at or behind the near plane.
        ((b.xy() * a.w - a.xy() * b.w) * self.half_size).normalize_or_zero()
    }

    fn offset(self, p: Vec3, normal: Vec2) -> Vec3 {
        let w = (self.clip * p.extend(1.)).w;
        let d = normal * (0.5 * THIN_PX * w) / self.half_size;
        (self.world.x_axis * d.x + self.world.y_axis * d.y).truncate()
    }
}

#[derive(Default)]
struct Strips {
    vertices: Vec<[f32; 3]>,
    colors: Vec<[f32; 4]>,
    indices: Vec<u32>,
}

impl Strips {
    fn quad(&mut self, a: [Vec3; 2], b: [Vec3; 2], color: [f32; 4]) {
        let i = self.vertices.len() as u32;
        self.vertices
            .extend([a[0], a[1], b[0], b[1]].map(|p| p.to_array()));
        self.colors.extend([color; 4]);
        self.indices.extend([i, i + 1, i + 2, i + 2, i + 1, i + 3]);
    }

    fn mesh(self) -> Mesh {
        Mesh::new(
            PrimitiveTopology::TriangleList,
            RenderAssetUsages::default(),
        )
        .with_inserted_attribute(
            Mesh::ATTRIBUTE_NORMAL,
            vec![[0., 1., 0.]; self.vertices.len()],
        )
        .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, self.vertices)
        .with_inserted_attribute(Mesh::ATTRIBUTE_COLOR, self.colors)
        .with_inserted_indices(Indices::U32(self.indices))
    }

    fn path(
        &mut self,
        points: &[Vec3],
        number: usize,
        height: f32,
        radius: f32,
        screen: Option<Screen>,
    ) {
        let origin = Vec3::Y * (height + 0.0015);
        // The saturated green cloth otherwise turns blue into teal and red
        // into brown before the HDR scene is tone-mapped.
        let alpha = if screen.is_some() {
            1.
        } else if number == 0 {
            0.7
        } else if number > 8 {
            0.88
        } else {
            0.97
        };
        let pigment = |n| {
            ball_set::color(n)
                .to_linear()
                .with_alpha(alpha)
                .to_f32_array()
        };
        let colors = [pigment(number), pigment(0)];
        let stripe = 2. * radius;
        let mut boundary = if number > 8 { stripe } else { f32::INFINITY };
        let mut band = 0;
        let mut distance = 0.;
        let normal = |a: Vec3, b: Vec3| match screen {
            Some(view) => view.direction(origin + a, origin + b).perp(),
            None => (b - a).xz().normalize_or_zero().perp(),
        };
        let edge = |p: Vec3, n: Vec2, travel: f32| {
            let mut center = origin + p;
            let offset = match screen {
                Some(view) => {
                    let d = view.offset(center, n);
                    // Keep the lower edge of a camera-facing line above the cloth.
                    center.y += d.y.abs();
                    d
                }
                None => Vec3::new(n.x, 0., n.y) * (radius + SPREAD * travel),
            };
            [center - offset, center + offset]
        };
        for (i, segment) in points.windows(2).enumerate() {
            let (a, b) = (segment[0], segment[1]);
            let len = a.distance(b);
            if len <= f32::EPSILON {
                continue;
            }
            let n = normal(a, b);
            let start = if i == 0 {
                n
            } else {
                join(n, normal(points[i - 1], a))
            };
            let end = points.get(i + 2).map_or(n, |&c| join(n, normal(b, c)));
            let from = edge(a, start, distance);
            let to = edge(b, end, distance + len);
            let mut left = from;
            // Measure bands along the whole route, including rebounds. Adjacent
            // colours share an edge but no vertices, so there is no gradient.
            while boundary < distance + len {
                let t = (boundary - distance) / len;
                let right = [from[0].lerp(to[0], t), from[1].lerp(to[1], t)];
                if boundary > distance {
                    self.quad(left, right, colors[band]);
                }
                left = right;
                band ^= 1;
                boundary += stripe;
            }
            self.quad(left, to, colors[band]);
            distance += len;
        }
    }
}

// Intersect adjacent edges, limiting the length of the join at sharp banks.
fn join(n: Vec2, adjacent: Vec2) -> Vec2 {
    let cosine = n.dot(adjacent);
    if cosine < -0.75 {
        n
    } else {
        (n + adjacent) / (1. + cosine)
    }
}

pub(super) fn draw(
    mut preview: ResMut<Preview>,
    session: Res<Session>,
    camera: Single<(&Camera, &GlobalTransform), With<Camera3d>>,
    guide: Single<(&mut Mesh3d, &mut Visibility), With<Guide>>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut last_view: Local<Option<Screen>>,
) {
    let (mut mesh, mut visibility) = guide.into_inner();
    preview.poll();
    let (Some(layout), Some((_, paths))) = (&preview.layout, &preview.shown) else {
        visibility.set_if_neq(Visibility::Hidden);
        return;
    };
    let screen = if layout.scope == Scope::All {
        let (camera, transform) = camera.into_inner();
        let Some(size) = camera
            .physical_viewport_size()
            .filter(|s| s.min_element() > 0)
        else {
            preview.redraw = true;
            visibility.set_if_neq(Visibility::Hidden);
            return;
        };
        let clip = camera.clip_from_view() * transform.to_matrix().inverse();
        Some(Screen::new(clip, size.as_vec2()))
    } else {
        None
    };
    if !preview.redraw && *last_view == screen {
        return;
    }
    let mut strips = Strips::default();
    let setup = session.setup();
    let mut ordinal = 0;
    for spec in &setup.practice.balls {
        let number = ball_set::number(spec.role, &spec.id, ordinal);
        ordinal += usize::from(spec.role == BallRole::Object);
        if let Some(points) = paths.get(&spec.id) {
            strips.path(
                points,
                number,
                setup.table.height_m,
                setup.table.ball_radius_m,
                screen,
            );
        }
    }
    if strips.vertices.is_empty() {
        visibility.set_if_neq(Visibility::Hidden);
    } else {
        if let Some(mut current) = meshes.get_mut(&mesh.0) {
            *current = strips.mesh();
        } else {
            mesh.0 = meshes.add(strips.mesh());
        }
        visibility.set_if_neq(Visibility::Visible);
    }
    *last_view = screen;
    preview.redraw = false;
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::camera::CameraProjection;

    fn pigment(color: [f32; 4]) -> [f32; 3] {
        [color[0], color[1], color[2]]
    }

    #[test]
    fn simplification_retains_reversals_and_corners() {
        let mut points = vec![
            Vec3::ZERO,
            Vec3::X * 0.2,
            Vec3::X,
            Vec3::X * 0.5,
            Vec3::ZERO,
            Vec3::Z,
        ];
        simplify(&mut points);
        assert_eq!(points, [Vec3::ZERO, Vec3::X, Vec3::ZERO, Vec3::Z]);
    }

    #[test]
    fn red_starts_one_diameter_wide_and_spreads_by_distance() {
        let radius = 0.028575;
        let mut strips = Strips::default();
        strips.path(&[Vec3::ZERO, Vec3::X * 0.2, Vec3::X], 3, 0.8, radius, None);
        let edges: Vec<_> = strips
            .vertices
            .as_chunks::<2>()
            .0
            .iter()
            .map(|v| Vec3::from(v[0]).distance(Vec3::from(v[1])))
            .collect();
        assert_eq!(edges[0], radius * 2.);
        assert!(edges[0] < edges[1] && edges[1] < edges[3]);
        assert_eq!(edges[1], edges[2]);
        let red = ball_set::color(3).to_linear().to_f32_array();
        assert!(strips.colors.iter().all(|c| pigment(*c) == pigment(red)));
    }

    #[test]
    fn blue_and_white_share_edges_and_keep_their_phase_at_a_bank() {
        let blue = pigment(ball_set::color(10).to_linear().to_f32_array());
        let white = [1.; 3];
        let radius = 0.025;
        let path = [Vec3::ZERO, Vec3::X * 0.03, Vec3::new(0.03, 0., 0.1)];
        let overhead = Mat4::from_rotation_x(-std::f32::consts::FRAC_PI_2);
        for screen in [None, Some(Screen::new(overhead, Vec2::splat(1000.)))] {
            let mut strips = Strips::default();
            strips.path(&path, 10, 0., radius, screen);
            let bands: Vec<_> = strips
                .colors
                .as_chunks::<4>()
                .0
                .iter()
                .map(|c| pigment(c[0]))
                .collect();
            assert_eq!(bands, [blue, blue, white, blue]);
            for i in [4, 8, 12] {
                assert_eq!(strips.vertices[i - 2..i], strips.vertices[i..i + 2]);
            }
            let edge =
                |i| (Vec3::from(strips.vertices[i]) + Vec3::from(strips.vertices[i + 1])) * 0.5;
            assert!((edge(8).z - 0.02).abs() < 1e-6);
            assert!((edge(12).z - 0.07).abs() < 1e-6);
        }
    }

    #[test]
    fn thin_line_is_two_pixels_in_overview_and_at_different_depths() {
        let size = Vec2::new(1920., 1080.);
        for clip in [
            PerspectiveProjection {
                aspect_ratio: size.x / size.y,
                ..default()
            }
            .get_clip_from_view(),
            OrthographicProjection {
                area: Rect::new(-1.6, -0.9, 1.6, 0.9),
                ..OrthographicProjection::default_3d()
            }
            .get_clip_from_view(),
        ] {
            let view = Screen::new(clip, size);
            let mut strips = Strips::default();
            strips.path(
                &[Vec3::new(-0.1, 0., -0.5), Vec3::new(0.4, 0., -4.)],
                0,
                0.,
                0.03,
                Some(view),
            );
            for edge in strips.vertices.as_chunks::<2>().0 {
                let px = |v| clip.project_point3(Vec3::from(v)).xy() * view.half_size;
                assert!((px(edge[0]).distance(px(edge[1])) - THIN_PX).abs() < 1e-4);
            }
        }
    }
}
