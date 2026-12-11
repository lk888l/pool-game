use std::f32::consts::PI;

use bevy::{
    image::{ImageAddressMode, ImageLoaderSettings, ImageSampler, ImageSamplerDescriptor},
    light::NotShadowCaster,
    material::OpaqueRendererMethod,
    math::Affine2,
    pbr::ExtendedMaterial,
    prelude::*,
};
use billiards_domain::{Pocket, Point, RailProfile, TableSpec};

use crate::{
    mesh::SurfaceMesh,
    shaders::{BaizeExtension, BaizeMaterial, ResinBallMaterial, polished_resin},
};

const RAIL_CROWN: f32 = 0.052;
const HIDE_CROWN: f32 = RAIL_CROWN - 0.0007;
// Plan dimensions from the *straight nose*, not widths measured along the sloping cloth.
const END_RAIL_RUN: f32 = 0.140;
const SIDE_RAIL_RUN: f32 = 0.135;
const CLOTH_RUN: f32 = 0.060;
const SHOULDER_RUN: f32 = 0.008;
const SHOULDER_Y: f32 = 0.0405;
const SEAM_Y: f32 = RAIL_CROWN - 0.0006;
const ARC_STEPS: usize = 40;
const BALL_POLISH_NORMAL: &str = "materials/ball-normal.ktx2";
const BALL_POLISH_ORM: &str = "materials/ball-orm.ktx2";
const BALL_ROOM_SPECULAR: &str = "studio/ball-room-specular.ktx2";
const BALL_ROOM_DIFFUSE: &str = "studio/ball-room-diffuse.ktx2";

pub fn texture(server: &AssetServer, path: &'static str, srgb: bool) -> Handle<Image> {
    server
        .load_builder()
        .with_settings(move |s: &mut ImageLoaderSettings| {
            s.is_srgb = srgb;
            s.sampler = ImageSampler::Descriptor(ImageSamplerDescriptor {
                address_mode_u: ImageAddressMode::Repeat,
                address_mode_v: ImageAddressMode::Repeat,
                anisotropy_clamp: 8,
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
    pub wrap: Handle<StandardMaterial>,
    pub brass: Handle<StandardMaterial>,
    pub chrome: Handle<StandardMaterial>,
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
        // UV distances are metres. The yarn runs along U on both bed and cushion strips.
        let cloth_base = StandardMaterial {
            base_color_texture: Some(texture(server, "materials/baize-color.ktx2", true)),
            normal_map_texture: Some(texture(server, "materials/baize-normal.ktx2", false)),
            metallic_roughness_texture: Some(baize_orm.clone()),
            occlusion_texture: Some(baize_orm),
            perceptual_roughness: 1.0,
            metallic: 0.0,
            reflectance: 0.16,
            opaque_render_method: OpaqueRendererMethod::Forward,
            uv_transform: Affine2::from_scale(Vec2::splat(1.0 / 0.096)),
            ..default()
        };
        let timber_orm = texture(server, "materials/timber-orm.ktx2", false);
        let maple_orm = texture(server, "materials/maple-orm.ktx2", false);
        let hide_color = texture(server, "materials/pocket-hide-color.ktx2", true);
        let hide_normal = texture(server, "materials/pocket-hide-normal.ktx2", false);
        let hide_orm = texture(server, "materials/pocket-hide-orm.ktx2", false);
        let ball_normal = texture(server, BALL_POLISH_NORMAL, false);
        let ball_orm = texture(server, BALL_POLISH_ORM, false);
        let ball_room = server.load(BALL_ROOM_SPECULAR);
        let ball_irradiance = server.load(BALL_ROOM_DIFFUSE);
        let resin = |color, inlay| {
            polished_resin(
                color,
                inlay,
                ball_normal.clone(),
                ball_orm.clone(),
                ball_room.clone(),
                ball_irradiance.clone(),
            )
        };
        let inlay = |path| resin(Color::WHITE, Some(texture(server, path, true)));
        Self {
            cushion: baize_materials.add(ExtendedMaterial {
                base: StandardMaterial {
                    base_color: Color::srgb(0.98, 1.0, 0.97),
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
                base_color: Color::srgba(0.94, 0.96, 0.91, 0.22),
                perceptual_roughness: 0.95,
                metallic: 0.0,
                reflectance: 0.14,
                alpha_mode: AlphaMode::Blend,
                ..default()
            }),
            // JOY Q8 deep dark mahogany with crisp clearcoat lacquer over flat milled rails.
            walnut: materials.add(StandardMaterial {
                base_color: Color::WHITE,
                base_color_texture: Some(texture(server, "materials/timber-color.ktx2", true)),
                normal_map_texture: Some(texture(server, "materials/timber-normal.ktx2", false)),
                metallic_roughness_texture: Some(timber_orm.clone()),
                occlusion_texture: Some(timber_orm),
                perceptual_roughness: 1.0,
                metallic: 0.0,
                reflectance: 0.42,
                clearcoat: 0.52,
                clearcoat_perceptual_roughness: 0.085,
                uv_transform: Affine2::from_scale(Vec2::new(1.0 / 0.78, 1.0 / 0.18)),
                ..default()
            }),
            maple: materials.add(StandardMaterial {
                base_color_texture: Some(texture(server, "materials/maple-color.ktx2", true)),
                normal_map_texture: Some(texture(server, "materials/maple-normal.ktx2", false)),
                metallic_roughness_texture: Some(maple_orm.clone()),
                occlusion_texture: Some(maple_orm),
                perceptual_roughness: 1.0,
                metallic: 0.0,
                reflectance: 0.34,
                clearcoat: 0.24,
                clearcoat_perceptual_roughness: 0.22,
                ..default()
            }),
            wrap: materials.add(StandardMaterial {
                base_color: Color::srgb_u8(24, 24, 26),
                perceptual_roughness: 0.78,
                metallic: 0.0,
                reflectance: 0.24,
                ..default()
            }),
            // JOY Q8 warm champagne-tan / light-camel mechanically molded calfskin cowhide.
            hide: materials.add(StandardMaterial {
                base_color: Color::WHITE,
                base_color_texture: Some(hide_color.clone()),
                normal_map_texture: Some(hide_normal.clone()),
                metallic_roughness_texture: Some(hide_orm.clone()),
                occlusion_texture: Some(hide_orm.clone()),
                perceptual_roughness: 1.0,
                metallic: 0.0,
                reflectance: 0.32,
                clearcoat: 0.08,
                clearcoat_perceptual_roughness: 0.36,
                uv_transform: Affine2::from_scale(Vec2::splat(1.0 / 0.078)),
                ..default()
            }),
            // Inner pocket cheek lining matching hide seamlessly at the upper rim,
            // smoothly shaded downward into the well by shade_well().
            lining: materials.add(StandardMaterial {
                base_color: Color::srgb(0.98, 0.97, 0.95),
                base_color_texture: Some(hide_color),
                normal_map_texture: Some(hide_normal),
                metallic_roughness_texture: Some(hide_orm.clone()),
                occlusion_texture: Some(hide_orm),
                perceptual_roughness: 1.0,
                metallic: 0.0,
                reflectance: 0.16,
                uv_transform: Affine2::from_scale(Vec2::splat(1.0 / 0.078)),
                ..default()
            }),
            shadow: materials.add(finish([10, 9, 8], 0.96, 0.0)),
            thread: materials.add(finish([226, 212, 186], 0.80, 0.0)),
            // JOY Q8 crisp white braided cotton drop pocket net (白色棉线网兜).
            cord: materials.add(StandardMaterial {
                base_color: Color::srgb_u8(242, 238, 230),
                perceptual_roughness: 0.88,
                metallic: 0.0,
                reflectance: 0.18,
                ..default()
            }),
            // Warm rose-champagne gold matching the JOY Q8 legs & upper trim band.
            brass: materials.add(StandardMaterial {
                base_color: Color::srgb_u8(232, 186, 126),
                perceptual_roughness: 0.22,
                metallic: 0.90,
                anisotropy_strength: 0.30,
                ..default()
            }),
            chrome: materials.add(StandardMaterial {
                base_color: Color::srgb_u8(214, 218, 224),
                perceptual_roughness: 0.14,
                metallic: 0.96,
                anisotropy_strength: 0.38,
                ..default()
            }),
            ivory: materials.add(StandardMaterial {
                base_color: Color::srgb_u8(242, 236, 214),
                perceptual_roughness: 0.14,
                metallic: 0.0,
                reflectance: 0.50,
                clearcoat: 0.55,
                clearcoat_perceptual_roughness: 0.10,
                ..default()
            }),
            chalk: materials.add(finish([38, 94, 128], 0.96, 0.0)),
            leather: materials.add(finish([56, 34, 22], 0.62, 0.0)),
            cue_ball: ball_materials.add(inlay("materials/cue-ball.ktx2")),
            object_ball: ball_materials.add(inlay("materials/one-ball.ktx2")),
            // Authentic Aramith Tournament TV Pro-Cup set colors (2-blue, 3-red,
            // signature TV 4-pink, 5-orange, 6-green, signature TV 7-caramel, 8-black).
            extra_balls: [
                [16, 68, 184],
                [216, 20, 22],
                [242, 116, 154],
                [246, 86, 12],
                [12, 116, 58],
                [148, 72, 24],
                [12, 13, 16],
            ]
            .map(|rgb| ball_materials.add(resin(Color::srgb_u8(rgb[0], rgb[1], rgb[2]), None))),
        }
    }
}

fn point(p: Point, y: f32) -> Vec3 {
    Vec3::new(p.x, y, p.z)
}

pub fn outer_rail_size(table: &TableSpec) -> Vec2 {
    Vec2::new(
        table.length_m + 2.0 * END_RAIL_RUN,
        table.width_m + 2.0 * SIDE_RAIL_RUN,
    )
}

struct RailTop {
    seam: [Vec3; 2], // At bed height, for offsets shared by cloth, wood and pocket hide.
    axis: Vec3,
    outward: Vec3,
    wood_run: f32,
}

impl RailTop {
    fn new(rail: &RailProfile, bed: f32) -> Self {
        let [a, b] = rail.backing.map(|p| point(p, bed));
        let axis = (b - a).normalize();
        let outward = Vec3::Y.cross(axis);
        let nose = rail
            .face
            .iter()
            .map(|&p| (point(p, bed) - a).dot(outward))
            .fold(f32::INFINITY, f32::min);
        let offset = outward * (nose + CLOTH_RUN);
        // The leather laps the ends, not the full width of a second cushion facing.
        let lap = axis * 0.010;
        let total_run = if outward.x.abs() > 0.5 {
            END_RAIL_RUN
        } else {
            SIDE_RAIL_RUN
        };
        Self {
            seam: [a + offset + lap, b + offset - lap],
            axis,
            outward,
            wood_run: total_run - CLOTH_RUN,
        }
    }

    fn return_radius(&self) -> f32 {
        0.020_f32.min(self.seam[0].distance(self.seam[1]) * 0.25)
    }

    /// The routed timber turns away from the nose at each pocket. Sample from
    /// the end cut back to the tangent on the straight seam.
    fn seam_return(&self, end: usize) -> [Vec3; 7] {
        let r = self.return_radius();
        let inward = if end == 0 { self.axis } else { -self.axis };
        std::array::from_fn(|i| {
            let (s, c) = (i as f32 * PI / 12.0).sin_cos();
            self.seam[end] + inward * (r * (1.0 - c)) + self.outward * (r * (1.0 - s))
        })
    }

    /// At a curved jaw the shoulder approaches the wood. Keep it on the same
    /// sloping plane as the straight top so triangulating the cap can't twist it.
    fn shoulder_lift(&self, shoulder: Vec3) -> f32 {
        let from_seam = (shoulder - self.seam[0]).dot(self.outward);
        (SEAM_Y - SHOULDER_Y) * (1.0 + from_seam / (CLOTH_RUN - SHOULDER_RUN))
    }
}

// Radial inset, elevation above the bed, and how much of the jaw's rise
// reaches each row. Pocket leather picks up these same rows at the throat.
fn nose_rows(radius: f32) -> [(f32, f32, f32); 7] {
    [
        (0.0050, radius - 0.010, 0.0),
        (0.0014, radius - 0.004, 0.0),
        (0.0, radius, 0.0),
        (0.0004, radius + 0.004, 0.0),
        (0.0014, radius + 0.007, 0.15),
        (0.0040, 0.0388, 0.55),
        (SHOULDER_RUN, SHOULDER_Y, 1.0),
    ]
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
        let top = RailTop::new(rail, bed);
        let [start, end] = top.seam;
        let (axis, outward) = (top.axis, top.outward);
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
        // Keep the actual contact line at ball-centre height; round only the
        // first 8 mm of the nose before stretching the cloth up to the timber.
        let layer = |inset, height, lift| {
            path.iter()
                .zip(&right)
                .map(|(&p, &n)| {
                    let rise = top.shoulder_lift(p + n * SHOULDER_RUN);
                    p + n * inset + Vec3::Y * (height + lift * rise)
                })
                .collect::<Vec<Vec3>>()
        };
        let mut last = layer(0.012, -0.003, 0.0);
        let mut wrap_v = 0.0;
        for (inset, height, lift) in nose_rows(ball_radius) {
            let row = layer(inset, height, lift);
            self.cushion.band_at(&last, &row, wrap_v, |a, b| {
                (b - a).cross(Vec3::Y) + Vec3::Y * 0.001
            });
            wrap_v += last[0].distance(row[0]);
            last = row;
        }
        let n = last.len() - 1;
        let cap_y = bed + SEAM_Y;
        let returns = [top.seam_return(0), top.seam_return(1)];
        last.extend([end, returns[1][6], returns[0][6], start].map(|p| p.with_y(cap_y)));
        let cloth_uv =
            |p: Vec3| Vec2::new((p - path[0]).dot(axis), (p - last[0]).dot(outward) + wrap_v);
        self.cushion.cap(&last, cloth_uv);
        for (arc, seat) in returns.iter().zip([start, end]) {
            let facing: Vec<_> = arc.iter().chain([&seat]).map(|p| p.with_y(cap_y)).collect();
            self.cushion.cap(&facing, cloth_uv);
        }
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

        // The cloth and inner bevel share an edge. The small highlight at this
        // joint comes from the cut in the timber, not a painted stripe or a gap.
        let rail_point =
            |origin: Vec3, distance, height| origin + outward * distance + Vec3::Y * height;
        let width = top.wood_run;
        let inner: Vec<_> = returns[0]
            .into_iter()
            .chain(returns[1].into_iter().rev())
            .collect();
        let wood_uv = |p: Vec3| {
            Vec2::new(
                (p - start).dot(axis),
                (p - start).dot(outward) + bed + RAIL_CROWN - p.y,
            )
        };
        let bevel = [
            (0.0, SEAM_Y - 0.001),
            (0.0, SEAM_Y),
            (0.0016, RAIL_CROWN),
            (0.003, RAIL_CROWN),
        ];
        for &[a, b] in inner.array_windows() {
            let normal = Vec3::Y.cross((b - a).normalize());
            for &[(d0, h0), (d1, h1)] in bevel.array_windows() {
                let pts = [
                    rail_point(a, d0, h0),
                    rail_point(b, d0, h0),
                    rail_point(b, d1, h1),
                    rail_point(a, d1, h1),
                ];
                self.wood.quad(
                    pts,
                    pts.map(wood_uv),
                    normal * (h0 - h1) + Vec3::Y * (d1 - d0),
                );
            }
        }
        let mut deck: Vec<_> = inner
            .iter()
            .map(|&p| rail_point(p, 0.003, RAIL_CROWN))
            .collect();
        deck.extend([end, start].map(|p| rail_point(p, width - 0.009, RAIL_CROWN)));
        self.wood.cap(&deck, wood_uv);
        let profile = [
            (width - 0.009, RAIL_CROWN),
            (width - 0.0045, RAIL_CROWN - 0.0004),
            (width - 0.0020, 0.0508),
            (width - 0.0006, 0.0490),
            (width, 0.0468),
            (width, 0.003),
            (width - 0.0008, 0.000),
            (width - 0.0023, -0.0025),
            (width - 0.005, -0.004),
        ];
        let length = start.distance(end);
        let mut v0 = width - 0.009;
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
        // Subtle rose-champagne gold lower edge fillet bridging the rail to the cabinet gold trim band.
        let accent = [
            rail_point(start, width - 0.0002, 0.0031),
            rail_point(end, width - 0.0002, 0.0031),
            rail_point(end, width - 0.0002, 0.0012),
            rail_point(start, width - 0.0002, 0.0012),
        ];
        self.brass
            .quad(accent, accent.map(|p| Vec2::new(p.dot(axis), p.y)), outward);
        // Subtle flush satin-brass aiming dots centered on the wide flat Q8 mahogany rail.
        for ratio in [0.25, 0.50, 0.75] {
            let p = rail_point(start.lerp(end, ratio), width * 0.50, RAIL_CROWN + 0.00012);
            const DOT_SIDES: usize = 12;
            let r = 0.0032;
            let ring: Vec<Vec3> = (0..DOT_SIDES)
                .map(|i| {
                    let ang = std::f32::consts::TAU * i as f32 / DOT_SIDES as f32;
                    p + axis * (r * ang.cos()) + outward * (r * ang.sin())
                })
                .collect();
            self.sights.cap(&ring, |q| q.xz());
        }
    }

    /// Soft ambient-occlusion shadow tucked under the overhanging cushion nose,
    /// clamped inside the cloth cutout so it never spans a pocket mouth.
    fn cushion_ao(&mut self, rail: &RailProfile, bed_outline: &[Point], bed: f32) {
        if rail.face.len() < 4 {
            return;
        }
        const TINT: [f32; 3] = [0.003, 0.018, 0.005];
        const MAX_INWARD: f32 = 0.036;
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
                (p + outward_dir * reach_out, 0.48 * fade),
                (p + inward_dir * (reach_in * 0.06), 0.36 * fade),
                (p + inward_dir * (reach_in * 0.42), 0.12 * fade),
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

    /// Authentic Chinese 8-ball chalk markings: crisp unbroken baulk line and
    /// head, center, and foot spots sitting cleanly on the cloth without overlap.
    fn markings(&mut self, table: &TableSpec) {
        let y = table.height_m + 0.00012;
        let baulk_x = -table.length_m * 0.25;
        let half_w = 0.00125;
        let half_z = table.width_m * 0.5 - 0.004;
        let head_r = 0.0046;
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
            (0.0, 0.0046),
            (table.length_m * 0.25, 0.0056),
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
        ball_radius: f32,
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
        // At each end the pressed roll meets the cushion at its actual
        // section. A constant semicircle would leave a slit beside the jaw.
        let prev_top = RailTop::new(previous, bed);
        let next_top = RailTop::new(next, bed);
        let prev_lift = prev_top.shoulder_lift(a + tangent * SHOULDER_RUN);
        let next_lift = next_top.shoulder_lift(b - tangent * SHOULDER_RUN);
        let [jaw_inner, _, jaw_nose, _, jaw_shoulder, jaw_roll, jaw_top] = nose_rows(ball_radius);
        let rolled_arc =
            |offset: f32, height: f32, (jaw_offset, jaw_height, lift): (f32, f32, f32)| {
                directions
                    .iter()
                    .map(|&dir| {
                        let side = dir.dot(tangent);
                        let blend = side.abs().powi(12);
                        let rise = if side > 0.0 { prev_lift } else { next_lift };
                        center
                            + dir * (radius + offset + (jaw_offset - offset) * blend)
                            + Vec3::Y * (height + (jaw_height + lift * rise - height) * blend)
                    })
                    .collect::<Vec<Vec3>>()
            };
        let toward_well = |a: Vec3, b: Vec3| (center - (a + b) * 0.5).with_y(0.);
        let inner = rolled_arc(0., 0.016, jaw_inner);
        let lower = rolled_arc(0., 0.034, jaw_nose);
        self.hide.band(&inner, &lower, toward_well);
        let shoulder = rolled_arc(0.0014, 0.0425, jaw_shoulder);
        self.hide.band(&lower, &shoulder, |a, b| {
            toward_well(a, b) + Vec3::Y * radius * 0.4
        });
        let roll = rolled_arc(0.0045, 0.0482, jaw_roll);
        self.hide.band(&shoulder, &roll, |a, b| {
            toward_well(a, b) + Vec3::Y * radius * 0.8
        });
        let top = rolled_arc(0.010, HIDE_CROWN, jaw_top);
        self.hide.band(&roll, &top, |a, b| {
            toward_well(a, b) + Vec3::Y * radius * 1.4
        });
        let rail_edge = |rail: &RailTop, i: usize| {
            rail.seam[i] + rail.outward * rail.wood_run + Vec3::Y * HIDE_CROWN
        };
        let start = rail_edge(&next_top, 0);
        let end = rail_edge(&prev_top, 1);
        let (prev_axis, next_axis) = (prev_top.axis, next_top.axis);
        let previous_seat = prev_top.seam[1] + Vec3::Y * SEAM_Y;
        let next_seat = next_top.seam[0] + Vec3::Y * SEAM_Y;
        let prev_return = previous_seat + prev_top.outward * prev_top.return_radius();
        let next_return = next_seat + next_top.outward * next_top.return_radius();
        let mut rim = top.clone();
        rim.extend([next_seat, next_return]);
        let outer_start = rim.len();
        rim.push(start);
        if prev_axis.dot(next_axis).abs() < 0.5 {
            let corner = end + prev_axis * (start - end).dot(prev_axis);
            let r = (start - corner).length().min((end - corner).length()) * 0.76;
            let p = corner + (start - corner).normalize() * r;
            let q = corner + (end - corner).normalize() * r;
            for i in 0..=12 {
                let t = i as f32 / 12.;
                rim.push(p.lerp(corner, t).lerp(corner.lerp(q, t), t));
            }
        } else {
            // Sample the side flap too, so its lower welt can curve under the hide.
            for i in 1..12 {
                rim.push(start.lerp(end, i as f32 / 12.0));
            }
        }
        rim.push(end);
        let outer_end = rim.len();
        rim.extend([prev_return, previous_seat]);
        let outer = &mut rim[outer_start..outer_end];
        let shoulder: Vec<_> = outer
            .iter()
            .map(|&p| p.with_y(bed + HIDE_CROWN - 0.005))
            .collect();
        for i in 0..outer.len() {
            let toward_start = (shoulder[i] - shoulder[i.saturating_sub(1)]).normalize_or_zero();
            let toward_end =
                (shoulder[(i + 1).min(outer.len() - 1)] - shoulder[i]).normalize_or_zero();
            let mut inside = Vec3::Y.cross((toward_start + toward_end).normalize());
            if inside.dot(center - outer[i]) < 0.0 {
                inside = -inside;
            }
            outer[i] += inside * 0.0025;
        }
        self.hide.band(outer, &shoulder, |a, b| {
            ((a + b) * 0.5 - center).with_y(0.) + Vec3::Y * radius
        });
        let outer_extent = shoulder
            .iter()
            .map(|p| (*p - center).dot(outward))
            .fold(0.0, f32::max);
        let side_normal = |a: Vec3, b: Vec3| ((a + b) * 0.5 - center).with_y(0.0);
        // A pressed hide swells below the crown and turns in around its rolled hem.
        let flap = |offset: f32, height: f32| -> Vec<Vec3> {
            shoulder
                .iter()
                .map(|&p| {
                    let radial = (p - center).with_y(0.0).normalize_or_zero();
                    let dip = 0.006 * radial.dot(outward).max(0.0).powi(3);
                    (p + offset * radial).with_y(bed + height - dip)
                })
                .collect()
        };
        let full = flap(0.0018, 0.021);
        let hem = flap(0.0006, -0.033);
        let bead = flap(0.0016, -0.036);
        let turn = flap(-0.001, -0.039);
        let bottom = flap(-0.006, -0.0405);
        for (a, b) in [
            (&shoulder, &full),
            (&full, &hem),
            (&hem, &bead),
            (&bead, &turn),
            (&turn, &bottom),
        ] {
            self.hide.band(a, b, side_normal);
        }
        for (join, facing) in [
            ([top[0], previous_seat, prev_return, end], -prev_axis),
            ([top[ARC_STEPS], next_seat, next_return, start], next_axis),
        ] {
            self.hide
                .band(&join, &join.map(|p| p.with_y(bed + 0.008)), |_, _| facing);
        }
        self.hide.leather_cap(&rim);
        // Saddle stitching follows the turned edge, with each thread sitting on the hide.
        let stitch_count = (PI * (radius + 0.014) / 0.0052) as usize;
        for i in 1..stitch_count - 1 {
            let angle = (i as f32 + 0.5) * PI / stitch_count as f32;
            if (radius + 0.014) * angle.cos().abs() > radius - 0.002 {
                continue;
            }
            let normal = tangent * angle.cos() + outward * angle.sin();
            let along = -tangent * angle.sin() + outward * angle.cos();
            let p = center + normal * (radius + 0.014) + Vec3::Y * (HIDE_CROWN + 0.0008);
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
        // underside cleanly inside the throat so no gap or cheek pokes out.
        for (mouth, throat, side) in [
            (pocket.mouth[0], a, tangent),
            (pocket.mouth[1], b, -tangent),
        ] {
            let m = point(mouth, bed - 0.008);
            let t = throat.with_y(bed - 0.008);
            let lip = [m.lerp(t, 0.14), t];
            let folded = lip.map(|p| p.with_y(bed + 0.021) + side * 0.0012);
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
                .collect::<Vec<Vec3>>()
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
        let hoop = center + outward * (outer_extent - radius * 1.18 - 0.004);
        self.basket(hoop, well_center, radius, tangent, outward, &throat);
    }

    // A laced cotton funnel hangs from the underside of the hide. The bottom
    // hoop is open above the return irons and wide enough for a ball to pass.
    fn basket(
        &mut self,
        hoop: Vec3,
        well: Vec3,
        radius: f32,
        tangent: Vec3,
        outward: Vec3,
        throat: &[Vec3],
    ) {
        let profile = [
            (1.0, -0.045),
            (1.02, -0.060),
            (1.01, -0.077),
            (0.98, -0.095),
            (0.93, -0.113),
            (0.87, -0.131),
            (0.80, -0.149),
            (0.75, -0.165),
            (0.73, -0.179),
        ];
        const STRANDS: usize = 32;
        let delta = 2.0 * PI / STRANDS as f32;
        let point = |angle: f32, (scale, height): (f32, f32)| {
            let descent = (-height - 0.045) / 0.134;
            let dir = tangent * angle.cos() + outward * angle.sin();
            let desired = radius * scale * (1.0 + 0.18 * angle.sin().powi(2))
                + (hoop - well).dot(dir) * (1.0 - descent * 0.50);
            // Keep the lacing outside the D-shaped liner for the full descent.
            let liner = throat
                .iter()
                .map(|p| (*p - well).dot(dir))
                .fold(0.0, f32::max);
            let liner_scale = if height > -0.063 {
                1.02
            } else if height > -0.119 {
                1.02 - 0.20 * (-height - 0.063) / 0.056
            } else {
                (0.82 - 0.37 * (-height - 0.119) / 0.043).max(0.45)
            };
            well + Vec3::Y * height + dir * desired.max(liner * liner_scale + 0.005)
        };
        for (row, pair) in profile.windows(2).enumerate() {
            let offset = (row % 2) as f32 * 0.5;
            for i in 0..STRANDS {
                let angle = (i as f32 + offset) * delta;
                let start = point(angle, pair[0]);
                let knot = start - Vec3::Y * 0.0026;
                self.basket.cord(start, knot, 0.00185);
                for offset in [-0.5, 0.5] {
                    self.basket
                        .cord(knot, point(angle + delta * offset, pair[1]), 0.0015);
                }
                if row == profile.len() - 2 {
                    self.basket
                        .cord(point(angle, pair[1]), point(angle + delta, pair[1]), 0.0022);
                }
                if row == 0 {
                    self.basket
                        .cord(start, point(angle + delta, pair[0]), 0.0026);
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
            table.ball_radius_m,
        );
    }
    s.lining.shade_well(table.height_m);
    s.shadow.shade_well(table.height_m);
    // Playing cloth receives shadows; cushion noses cast crisp shadows onto the cloth.
    commands.spawn((
        Name::new("Playing cloth"),
        ChildOf(parent),
        Mesh3d(meshes.add(s.cloth.finish())),
        MeshMaterial3d(palette.cloth.clone()),
        NotShadowCaster,
    ));
    commands.spawn((
        Name::new("Cushion noses"),
        ChildOf(parent),
        Mesh3d(meshes.add(s.cushion.finish())),
        MeshMaterial3d(palette.cushion.clone()),
    ));
    // Cushion noses, balls, and cue cast all shadows onto the playing cloth;
    // outer rails, pocket hides, and cabinet sit outside the bed over baked floor AO.
    for (geometry, material, name) in [
        (s.wood, &palette.walnut, "Milled timber rails"),
        (s.hide, &palette.hide, "Turned pocket hides"),
        (s.lining, &palette.lining, "Pocket linings"),
        (s.shadow, &palette.shadow, "Recessed pocket wells"),
        (s.sights, &palette.brass, "Rail sights"),
        (s.thread, &palette.thread, "Saddle stitching"),
        (s.basket, &palette.cord, "Laced drop pockets"),
        (s.brass, &palette.brass, "Rail pinstripe"),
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
        let assets = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets");
        for path in [BALL_POLISH_NORMAL, BALL_POLISH_ORM] {
            assert!(
                assets.join(path).is_file(),
                "missing {path}; run python art/materials/bake.py balls"
            );
        }
        for file in std::fs::read_dir(assets.join("materials")).unwrap() {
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
    fn ball_normals_and_room_probes_keep_linear_hdr_precision() {
        use bevy::render::render_resource::{TextureFormat, TextureViewDimension};

        let assets = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets");
        for (path, width, height, layers, mips) in [
            (BALL_POLISH_NORMAL, 2048, 1024, 1, 12),
            (BALL_ROOM_SPECULAR, 512, 512, 6, 10),
            (BALL_ROOM_DIFFUSE, 32, 32, 6, 1),
        ] {
            let image = ktx2_buffer_to_image(
                &std::fs::read(assets.join(path)).unwrap(),
                CompressedImageFormats::empty(),
                false,
            )
            .unwrap_or_else(|err| panic!("{path}: {err}"));
            let descriptor = &image.texture_descriptor;
            assert_eq!(descriptor.format, TextureFormat::Rgba16Float, "{path}");
            assert_eq!(descriptor.size.width, width, "{path}");
            assert_eq!(descriptor.size.height, height, "{path}");
            assert_eq!(descriptor.size.depth_or_array_layers, layers, "{path}");
            assert_eq!(descriptor.mip_level_count, mips, "{path}");
            if layers == 6 {
                assert_eq!(
                    image.texture_view_descriptor.as_ref().unwrap().dimension,
                    Some(TextureViewDimension::Cube),
                    "{path}"
                );
            }
        }
    }

    #[test]
    fn q8_rail_crown_matches_the_manufacturer_envelope() {
        let table: TableSpec =
            ron::from_str(include_str!("../../../assets/tables/chinese-nine-foot.ron")).unwrap();
        let mut surface = Surface::default();
        for rail in &table.geometry().rails {
            surface.rail(rail, table.height_m, table.ball_radius_m);
        }
        let wood = surface.wood.finish();
        let Some(VertexAttributeValues::Float32x3(positions)) =
            wood.attribute(Mesh::ATTRIBUTE_POSITION)
        else {
            panic!("missing rail positions")
        };
        let max = positions
            .iter()
            .map(|p| Vec3::from(*p).abs())
            .fold(Vec3::ZERO, Vec3::max);
        assert!((max - Vec3::new(1.410, 0.850, 0.770)).abs().max_element() < 0.0001);
    }

    #[test]
    fn q8_cloth_and_timber_share_the_seam_without_moving_the_nose() {
        let table: TableSpec =
            ron::from_str(include_str!("../../../assets/tables/chinese-nine-foot.ron")).unwrap();
        let vertices = |mesh: Mesh| {
            let Some(VertexAttributeValues::Float32x3(points)) =
                mesh.attribute(Mesh::ATTRIBUTE_POSITION)
            else {
                unreachable!()
            };
            points.iter().copied().map(Vec3::from).collect::<Vec<_>>()
        };
        for rail in table.geometry().rails {
            let mut s = Surface::default();
            s.rail(&rail, table.height_m, table.ball_radius_m);
            let (wood, cloth) = (vertices(s.wood.finish()), vertices(s.cushion.finish()));
            let axis = point(rail.backing[1] - rail.backing[0], 0.0).normalize();
            let outward = Vec3::Y.cross(axis);
            let end_rail = outward.x.abs() > 0.5;
            let nose = if end_rail {
                table.length_m
            } else {
                table.width_m
            } / 2.0;
            let min = wood
                .iter()
                .map(|p| p.dot(outward))
                .fold(f32::INFINITY, f32::min);
            let max = wood
                .iter()
                .map(|p| p.dot(outward))
                .fold(f32::NEG_INFINITY, f32::max);
            assert!(
                (min - nose - 0.060).abs() < 1e-5,
                "cloth run on {}",
                rail.id
            );
            let width = if end_rail { 0.080 } else { 0.075 };
            assert!((max - min - width).abs() < 1e-5, "wood run on {}", rail.id);
            for p in rail.face {
                let contact = point(p, table.height_m + table.ball_radius_m);
                assert!(cloth.iter().any(|v| v.distance(contact) < 1e-5));
            }
            for (i, back) in rail.backing.into_iter().enumerate() {
                let p = point(back, table.height_m + SEAM_Y);
                let inward = if i == 0 { axis } else { -axis };
                let cut = p + outward * (min - p.dot(outward)) + inward * 0.010;
                for joint in [cut + inward * 0.020, cut + outward * 0.020] {
                    for part in [&cloth, &wood] {
                        assert!(
                            part.iter().any(|v| v.distance(joint) < 1e-5),
                            "open seam on {}",
                            rail.id
                        );
                    }
                }
            }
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
                table.ball_radius_m,
            );
            let p = point((pocket.capture[0] + pocket.capture[1]) * 0.5, 0.0).xz();
            let mut top = f32::NEG_INFINITY;
            for part in [s.hide, s.lining, s.shadow, s.basket] {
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
