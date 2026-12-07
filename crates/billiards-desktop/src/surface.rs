use std::f32::consts::PI;

use bevy::{
    image::{ImageAddressMode, ImageLoaderSettings, ImageSampler, ImageSamplerDescriptor},
    light::NotShadowCaster,
    math::Affine2,
    pbr::{ExtendedMaterial, ParallaxMappingMethod},
    prelude::*,
};
use billiards_domain::{Pocket, Point, RailProfile, TableSpec};

use crate::{
    mesh::SurfaceMesh,
    shaders::{BaizeExtension, BaizeMaterial, ResinBallExtension, ResinBallMaterial},
};

const WOOD_WIDTH: f32 = 0.078;
const ARC_STEPS: usize = 40;

pub fn texture(server: &AssetServer, path: &'static str, srgb: bool) -> Handle<Image> {
    server
        .load_builder()
        .with_settings(move |s: &mut ImageLoaderSettings| {
            s.is_srgb = srgb;
            s.sampler = ImageSampler::Descriptor(ImageSamplerDescriptor {
                address_mode_u: ImageAddressMode::Repeat,
                address_mode_v: ImageAddressMode::Repeat,
                anisotropy_clamp: 16,
                ..ImageSamplerDescriptor::linear()
            });
        })
        .load(path)
}

fn finish(rgb: [u8; 3], roughness: f32, metallic: f32) -> StandardMaterial {
    StandardMaterial {
        base_color: Color::srgb_u8(rgb[0], rgb[1], rgb[2]),
        perceptual_roughness: roughness,
        metallic,
        ..default()
    }
}

#[derive(Resource)]
pub struct Palette {
    pub cloth: Handle<BaizeMaterial>,
    pub cushion: Handle<BaizeMaterial>,
    cushion_ao: Handle<StandardMaterial>,
    markings: Handle<StandardMaterial>,
    hide: Handle<StandardMaterial>,
    lining: Handle<StandardMaterial>,
    shadow: Handle<StandardMaterial>,
    thread: Handle<StandardMaterial>,
    cord: Handle<StandardMaterial>,
    pub chalk: Handle<StandardMaterial>,
    pub leather: Handle<StandardMaterial>,
    pub maple: Handle<StandardMaterial>,
    pub walnut: Handle<StandardMaterial>,
    pub brass: Handle<StandardMaterial>,
    pub ivory: Handle<StandardMaterial>,
    pub cue_ball: Handle<ResinBallMaterial>,
    pub object_ball: Handle<ResinBallMaterial>,
    pub extra_balls: [Handle<ResinBallMaterial>; 7],
}

impl Palette {
    pub fn new(
        server: &AssetServer,
        materials: &mut Assets<StandardMaterial>,
        baize_materials: &mut Assets<BaizeMaterial>,
        ball_materials: &mut Assets<ResinBallMaterial>,
    ) -> Self {
        let baize_orm = texture(server, "materials/baize-orm.ktx2", false);
        let cloth_base = StandardMaterial {
            base_color_texture: Some(texture(server, "materials/baize-color.ktx2", true)),
            normal_map_texture: Some(texture(server, "materials/baize-normal.ktx2", false)),
            metallic_roughness_texture: Some(baize_orm.clone()),
            occlusion_texture: Some(baize_orm),
            perceptual_roughness: 1.0,
            metallic: 0.0,
            reflectance: 0.30,
            uv_transform: Affine2::from_scale(Vec2::splat(1.0 / 0.096)),
            ..default()
        };
        let timber_orm = texture(server, "materials/timber-orm.ktx2", false);
        let maple_orm = texture(server, "materials/maple-orm.ktx2", false);
        let hide_color = texture(server, "materials/pocket-hide-color.ktx2", true);
        let hide_normal = texture(server, "materials/pocket-hide-normal.ktx2", false);
        let hide_orm = texture(server, "materials/pocket-hide-orm.ktx2", false);
        let hide_depth = texture(server, "materials/pocket-hide-depth.ktx2", false);
        let resin = |image| ExtendedMaterial {
            base: StandardMaterial {
                base_color_texture: Some(texture(server, image, true)),
                perceptual_roughness: 0.032,
                metallic: 0.0,
                reflectance: 0.62,
                clearcoat: 1.0,
                clearcoat_perceptual_roughness: 0.012,
                ..default()
            },
            extension: ResinBallExtension::default(),
        };
        Self {
            cushion: baize_materials.add(ExtendedMaterial {
                base: StandardMaterial {
                    base_color: Color::srgb(0.95, 0.99, 0.97),
                    ..cloth_base.clone()
                },
                extension: BaizeExtension::cushion(),
            }),
            cloth: baize_materials.add(ExtendedMaterial {
                base: cloth_base,
                extension: BaizeExtension::bed(),
            }),
            cushion_ao: materials.add(StandardMaterial {
                base_color: Color::WHITE,
                unlit: true,
                alpha_mode: AlphaMode::Blend,
                ..default()
            }),
            markings: materials.add(StandardMaterial {
                base_color: Color::srgba(0.90, 0.95, 0.92, 0.44),
                perceptual_roughness: 0.94,
                metallic: 0.0,
                reflectance: 0.22,
                alpha_mode: AlphaMode::Blend,
                ..default()
            }),
            walnut: materials.add(StandardMaterial {
                base_color: Color::srgb(0.66, 0.54, 0.46),
                base_color_texture: Some(texture(server, "materials/timber-color.ktx2", true)),
                normal_map_texture: Some(texture(server, "materials/timber-normal.ktx2", false)),
                metallic_roughness_texture: Some(timber_orm.clone()),
                occlusion_texture: Some(timber_orm),
                depth_map: Some(texture(server, "materials/timber-depth.ktx2", false)),
                parallax_depth_scale: 0.0020,
                parallax_mapping_method: ParallaxMappingMethod::Relief { max_steps: 4 },
                perceptual_roughness: 1.0,
                metallic: 0.0,
                reflectance: 0.46,
                clearcoat: 0.90,
                clearcoat_perceptual_roughness: 0.065,
                uv_transform: Affine2::from_scale(Vec2::new(1.0 / 0.68, 1.0 / 0.15)),
                ..default()
            }),
            maple: materials.add(StandardMaterial {
                base_color_texture: Some(texture(server, "materials/maple-color.ktx2", true)),
                normal_map_texture: Some(texture(server, "materials/maple-normal.ktx2", false)),
                metallic_roughness_texture: Some(maple_orm.clone()),
                occlusion_texture: Some(maple_orm),
                perceptual_roughness: 1.0,
                metallic: 0.0,
                reflectance: 0.48,
                clearcoat: 0.52,
                clearcoat_perceptual_roughness: 0.16,
                ..default()
            }),
            hide: materials.add(StandardMaterial {
                base_color: Color::srgb(0.72, 0.62, 0.56),
                base_color_texture: Some(hide_color.clone()),
                normal_map_texture: Some(hide_normal.clone()),
                metallic_roughness_texture: Some(hide_orm.clone()),
                occlusion_texture: Some(hide_orm.clone()),
                depth_map: Some(hide_depth),
                parallax_depth_scale: 0.0042,
                parallax_mapping_method: ParallaxMappingMethod::Relief { max_steps: 4 },
                perceptual_roughness: 1.0,
                metallic: 0.0,
                reflectance: 0.38,
                clearcoat: 0.22,
                clearcoat_perceptual_roughness: 0.24,
                uv_transform: Affine2::from_scale(Vec2::splat(1.0 / 0.068)),
                ..default()
            }),
            lining: materials.add(StandardMaterial {
                base_color: Color::srgb(0.36, 0.34, 0.33),
                base_color_texture: Some(hide_color),
                normal_map_texture: Some(hide_normal),
                metallic_roughness_texture: Some(hide_orm.clone()),
                occlusion_texture: Some(hide_orm),
                perceptual_roughness: 1.0,
                metallic: 0.0,
                uv_transform: Affine2::from_scale(Vec2::splat(1.0 / 0.068)),
                ..default()
            }),
            shadow: materials.add(finish([14, 12, 11], 0.96, 0.0)),
            thread: materials.add(finish([226, 188, 130], 0.72, 0.0)),
            cord: materials.add(finish([164, 136, 100], 0.86, 0.0)),
            brass: materials.add(StandardMaterial {
                base_color: Color::srgb_u8(218, 178, 110),
                perceptual_roughness: 0.16,
                metallic: 0.94,
                anisotropy_strength: 0.55,
                ..default()
            }),
            ivory: materials.add(StandardMaterial {
                base_color: Color::srgb_u8(242, 236, 212),
                perceptual_roughness: 0.14,
                metallic: 0.0,
                reflectance: 0.56,
                clearcoat: 0.78,
                clearcoat_perceptual_roughness: 0.09,
                ..default()
            }),
            chalk: materials.add(finish([52, 108, 124], 0.96, 0.0)),
            leather: materials.add(finish([68, 42, 28], 0.64, 0.0)),
            cue_ball: ball_materials.add(resin("materials/cue-ball.ktx2")),
            object_ball: ball_materials.add(resin("materials/one-ball.ktx2")),
            extra_balls: [
                [35, 78, 166],
                [177, 46, 47],
                [111, 67, 142],
                [229, 110, 34],
                [37, 113, 73],
                [127, 48, 59],
                [33, 36, 40],
            ]
            .map(|rgb| {
                ball_materials.add(ExtendedMaterial {
                    base: StandardMaterial {
                        base_color: Color::srgb_u8(rgb[0], rgb[1], rgb[2]),
                        perceptual_roughness: 0.032,
                        metallic: 0.0,
                        reflectance: 0.62,
                        clearcoat: 1.0,
                        clearcoat_perceptual_roughness: 0.012,
                        ..default()
                    },
                    extension: ResinBallExtension::default(),
                })
            }),
        }
    }
}

fn point(p: Point, y: f32) -> Vec3 {
    Vec3::new(p.x, y, p.z)
}

fn close(ring: &[Vec3]) -> Vec<Vec3> {
    ring.iter().copied().chain([ring[0]]).collect()
}

fn inside_bed(p: Vec3, polygon: &[Point]) -> bool {
    let mut inside = false;
    for (&a, &b) in polygon.iter().zip(polygon.iter().cycle().skip(1)) {
        if (a.z > p.z) != (b.z > p.z) {
            let ix = a.x + (p.z - a.z) * (b.x - a.x) / (b.z - a.z);
            if p.x < ix {
                inside = !inside;
            }
        }
    }
    inside
}

fn max_reach_in_bed(origin: Vec3, dir: Vec3, max_dist: f32, margin: f32, bed: &[Point]) -> f32 {
    if !inside_bed(origin, bed) {
        return 0.0;
    }
    if inside_bed(origin + dir * (max_dist + margin), bed) {
        return max_dist;
    }
    let mut lo = 0.0_f32;
    let mut hi = max_dist + margin;
    for _ in 0..8 {
        let mid = 0.5 * (lo + hi);
        if inside_bed(origin + dir * mid, bed) {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    (lo - margin).max(0.0)
}

#[derive(Default)]
struct Surface {
    cloth: SurfaceMesh,
    cushion: SurfaceMesh,
    cushion_ao: SurfaceMesh,
    markings: SurfaceMesh,
    wood: SurfaceMesh,
    hide: SurfaceMesh,
    lining: SurfaceMesh,
    shadow: SurfaceMesh,
    thread: SurfaceMesh,
    basket: SurfaceMesh,
    sights: SurfaceMesh,
    brass: SurfaceMesh,
}

impl Surface {
    fn bed(&mut self, outline: &[Point], bed: f32) {
        let top: Vec<_> = outline.iter().map(|&p| point(p, bed)).collect();
        self.cloth.cap(&top, |p| p.xz());
        let top = close(&top);
        // The short wrapped edge meets the top of the lining along each mouth.
        let lower: Vec<_> = top.iter().map(|p| p.with_y(bed - 0.008)).collect();
        self.cloth.band(&top, &lower, |a, b| Vec3::Y.cross(b - a));
    }

    fn rail(&mut self, rail: &RailProfile, bed: f32, ball_radius: f32) {
        let [start, end] = rail.backing.map(|p| point(p, bed));
        let axis = (end - start).normalize();
        let outward = Vec3::Y.cross(axis);
        let path: Vec<_> = rail.face.iter().map(|&p| point(p, bed)).collect();
        let right: Vec<_> = (0..path.len())
            .map(|i| {
                let a = path[i.saturating_sub(1)];
                let b = path[(i + 1).min(path.len() - 1)];
                // Bisect the two unit segment normals. The arc ends meet long straight segments.
                let tangent = (path[i] - a).normalize_or_zero() + (b - path[i]).normalize_or_zero();
                Vec3::Y.cross(tangent.normalize())
            })
            .collect();
        // The outermost contact line is exactly the solver's nose at ball-centre height.
        let layer = |inset, height| {
            path.iter()
                .zip(&right)
                .map(|(&p, &n)| p + n * inset + Vec3::Y * height)
                .collect::<Vec<Vec3>>()
        };
        let mut last = layer(0.012, -0.003);
        for (inset, height) in [
            (0.002, ball_radius - 0.006),
            (0.0, ball_radius),
            (0.0014, ball_radius + 0.004),
            (0.0065, 0.038),
            (0.010, 0.040),
        ] {
            let row = layer(inset, height);
            self.cushion
                .band(&last, &row, |a, b| (b - a).cross(Vec3::Y) + Vec3::Y * 0.001);
            last = row;
        }
        let n = last.len() - 1;
        let cap_y = bed + 0.042;
        last.extend([end.with_y(cap_y), start.with_y(cap_y)]);
        self.cushion.cap(&last, |p| p.xz());
        for (i, backing, facing) in [(0, start, -axis), (n, end, axis)] {
            let v = [
                last[i],
                backing.with_y(cap_y),
                backing.with_y(bed - 0.003),
                path[i].with_y(bed - 0.003),
            ];
            self.cushion
                .quad(v, v.map(|p| Vec2::new(p.dot(outward), p.y)), facing);
        }

        // Sweep this milled cross-section down each rail. Support loops keep
        // the wide flat top and vertical skirt optically flat under clearcoat
        // while letting the milled chamfers smooth seamlessly.
        let rail_point =
            |origin: Vec3, distance, height| origin + outward * distance + Vec3::Y * height;
        let profile: [(f32, f32); 14] = [
            (0., 0.037),
            (0.0014, 0.041),
            (0.004, 0.0426),
            (0.0065, 0.0426),
            (WOOD_WIDTH - 0.0085, 0.0426),
            (WOOD_WIDTH - 0.006, 0.0426),
            (WOOD_WIDTH - 0.003, 0.0418),
            (WOOD_WIDTH - 0.001, 0.0398),
            (WOOD_WIDTH, 0.037),
            (WOOD_WIDTH, 0.0345),
            (WOOD_WIDTH, -0.0055),
            (WOOD_WIDTH, -0.008),
            (WOOD_WIDTH - 0.0018, -0.011),
            (WOOD_WIDTH - 0.005, -0.013),
        ];
        let length = start.distance(end);
        let mut v0 = 0.0;
        for pair in profile.windows(2) {
            let [(d0, h0), (d1, h1)] = [pair[0], pair[1]];
            let v1 = v0 + (d1 - d0).hypot(h1 - h0);
            let points = [
                rail_point(start, d0, h0),
                rail_point(end, d0, h0),
                rail_point(end, d1, h1),
                rail_point(start, d1, h1),
            ];
            let uv = [
                Vec2::new(0., v0),
                Vec2::new(length, v0),
                Vec2::new(length, v1),
                Vec2::new(0., v1),
            ];
            self.wood
                .quad(points, uv, outward * (h0 - h1) + Vec3::Y * (d1 - d0));
            v0 = v1;
        }
        let accent = [
            rail_point(start, WOOD_WIDTH + 0.0002, -0.005),
            rail_point(end, WOOD_WIDTH + 0.0002, -0.005),
            rail_point(end, WOOD_WIDTH + 0.0002, -0.0065),
            rail_point(start, WOOD_WIDTH + 0.0002, -0.0065),
        ];
        self.brass
            .quad(accent, accent.map(|p| Vec2::new(p.dot(axis), p.y)), outward);
        for ratio in [0.25, 0.50, 0.75] {
            let p = rail_point(start.lerp(end, ratio), 0.036, 0.0427);
            let diamond = [
                p + axis * 0.005,
                p + outward * 0.007,
                p - axis * 0.005,
                p - outward * 0.007,
            ];
            self.sights.quad(diamond, diamond.map(|p| p.xz()), Vec3::Y);
        }
    }

    /// Soft ambient-occlusion shadow tucked under the overhanging cushion nose,
    /// clamped inside the cloth cutout so it never spans a pocket mouth.
    fn cushion_ao(&mut self, rail: &RailProfile, bed_outline: &[Point], bed: f32) {
        if rail.face.len() < 4 {
            return;
        }
        const TINT: [f32; 3] = [0.004, 0.028, 0.016];
        const MAX_INWARD: f32 = 0.032;
        const MAX_UNDER: f32 = 0.011;
        let y = bed + 0.00018;
        let path: Vec<_> = rail.face.iter().map(|&p| point(p, y)).collect();
        let right: Vec<_> = (0..path.len())
            .map(|i| {
                let a = path[i.saturating_sub(1)];
                let b = path[(i + 1).min(path.len() - 1)];
                let tangent = (path[i] - a).normalize_or_zero() + (b - path[i]).normalize_or_zero();
                Vec3::Y.cross(tangent.normalize())
            })
            .collect();
        let inner_range = 1..(path.len() - 1);
        let count = inner_range.len();
        let mut rows: [Vec<(Vec3, [f32; 4])>; 4] = Default::default();
        for (idx, k) in inner_range.enumerate() {
            let p = path[k];
            let outward_dir = right[k];
            let inward_dir = -outward_dir;
            let reach_in = max_reach_in_bed(p, inward_dir, MAX_INWARD, 0.002, bed_outline);
            let reach_out = max_reach_in_bed(p, outward_dir, MAX_UNDER, 0.001, bed_outline);
            let edge_dist = idx.min(count - 1 - idx);
            let fade = match edge_dist {
                0 => 0.0,
                1 => 0.35,
                2 => 0.72,
                _ => 1.0,
            };
            let samples = [
                (p + outward_dir * reach_out, 0.34 * fade),
                (p + inward_dir * (reach_in * 0.06), 0.28 * fade),
                (p + inward_dir * (reach_in * 0.42), 0.10 * fade),
                (p + inward_dir * reach_in, 0.0),
            ];
            for (row, (pos, alpha)) in rows.iter_mut().zip(samples) {
                row.push((pos, [TINT[0], TINT[1], TINT[2], alpha]));
            }
        }
        for pair in rows.windows(2) {
            for (a, b) in pair[0].windows(2).zip(pair[1].windows(2)) {
                let pts = [a[0].0, a[1].0, b[1].0, b[0].0];
                let cols = [a[0].1, a[1].1, b[1].1, b[0].1];
                self.cushion_ao
                    .quad_colored(pts, pts.map(|p| p.xz()), cols, Vec3::Y);
            }
        }
    }

    /// Authentic Chinese 8-ball chalk markings: straight baulk line and head,
    /// center, and foot spots sitting cleanly on the cloth without overlap.
    fn markings(&mut self, table: &TableSpec) {
        let y = table.height_m + 0.00012;
        let baulk_x = -table.length_m * 0.25;
        let half_w = 0.00075;
        let half_z = table.width_m * 0.5 - 0.004;
        let head_r = 0.0045;
        for (z0, z1) in [(-half_z, -head_r), (head_r, half_z)] {
            let seg = [
                Vec3::new(baulk_x - half_w, y, z0),
                Vec3::new(baulk_x + half_w, y, z0),
                Vec3::new(baulk_x + half_w, y, z1),
                Vec3::new(baulk_x - half_w, y, z1),
            ];
            self.markings.quad(seg, seg.map(|p| p.xz()), Vec3::Y);
        }
        const SPOT_STEPS: usize = 24;
        for (x, radius) in [
            (baulk_x, head_r),
            (0.0, 0.0045),
            (table.length_m * 0.25, 0.0055),
        ] {
            let ring: Vec<Vec3> = (0..SPOT_STEPS)
                .map(|i| {
                    let angle = std::f32::consts::TAU * i as f32 / SPOT_STEPS as f32;
                    Vec3::new(x + radius * angle.cos(), y, radius * angle.sin())
                })
                .collect();
            self.markings.cap(&ring, |p| p.xz());
        }
    }

    fn pocket(
        &mut self,
        pocket: &Pocket,
        previous: &RailProfile,
        next: &RailProfile,
        bed_outline: &[Point],
        bed: f32,
    ) {
        let [a, b] = pocket.capture.map(|p| point(p, bed));
        let center = (a + b) * 0.5;
        let radius = a.distance(b) * 0.5;
        let tangent = (a - b).normalize();
        let outward = point(pocket.outward, 0.);
        let directions: Vec<_> = (0..=ARC_STEPS)
            .map(|i| {
                let t = PI * i as f32 / ARC_STEPS as f32;
                tangent * t.cos() + outward * t.sin()
            })
            .collect();
        let arc = |offset, height| {
            directions
                .iter()
                .map(|&v| center + v * (radius + offset) + Vec3::Y * height)
                .collect::<Vec<Vec3>>()
        };
        let toward_well = |a: Vec3, b: Vec3| (center - (a + b) * 0.5).with_y(0.);
        let inner = arc(0., 0.016);
        let lower = arc(0., 0.033);
        self.hide.band(&inner, &lower, toward_well);
        let shoulder = arc(0.0015, 0.0385);
        self.hide.band(&lower, &shoulder, |a, b| {
            toward_well(a, b) + Vec3::Y * radius * 0.4
        });
        let roll = arc(0.0032, 0.0410);
        self.hide.band(&shoulder, &roll, |a, b| {
            toward_well(a, b) + Vec3::Y * radius * 0.8
        });
        let top = arc(0.0058, 0.0423);
        self.hide.band(&roll, &top, |a, b| {
            toward_well(a, b) + Vec3::Y * radius * 1.4
        });
        let rail_edge = |rail: &RailProfile, end: usize| {
            let [a, b] = rail.backing.map(|p| point(p, bed + 0.0423));
            [a, b][end] + Vec3::Y.cross((b - a).normalize()) * WOOD_WIDTH
        };
        let start = rail_edge(next, 0);
        let end = rail_edge(previous, 1);
        let prev_axis = point(previous.backing[1] - previous.backing[0], 0.).normalize();
        let next_axis = point(next.backing[1] - next.backing[0], 0.).normalize();
        let mut rim = top.clone();
        rim.extend([point(next.backing[0], bed + 0.0423), start]);
        if prev_axis.dot(next_axis).abs() < 0.5 {
            let corner = end + prev_axis * (start - end).dot(prev_axis);
            let r = (start - corner).length().min((end - corner).length()) * 0.62;
            let p = corner + (start - corner).normalize() * r;
            let q = corner + (end - corner).normalize() * r;
            for i in 0..=12 {
                let t = i as f32 / 12.;
                rim.push(p.lerp(corner, t).lerp(corner.lerp(q, t), t));
            }
        }
        rim.extend([end, point(previous.backing[1], bed + 0.0423)]);
        let end_index = rim.len() - 1;
        let outer = &mut rim[ARC_STEPS + 2..end_index];
        let shoulder: Vec<_> = outer.iter().map(|&p| p.with_y(bed + 0.039)).collect();
        for i in 0..outer.len() {
            let toward_start = (shoulder[i] - shoulder[i.saturating_sub(1)]).normalize_or_zero();
            let toward_end =
                (shoulder[(i + 1).min(outer.len() - 1)] - shoulder[i]).normalize_or_zero();
            let mut inside = Vec3::Y.cross((toward_start + toward_end).normalize());
            if inside.dot(center - outer[i]) < 0.0 {
                inside = -inside;
            }
            outer[i] += inside * 0.003;
        }
        self.hide.band(outer, &shoulder, |a, b| {
            ((a + b) * 0.5 - center).with_y(0.) + Vec3::Y * radius
        });
        let lowered: Vec<_> = shoulder.iter().map(|&p| p.with_y(bed - 0.013)).collect();
        self.hide.band(&shoulder, &lowered, |a, b| {
            ((a + b) * 0.5 - center).with_y(0.)
        });
        self.hide.cap(&rim, |p| p.xz());
        // Saddle stitching follows the turned edge, with each thread sitting on the hide.
        let stitch_count = (PI * (radius + 0.01) / 0.0055) as usize;
        for i in 1..stitch_count - 1 {
            let angle = (i as f32 + 0.5) * PI / stitch_count as f32;
            if (radius + 0.010) * angle.cos().abs() > radius - 0.002 {
                continue;
            }
            let normal = tangent * angle.cos() + outward * angle.sin();
            let along = -tangent * angle.sin() + outward * angle.cos();
            let p = center + normal * (radius + 0.010) + Vec3::Y * 0.0426;
            let points = [
                p - along * 0.0018 - normal * 0.00045,
                p + along * 0.0018 - normal * 0.00045,
                p + along * 0.0018 + normal * 0.00045,
                p - along * 0.0018 + normal * 0.00045,
            ];
            self.thread.quad(points, points.map(|p| p.xz()), Vec3::Y);
        }

        // Join the back semicircle to the actual cloth cutout. The loop is open
        // from the playing surface down to the recessed bowl, including its shelf.
        let back = arc(0., -0.008);
        self.lining.band(&inner, &back, toward_well);
        // The jaw rolls back above and below its contact nose. Cover its
        // underside right through to the throat so no exterior net shows through.
        for (mouth, throat, side) in [
            (pocket.mouth[0], a, tangent),
            (pocket.mouth[1], b, -tangent),
        ] {
            let lip = [point(mouth, bed - 0.008), throat.with_y(bed - 0.008)];
            let folded = lip.map(|p| p.with_y(bed + 0.028) + side * 0.0005);
            self.lining.band(&lip, &folded, |_, _| -side);
        }
        let [left, right] = pocket.mouth;
        let start = bed_outline
            .iter()
            .position(|&p| p == left)
            .expect("mouth starts on cloth");
        let end = bed_outline
            .iter()
            .position(|&p| p == right)
            .expect("mouth ends on cloth");
        let cut: Vec<_> = bed_outline
            .iter()
            .cycle()
            .skip(start)
            .take((end + bed_outline.len() - start) % bed_outline.len() + 1)
            .map(|&p| point(p, bed - 0.008))
            .collect();
        let mut throat = back;
        throat.extend(cut.into_iter().rev());
        let throat = close(&throat);
        let well_center = center - outward * 0.014;
        let depth_layer = |scale, height| {
            throat
                .iter()
                .map(|&p| well_center.lerp(p, scale).with_y(bed + height))
                .collect::<Vec<_>>()
        };
        let middle = depth_layer(1.02, -0.063);
        let deep = depth_layer(0.82, -0.119);
        let floor = depth_layer(0.45, -0.162);
        // Below the cutout, a flange supports the rolled cloth and closes the
        // gap where its shelf meets the underside of the curved cushion jaws.
        let flange = depth_layer(1.55, -0.009);
        self.shadow.band(&throat, &flange, |_, _| Vec3::Y);
        self.lining.band(&throat, &middle, toward_well);
        self.shadow.band(&middle, &deep, toward_well);
        self.shadow
            .band(&deep, &floor, |a, b| toward_well(a, b) + Vec3::Y * radius);
        self.shadow.cap(&floor[..floor.len() - 1], |p| p.xz());
        self.basket(well_center, radius, tangent, outward);
    }

    /// The recessed lining is visible from above. From beside the cabinet the
    /// laced drop net is visible through the opening under each leather pocket.
    fn basket(&mut self, center: Vec3, radius: f32, tangent: Vec3, outward: Vec3) {
        let profile = [
            (1.44, -0.024),
            (1.42, -0.052),
            (1.38, -0.080),
            (1.26, -0.109),
            (1.10, -0.137),
            (0.91, -0.164),
            (0.64, -0.19),
            (0.35, -0.207),
            (0.09, -0.213),
        ];
        const STRANDS: usize = 12;
        let delta = 2.0 * PI / STRANDS as f32;
        let point = |angle: f32, (scale, height)| {
            center
                + Vec3::Y * height
                + (tangent * angle.cos() + outward * angle.sin()) * (radius * scale)
        };
        for (row, pair) in profile.windows(2).enumerate() {
            let offset = (row % 2) as f32 * 0.5;
            for i in 0..STRANDS {
                let angle = (i as f32 + offset) * delta;
                let start = point(angle, pair[0]);
                for offset in [-0.5, 0.5] {
                    self.basket
                        .cord(start, point(angle + delta * offset, pair[1]), 0.0010);
                }
                if row == 0 {
                    self.basket
                        .cord(start, point(angle + delta, pair[0]), 0.0017);
                }
            }
        }
    }
}

pub fn build_surface(
    commands: &mut Commands,
    meshes: &mut Assets<Mesh>,
    palette: &Palette,
    parent: Entity,
    table: &TableSpec,
) {
    let geo = table.geometry();
    let mut s = Surface::default();
    s.bed(&geo.bed_outline, table.height_m);
    for rail in &geo.rails {
        s.rail(rail, table.height_m, table.ball_radius_m);
        s.cushion_ao(rail, &geo.bed_outline, table.height_m);
    }
    s.markings(table);
    for (i, pocket) in geo.pockets.iter().enumerate() {
        let prev = (i + geo.rails.len() - 1) % geo.rails.len();
        s.pocket(
            pocket,
            &geo.rails[prev],
            &geo.rails[i],
            &geo.bed_outline,
            table.height_m,
        );
    }
    s.lining.shade_well(table.height_m);
    s.shadow.shade_well(table.height_m);
    for (geometry, material, name) in [
        (s.cloth, &palette.cloth, "Playing cloth"),
        (s.cushion, &palette.cushion, "Cushion noses"),
    ] {
        commands.spawn((
            Name::new(name),
            ChildOf(parent),
            Mesh3d(meshes.add(geometry.finish())),
            MeshMaterial3d(material.clone()),
        ));
    }
    for (geometry, material, name) in [
        (s.wood, &palette.walnut, "Milled timber rails"),
        (s.hide, &palette.hide, "Turned pocket hides"),
        (s.lining, &palette.lining, "Pocket linings"),
        (s.shadow, &palette.shadow, "Recessed pocket wells"),
        (s.sights, &palette.ivory, "Rail sights"),
        (s.thread, &palette.thread, "Saddle stitching"),
        (s.basket, &palette.cord, "Laced drop pockets"),
        (s.brass, &palette.brass, "Rail pinstripe"),
    ] {
        commands.spawn((
            Name::new(name),
            ChildOf(parent),
            Mesh3d(meshes.add(geometry.finish())),
            MeshMaterial3d(material.clone()),
        ));
    }
    for (geometry, material, name) in [
        (s.markings, &palette.markings, "Cloth markings"),
        (
            s.cushion_ao,
            &palette.cushion_ao,
            "Cushion contact occlusion",
        ),
    ] {
        commands.spawn((
            Name::new(name),
            ChildOf(parent),
            Mesh3d(meshes.add(geometry.finish())),
            MeshMaterial3d(material.clone()),
            NotShadowCaster,
        ));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::{
        image::{CompressedImageFormats, ktx2_buffer_to_image},
        mesh::VertexAttributeValues,
    };
    use std::path::Path;

    #[test]
    fn shipped_finishes_decode_with_all_mip_levels() {
        let directory = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/materials");
        for file in std::fs::read_dir(directory).unwrap() {
            let path = file.unwrap().path();
            let name = path.file_name().unwrap().to_str().unwrap();
            let srgb = !name.contains("orm") && !name.contains("normal") && !name.contains("depth");
            let image = ktx2_buffer_to_image(
                &std::fs::read(&path).unwrap(),
                CompressedImageFormats::empty(),
                srgb,
            )
            .unwrap_or_else(|err| panic!("{name}: {err}"));
            let size = image.texture_descriptor.size;
            assert_eq!(
                image.texture_descriptor.mip_level_count,
                1 + size.width.max(size.height).ilog2(),
                "{name}"
            );
            assert_eq!(image.texture_descriptor.format.is_srgb(), srgb, "{name}");
        }
    }

    #[test]
    fn every_capture_chord_opens_onto_a_deep_well() {
        let table: TableSpec =
            ron::from_str(include_str!("../../../assets/tables/chinese-nine-foot.ron")).unwrap();
        let g = table.geometry();
        for (i, pocket) in g.pockets.iter().enumerate() {
            let mut s = Surface::default();
            s.pocket(
                pocket,
                &g.rails[(i + g.rails.len() - 1) % g.rails.len()],
                &g.rails[i],
                &g.bed_outline,
                table.height_m,
            );
            let p = point((pocket.capture[0] + pocket.capture[1]) * 0.5, 0.0).xz();
            let mut top = f32::NEG_INFINITY;
            for part in [s.hide, s.lining, s.shadow] {
                let mesh = part.finish();
                let Some(VertexAttributeValues::Float32x3(positions)) =
                    mesh.attribute(Mesh::ATTRIBUTE_POSITION)
                else {
                    unreachable!()
                };
                for face in positions.as_chunks::<3>().0 {
                    let [a, b, c] = face.map(Vec3::from);
                    let [u, v] = [(b - a).xz(), (c - a).xz()];
                    let denom = u.perp_dot(v);
                    if denom.abs() < 1e-9 {
                        continue;
                    }
                    let pos = p - a.xz();
                    let wb = pos.perp_dot(v) / denom;
                    let wc = u.perp_dot(pos) / denom;
                    if wb >= -1e-5 && wc >= -1e-5 && wb + wc <= 1.00001 {
                        top = top.max(a.y + (b.y - a.y) * wb + (c.y - a.y) * wc);
                    }
                }
            }
            assert!(
                top.is_finite() && top < table.height_m - 0.12,
                "{} has its first surface at {top}",
                pocket.id
            );
        }
    }

    #[test]
    fn cushion_ao_and_markings_build_cleanly_inside_bed() {
        let table: TableSpec =
            ron::from_str(include_str!("../../../assets/tables/chinese-nine-foot.ron")).unwrap();
        let g = table.geometry();
        let mut s = Surface::default();
        for rail in &g.rails {
            s.cushion_ao(rail, &g.bed_outline, table.height_m);
        }
        s.markings(&table);
        let ao = s.cushion_ao.finish();
        let Some(VertexAttributeValues::Float32x3(ao_pos)) = ao.attribute(Mesh::ATTRIBUTE_POSITION)
        else {
            panic!("cushion AO missing positions");
        };
        let Some(VertexAttributeValues::Float32x4(ao_col)) = ao.attribute(Mesh::ATTRIBUTE_COLOR)
        else {
            panic!("cushion AO missing vertex colors");
        };
        assert!(!ao_pos.is_empty());
        for (&p, &c) in ao_pos.iter().zip(ao_col) {
            if c[3] > 0.0 {
                assert!(
                    inside_bed(Vec3::from(p), &g.bed_outline),
                    "visible AO vertex outside bed: {p:?}"
                );
            }
        }
        let markings = s.markings.finish();
        let Some(VertexAttributeValues::Float32x3(m_pos)) =
            markings.attribute(Mesh::ATTRIBUTE_POSITION)
        else {
            panic!("markings missing positions");
        };
        assert!(!m_pos.is_empty());
        for &p in m_pos {
            assert!(
                inside_bed(Vec3::from(p), &g.bed_outline),
                "marking vertex outside bed: {p:?}"
            );
        }
    }
}
