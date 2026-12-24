mod pockets;
mod skirt;
pub use pockets::flex_nets;

use std::f32::consts::PI;

use bevy::{
    image::{ImageAddressMode, ImageLoaderSettings, ImageSampler, ImageSamplerDescriptor},
    light::NotShadowCaster,
    material::OpaqueRendererMethod,
    math::Affine2,
    pbr::ExtendedMaterial,
    prelude::*,
    render::storage::ShaderBuffer,
};
pub(crate) use billiards_domain::rail_height;
use billiards_domain::{
    END_RAIL_RUN, Pocket, Point, RailProfile, SIDE_RAIL_RUN, TableGeometry, TableSpec, nose_rows,
};
use billiards_sim::pocket::PocketPath;

use crate::{
    gt7::TableColorGrade,
    mesh::{SurfaceMesh, Tubes},
    shaders::{
        BaizeExtension, BaizeMaterial, NetExtension, NetMaterial, ResinBallMaterial, polished_resin,
    },
    studio::{ROOM_DIFFUSE as BALL_ROOM_DIFFUSE, ROOM_SPECULAR as BALL_ROOM_SPECULAR},
};

const HIDE_RECESS: f32 = 0.0007;
const LINING_DROP: f32 = 0.040;
const CLOTH_RUN: f32 = 0.060;
const FOOT_RUN: f32 = 0.017;
const HIDE_LAP: f32 = 0.010;
const ARC_STEPS: usize = 64;
const BALL_POLISH_NORMAL: &str = "materials/ball-normal.ktx2";
const BALL_POLISH_ORM: &str = "materials/ball-orm.ktx2";

fn texture(server: &AssetServer, path: &'static str, srgb: bool) -> Handle<Image> {
    // Reserve 16x for the grazing view along the bed, shaft and rails. HUD,
    // reflection cubes, BRDF tables and lightmaps retain linear filtering.
    tiled_texture(server, path, srgb, 16)
}

pub fn tiled_texture(
    server: &AssetServer,
    path: &'static str,
    srgb: bool,
    filter: u16,
) -> Handle<Image> {
    server
        .load_builder()
        .with_settings(move |s: &mut ImageLoaderSettings| {
            s.is_srgb = srgb;
            s.sampler = ImageSampler::Descriptor(ImageSamplerDescriptor {
                address_mode_u: ImageAddressMode::Repeat,
                address_mode_v: ImageAddressMode::Repeat,
                anisotropy_clamp: filter,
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
    hide: Handle<StandardMaterial>,
    lining: Handle<StandardMaterial>,
    steel: Handle<StandardMaterial>,
    collar: Handle<StandardMaterial>,
    thread: Handle<StandardMaterial>,
    cord: Handle<StandardMaterial>,
    pub chalk: Handle<StandardMaterial>,
    pub leather: Handle<StandardMaterial>,
    pub graphite: Handle<StandardMaterial>,
    pub maple: Handle<StandardMaterial>,
    pub walnut: Handle<StandardMaterial>,
    pub wrap: Handle<StandardMaterial>,
    pub brass: Handle<StandardMaterial>,
    pub chrome: Handle<StandardMaterial>,
    pub ivory: Handle<StandardMaterial>,
    pub balls: [Handle<ResinBallMaterial>; 16],
}

impl Palette {
    pub fn new(
        server: &AssetServer,
        materials: &mut Assets<StandardMaterial>,
        baize_materials: &mut Assets<BaizeMaterial>,
        ball_materials: &mut Assets<ResinBallMaterial>,
        numbers: Handle<Image>,
        scene: Handle<ShaderBuffer>,
    ) -> Self {
        let baize_orm = texture(server, "materials/baize-orm.ktx2", false);
        // UV distances are metres. The yarn runs along U on both bed and cushion strips.
        let cloth_base = StandardMaterial {
            base_color_texture: Some(texture(server, "materials/baize-color.ktx2", true)),
            normal_map_texture: Some(texture(server, "materials/baize-normal.ktx2", false)),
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
        let satin = texture(server, "materials/satin-orm.ktx2", false);
        let brushed = texture(server, "materials/satin-normal.ktx2", false);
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
        // The pressed hide is pale ivory in direct light. Use the same
        // multiplier on its roll and skirt to avoid a seam at the crown.
        let ivory_hide = Color::linear_rgb(2.10, 2.12, 2.16);
        Self {
            cushion: baize_materials.add(ExtendedMaterial {
                base: StandardMaterial {
                    base_color: Color::srgb(0.98, 1.0, 0.97),
                    ..cloth_base.clone()
                },
                extension: BaizeExtension::cushion(
                    scene.clone(),
                    ball_irradiance.clone(),
                    baize_orm.clone(),
                ),
            }),
            cloth: baize_materials.add(ExtendedMaterial {
                base: cloth_base,
                extension: BaizeExtension::bed(scene.clone(), ball_irradiance.clone(), baize_orm),
            }),
            cushion_ao: materials.add(StandardMaterial {
                base_color: Color::WHITE,
                unlit: true,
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
                clearcoat: 0.44,
                clearcoat_perceptual_roughness: 0.19,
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
            hide: materials.add(StandardMaterial {
                base_color: ivory_hide,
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
            // Use the same finish up to the turned lip. The occlusion gradient
            // is baked into vertices only inside the well.
            lining: materials.add(StandardMaterial {
                base_color: ivory_hide,
                base_color_texture: Some(hide_color),
                normal_map_texture: Some(hide_normal),
                metallic_roughness_texture: Some(hide_orm.clone()),
                occlusion_texture: Some(hide_orm),
                perceptual_roughness: 1.0,
                metallic: 0.0,
                reflectance: 0.32,
                clearcoat: 0.08,
                clearcoat_perceptual_roughness: 0.36,
                uv_transform: Affine2::from_scale(Vec2::splat(1.0 / 0.078)),
                ..default()
            }),
            steel: materials.add(finish([59, 48, 41], 0.27, 0.72)),
            collar: materials.add(finish([215, 168, 95], 0.26, 0.82)),
            thread: materials.add(finish([127, 91, 56], 0.83, 0.0)),
            // JOY Q8 crisp white braided cotton drop pocket net (白色棉线网兜).
            cord: materials.add(cotton()),
            // Warm rose-champagne gold matching the JOY Q8 legs & upper trim band.
            brass: materials.add(StandardMaterial {
                base_color: Color::srgb_u8(232, 186, 126),
                metallic_roughness_texture: Some(satin.clone()),
                normal_map_texture: Some(brushed.clone()),
                perceptual_roughness: 1.0,
                metallic: 1.0,
                anisotropy_strength: 0.38,
                ..default()
            }),
            chrome: materials.add(StandardMaterial {
                base_color: Color::srgb_u8(214, 218, 224),
                metallic_roughness_texture: Some(satin),
                normal_map_texture: Some(brushed),
                perceptual_roughness: 0.63,
                metallic: 1.0,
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
            graphite: materials.add(StandardMaterial {
                base_color_texture: Some(texture(server, "materials/graphite-color.ktx2", true)),
                normal_map_texture: Some(texture(server, "materials/graphite-normal.ktx2", false)),
                metallic_roughness_texture: Some(texture(
                    server,
                    "materials/graphite-orm.ktx2",
                    false,
                )),
                perceptual_roughness: 1.,
                reflectance: 0.39,
                anisotropy_strength: 0.45,
                ..default()
            }),
            chalk: materials.add(StandardMaterial {
                base_color_texture: Some(texture(server, "materials/chalk-color.ktx2", true)),
                normal_map_texture: Some(texture(server, "materials/chalk-normal.ktx2", false)),
                perceptual_roughness: 0.95,
                reflectance: 0.22,
                ..default()
            }),
            leather: materials.add(StandardMaterial {
                normal_map_texture: Some(texture(
                    server,
                    "materials/pocket-hide-normal.ktx2",
                    false,
                )),
                uv_transform: Affine2::from_scale(Vec2::new(0.42, 0.04)),
                ..finish([67, 39, 25], 0.62, 0.0)
            }),
            balls: std::array::from_fn(|n| {
                let cue = (n == 0).then(|| texture(server, "materials/cue-ball.ktx2", true));
                let mut ball = resin(crate::ball_set::color(n), cue);
                ball.extension.params.markings.x = n as f32;
                ball.extension.numbers = numbers.clone();
                ball.extension.scene = scene.clone();
                ball_materials.add(ball)
            }),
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
        let lap = axis * HIDE_LAP;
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

    /// Continue the actual jaw cross-section to the end cut of the timber.
    /// This keeps the edge of the pressed leather straight across the shoulder.
    fn joint(&self, i: usize, throat: Vec3, shoulder: Vec3) -> Vec3 {
        let bearing = (shoulder - throat).with_y(0.);
        let extension = HIDE_LAP / bearing.dot(self.axis).abs().max(1e-6);
        let d = (throat + bearing * extension - self.seam[i]).dot(self.outward);
        self.seam[i] + self.outward * d.clamp(0.0, self.return_radius())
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
}

fn rail_normal(path: &[Vec3], i: usize) -> Vec3 {
    let a = path[i.saturating_sub(1)];
    let b = path[(i + 1).min(path.len() - 1)];
    // Bisect unit tangents where a short arc segment meets a long straight.
    let tangent = (path[i] - a).normalize_or_zero() + (b - path[i]).normalize_or_zero();
    Vec3::Y.cross(tangent.normalize())
}

fn foot_taper(path: &[Vec3], [a, b]: [usize; 2], i: usize) -> f32 {
    let distance = path[i].distance(path[a]).min(path[i].distance(path[b]));
    let t = (distance / 0.042).min(1.);
    t * t * (3. - 2. * t)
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
    wood: SurfaceMesh,
    hide: SurfaceMesh,
    lining: SurfaceMesh,
    steel: Tubes,
    collar: Tubes,
    stitches: SurfaceMesh,
    stamp: SurfaceMesh,
    thread: SurfaceMesh,
    nets: Vec<(PocketPath, Tubes, Tubes)>,
    sights: SurfaceMesh,
    brass: SurfaceMesh,
}

impl Surface {
    fn deck(table: &TableSpec, geo: &TableGeometry, hardware: bool) -> Self {
        let mut s = Self::default();
        s.bed(&geo.bed_outline, table.height_m);
        for rail in &geo.rails {
            s.rail(rail, table.height_m, table.ball_radius_m);
        }
        for (i, pocket) in geo.pockets.iter().enumerate() {
            let prev = (i + geo.rails.len() - 1) % geo.rails.len();
            s.pocket(pocket, &geo.rails[prev], &geo.rails[i], table, hardware);
        }
        s
    }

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
        let right: Vec<_> = (0..path.len()).map(|i| rail_normal(&path, i)).collect();
        let layer = |(inset, height): (f32, f32)| {
            path.iter()
                .zip(&right)
                .map(|(&p, &n)| p + n * inset + Vec3::Y * height)
                .collect::<Vec<Vec3>>()
        };
        let mut nose = nose_rows(ball_radius).map(layer);
        // The raked face turns down into a short foot against the slate.
        // Fade that foot into the actual cut at each jaw, then carry the
        // underside up to the pocket binding beyond the unsupported edge.
        let mut foot = layer((FOOT_RUN, -0.003));
        let mut turn = layer((FOOT_RUN - 0.0006, 0.003));
        let [a, b] = rail.shelf_indices;
        let n = path.len() - 1;
        for (i, base) in foot.iter_mut().enumerate() {
            let taper = if i < a || i > b {
                let lip = path[i.clamp(a, b)] - Vec3::Y * 0.008;
                let (end, t) = if i < a {
                    (0, (a - i) as f32 / a as f32)
                } else {
                    (n, (i - b) as f32 / (n - b) as f32)
                };
                *base = lip.lerp(nose[0][end], t);
                turn[i] = *base;
                t
            } else {
                // Taper each section in its own normal plane. Pulling them all
                // to the lip would pinch the cloth into a fan at the slate cut.
                let hem = path[i] - Vec3::Y * 0.008;
                let t = foot_taper(&path, rail.shelf_indices, i);
                *base = hem.lerp(*base, t);
                turn[i] = hem.lerp(turn[i], t);
                t
            };
            for row in &mut nose[..2] {
                row[i] = path[i].with_y(row[i].y).lerp(row[i], taper);
            }
        }
        let rows: Vec<_> = nose
            .iter()
            .rev()
            .chain([&turn, &foot])
            .map(Vec::as_slice)
            .collect();
        self.cushion
            .wrap(&rows, |a, b| (b - a).cross(Vec3::Y) + Vec3::Y * 0.001);
        // Use the very same polyline, in opposite directions, to close the
        // level cloth and timber decks around both routed ends.
        let cap_y = bed + rail_height(ball_radius);
        let mut timber: Vec<_> = top
            .seam_return(0)
            .into_iter()
            .chain(top.seam_return(1).into_iter().rev())
            .map(|p| p.with_y(cap_y))
            .collect();
        let mut cloth = rows[0].to_vec();
        let cuts = [
            top.joint(0, path[0], cloth[0]),
            top.joint(1, path[n], cloth[n]),
        ];
        cloth.push(cuts[1].with_y(cap_y));
        cloth.extend(timber.iter().rev().copied());
        cloth.push(cuts[0].with_y(cap_y));
        // Continue the wrap's metre coordinates across the straight deck.
        let straight = path.len() / 2;
        let u: f32 = rows[rows.len() / 2][..=straight]
            .windows(2)
            .map(|w| w[0].distance(w[1]))
            .sum();
        self.cushion.cap(&cloth, |p| {
            let offset = p - cloth[straight];
            Vec2::new(u + offset.dot(axis), -offset.dot(outward))
        });
        // Close each jaw on its actual bevel. A flat triangle down to the
        // contact line would hang inside the lace when seen through a pocket.
        for (i, backing, facing) in [(0, cuts[0], -axis), (n, cuts[1], axis)] {
            let edge = nose.each_ref().map(|row| row[i]);
            let cut = edge.map(|v| backing.with_y(v.y));
            self.cushion.band(&edge, &cut, |_, _| facing);
        }

        // The outside moulding hangs from the deck and meets the cabinet
        // at the same height even when the playing surface moves up.
        let rail_point = |origin: Vec3, distance: f32, drop: f32| {
            (origin + outward * distance).with_y(cap_y - drop)
        };
        let width = top.wood_run;
        timber.extend([end, start].map(|p| rail_point(p, width - 0.009, 0.)));
        self.wood.cap(&timber, |p| {
            Vec2::new((p - start).dot(axis), (p - start).dot(outward))
        });
        let profile = [
            (width - 0.009, 0.0_f32),
            (width - 0.0045, 0.0004),
            (width - 0.0020, 0.0012),
            (width - 0.0006, 0.0030),
            (width, 0.0052),
            (width, 0.049),
            (width - 0.0008, 0.052),
            (width - 0.0023, 0.0545),
            (width - 0.005, 0.056),
        ];
        let length = start.distance(end);
        let mut v0 = width - 0.009;
        for pair in profile.windows(2) {
            let [(d0, drop0), (d1, drop1)] = [pair[0], pair[1]];
            let v1 = v0 + (d1 - d0).hypot(drop1 - drop0);
            let points = [
                rail_point(start, d0, drop0),
                rail_point(end, d0, drop0),
                rail_point(end, d1, drop1),
                rail_point(start, d1, drop1),
            ];
            let uv = [
                Vec2::new(0., v0),
                Vec2::new(length, v0),
                Vec2::new(length, v1),
                Vec2::new(0., v1),
            ];
            self.wood
                .quad(points, uv, outward * (drop1 - drop0) + Vec3::Y * (d1 - d0));
            v0 = v1;
        }
        // Subtle rose-champagne gold lower edge fillet bridging the rail to the cabinet gold trim band.
        let accent = [
            rail_point(start, width - 0.0002, 0.0489),
            rail_point(end, width - 0.0002, 0.0489),
            rail_point(end, width - 0.0002, 0.0508),
            rail_point(start, width - 0.0002, 0.0508),
        ];
        self.brass
            .quad(accent, accent.map(|p| Vec2::new(p.dot(axis), p.y)), outward);
        // Subtle flush satin-brass aiming dots centered on the wide flat Q8 mahogany rail.
        for ratio in [0.25, 0.50, 0.75] {
            let p = rail_point(start.lerp(end, ratio), width * 0.50, -0.00012);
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
        const MAX_INWARD: f32 = 0.023;
        let y = bed + 0.00018;
        let path: Vec<_> = rail.face.iter().map(|&p| point(p, y)).collect();
        let inner_range = 1..(path.len() - 1);
        let count = inner_range.len();
        let mut rows: [Vec<(Vec3, [f32; 4])>; 5] = Default::default();
        for (idx, k) in inner_range.enumerate() {
            let p = path[k];
            let outward_dir = rail_normal(&path, k);
            let inward_dir = -outward_dir;
            let reach_in = max_reach_in_bed(p, inward_dir, MAX_INWARD, 0.002, bed_outline);
            let foot = FOOT_RUN * foot_taper(&path, rail.shelf_indices, k);
            let reach_out = max_reach_in_bed(p, outward_dir, foot, 0.001, bed_outline);
            let edge_dist = idx.min(count - 1 - idx);
            let fade = if reach_in == 0. || !inside_bed(p, bed_outline) {
                0.
            } else {
                match edge_dist {
                    0 => 0.0,
                    1 => 0.35,
                    2 => 0.72,
                    _ => 1.0,
                }
            };
            let samples = [
                (p + outward_dir * reach_out, 0.82 * fade),
                (p + outward_dir * (reach_out * 0.70), 0.55 * fade),
                (p, 0.27 * fade),
                (p + inward_dir * (reach_in * 0.40), 0.09 * fade),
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

    fn pocket(
        &mut self,
        pocket: &Pocket,
        previous: &RailProfile,
        next: &RailProfile,
        table: &TableSpec,
        hardware: bool,
    ) {
        let path = PocketPath::new(table, pocket);
        let (bed, ball_radius) = (table.height_m, table.ball_radius_m);
        let rail_top = rail_height(ball_radius);
        let hide_top = rail_top - HIDE_RECESS;
        let [a, b] = pocket.capture.map(|p| point(p, bed));
        let center = path.center + Vec3::Y * bed;
        let (radius, tangent, outward) = (path.radius, path.tangent, path.outward);
        let directions: Vec<_> = (0..=ARC_STEPS)
            .map(|i| {
                let t = PI * i as f32 / ARC_STEPS as f32;
                tangent * t.cos() + outward * t.sin()
            })
            .collect();
        // At each end the pressed roll meets the cushion at its actual
        // section. A constant semicircle would leave a slit beside the jaw.
        let prev_top = RailTop::new(previous, bed);
        let next_top = RailTop::new(next, bed);
        let prev_normal =
            Vec3::Y.cross((a - point(previous.face[previous.face.len() - 2], bed)).normalize());
        let next_normal = Vec3::Y.cross((point(next.face[1], bed) - b).normalize());
        let rolled_arc = |offset: f32, height: f32, (jaw_offset, jaw_height): (f32, f32)| {
            directions
                .iter()
                .map(|&dir| {
                    let side = dir.dot(tangent);
                    let blend = side.abs().powi(48);
                    let correction = if side > 0. {
                        prev_normal - tangent
                    } else {
                        next_normal + tangent
                    };
                    center
                        + dir * (radius + offset + (jaw_offset - offset) * blend)
                        + correction * (jaw_offset * blend)
                        + Vec3::Y * (height + (jaw_height - height) * blend)
                })
                .collect::<Vec<Vec3>>()
        };
        let toward_well = |a: Vec3, b: Vec3| (center - (a + b) * 0.5).with_y(0.);
        // Only a shallow turned hide covers the iron. The cotton hangs
        // directly from this binding so the full depth can be seen from above.
        let [
            binding,
            under,
            nose,
            face,
            shoulder,
            bevel,
            roll,
            lip,
            crown,
        ] = nose_rows(ball_radius);
        let [hem, crest] = PocketPath::lining_heights(ball_radius);
        let panel = |y, jaw| rolled_arc(path.lining_radius(y) - radius, y, jaw);
        let back = rolled_arc(path.lining_radius(hem) - radius + 0.0007, hem, binding);
        let turn = hide_top - crest;
        let top = rolled_arc(0.008, hide_top, crown);
        // Carry the actual impact surface up to a tight rolled lip. The
        // lower edge turns underneath the lining, just above the first knots.
        self.lining.wrap(
            &[
                &back,
                &panel(hem + 0.0009, binding),
                &panel(hem + 0.003, binding),
                &panel(0.5 * (hem + crest), under),
                &panel(crest - 0.004, nose),
                &panel(crest - 0.0014, face),
                &panel(crest, shoulder),
                &rolled_arc(0.0002, crest + 0.33 * turn, bevel),
                &rolled_arc(0.0012, crest + 0.70 * turn, roll),
                &rolled_arc(0.0028, crest + 0.93 * turn, lip),
                &rolled_arc(0.0045, hide_top, crown),
                &top,
            ],
            |a, b| toward_well(a, b) + Vec3::Y * radius * 0.48,
        );
        let rail_edge = |rail: &RailTop, i: usize| {
            rail.seam[i] + rail.outward * rail.wood_run + Vec3::Y * hide_top
        };
        let start = rail_edge(&next_top, 0);
        let end = rail_edge(&prev_top, 1);
        let (prev_axis, next_axis) = (prev_top.axis, next_top.axis);
        let previous_seat = prev_top.joint(1, a, top[0]) + Vec3::Y * rail_top;
        let next_seat = next_top.joint(0, b, top[ARC_STEPS]) + Vec3::Y * rail_top;
        let prev_return = prev_top.seam_return(1)[0] + Vec3::Y * rail_top;
        let next_return = next_top.seam_return(0)[0] + Vec3::Y * rail_top;
        let mut rim = top.clone();
        rim.extend([next_seat, next_return]);
        let outer_start = rim.len();
        rim.push(start);
        if prev_axis.dot(next_axis).abs() < 0.5 {
            let corner = end + prev_axis * (start - end).dot(prev_axis);
            let r = (start - corner).length().min((end - corner).length()) * 0.99;
            let p = corner + (start - corner).normalize() * r;
            let q = corner + (end - corner).normalize() * r;
            let origin = p + q - corner;
            for i in 0..=32 {
                let (s, c) = (PI * i as f32 / 64.).sin_cos();
                // The corner hide follows a slightly flattened bend. Preserve
                // the tangents where it leaves the two straight wooden rails.
                rim.push(
                    origin + (p - origin) * c.max(0.).powf(1.12) + (q - origin) * s.powf(1.12),
                );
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
            .map(|&p| p.with_y(bed + hide_top - 0.005))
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
        for (join, facing) in [
            ([top[0], previous_seat, prev_return, end], -prev_axis),
            ([top[ARC_STEPS], next_seat, next_return, start], next_axis),
        ] {
            self.hide.band(
                &join,
                &join.map(|p| p.with_y(bed + rail_top - 0.044)),
                |_, _| facing,
            );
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
            let p = center + normal * (radius + 0.014) + Vec3::Y * (hide_top + 0.00054);
            let stitch = along * 0.00197 + normal * 0.00026;
            let lip = p - Vec3::Y * 0.00052;
            self.thread.cord(lip - stitch, p, 0.00035);
            self.thread.cord(p, lip + stitch, 0.00035);
        }

        if hardware {
            let (fold, bottom) = self.skirt(&path, bed, &shoulder);
            self.pocket_hardware(path, pocket, bed, &back, &fold, &bottom);
        }
    }
}

/// Use the render profiles even on a headless host, without building nets,
/// return rails or material assets. Keep the actual cloth cut at each mouth.
pub(crate) fn cue_obstacles(table: &TableSpec) -> Vec<[Vec3; 3]> {
    let s = Surface::deck(table, &table.geometry(), false);
    [
        &s.cloth, &s.cushion, &s.wood, &s.sights, &s.lining, &s.hide, &s.thread,
    ]
    .into_iter()
    .flat_map(SurfaceMesh::triangles)
    .collect()
}

fn cotton() -> StandardMaterial {
    StandardMaterial {
        base_color: Color::srgb_u8(242, 238, 230),
        perceptual_roughness: 0.88,
        metallic: 0.0,
        reflectance: 0.18,
        ..default()
    }
}

pub fn build_surface(
    commands: &mut Commands,
    meshes: &mut Assets<Mesh>,
    palette: &Palette,
    parent: Entity,
    table: &TableSpec,
    nets: &mut Assets<NetMaterial>,
    contacts: &mut Assets<ShaderBuffer>,
) {
    let geo = table.geometry();
    commands
        .entity(parent)
        .insert(crate::table_light::Openings::new(
            &geo,
            outer_rail_size(table) * 0.5,
        ));
    let mut s = Surface::deck(table, &geo, true);
    for rail in &geo.rails {
        s.cushion_ao(rail, &geo.bed_outline, table.height_m);
    }
    let height = rail_height(table.ball_radius_m);
    let crown = table.height_m + height;
    let [_, lip] = PocketPath::lining_heights(table.ball_radius_m);
    s.lining.shade_well(
        crown - HIDE_RECESS,
        table.height_m + lip,
        crown - LINING_DROP,
    );
    // Only the narrow roll catches full light. The underside picks up light
    // from the cloth until the gap closes at the foot of the cushion.
    s.cushion.shade_by_height(|y| {
        let h = y - table.height_m;
        let roll = ((h - table.ball_radius_m) / (height - table.ball_radius_m)).clamp(0., 1.);
        let underside = ((table.ball_radius_m + 0.001 - h) / 0.004).clamp(0., 1.);
        let clearance = (h / FOOT_RUN).clamp(0., 1.);
        let shade = 0.18 + 0.42 * underside * clearance;
        shade.lerp(1., roll)
    });
    for (path, net, distant) in s.nets {
        let far = meshes.add(distant.finish());
        let net = pockets::Net::new(
            path,
            table.height_m,
            meshes.add(net.finish()),
            far.clone(),
            contacts,
        );
        let material = nets.add(ExtendedMaterial {
            base: cotton(),
            extension: NetExtension {
                contacts: net.contacts.clone(),
            },
        });
        commands.spawn((
            Name::new("Knotted cotton pocket"),
            ChildOf(parent),
            net,
            Mesh3d(far),
            MeshMaterial3d(material),
            NotShadowCaster,
        ));
    }
    for (tubes, material, name) in [
        (s.steel, &palette.steel, "Blackened twin return wires"),
        (s.collar, &palette.collar, "Pocket irons and brass collars"),
    ] {
        commands.spawn((
            Name::new(name),
            ChildOf(parent),
            Mesh3d(meshes.add(tubes.finish())),
            MeshMaterial3d(material.clone()),
            NotShadowCaster,
        ));
    }
    // The forward shader evaluates chalk, contact and direct shadows together.
    commands.spawn((
        Name::new("Playing cloth"),
        TableColorGrade,
        ChildOf(parent),
        Mesh3d(meshes.add(s.cloth.finish())),
        MeshMaterial3d(palette.cloth.clone()),
        NotShadowCaster,
    ));
    commands.spawn((
        Name::new("Cushion noses"),
        TableColorGrade,
        ChildOf(parent),
        Mesh3d(meshes.add(s.cushion.finish())),
        MeshMaterial3d(palette.cushion.clone()),
    ));
    // The cue and base also use walnut. Only grade the milled rail geometry.
    commands.spawn((
        Name::new("Milled timber rails"),
        TableColorGrade,
        ChildOf(parent),
        Mesh3d(meshes.add(s.wood.finish())),
        MeshMaterial3d(palette.walnut.clone()),
        NotShadowCaster,
    ));
    for (geometry, material, name) in [
        (s.hide, &palette.hide, "Turned pocket hides"),
        (s.stitches, &palette.cord, "Linen binding on pocket flaps"),
        (s.stamp, &palette.hide, "Maker stamped into leather"),
        (s.lining, &palette.lining, "Pocket linings"),
        (s.sights, &palette.brass, "Rail sights"),
        (s.thread, &palette.thread, "Saddle stitching"),
        (s.brass, &palette.brass, "Rail pinstripe"),
        (
            s.cushion_ao,
            &palette.cushion_ao,
            "Cushion contact occlusion",
        ),
    ] {
        // Index identical attributes once. The three graded meshes above
        // remain unindexed for the GT7 coverage pass.
        let mesh = geometry
            .finish()
            .with_merge_duplicate_vertices()
            .expect("unindexed surface triangles");
        commands.spawn((
            Name::new(name),
            ChildOf(parent),
            Mesh3d(meshes.add(mesh)),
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
        let base = positions.iter().map(|p| p[1]).fold(f32::INFINITY, f32::min);
        assert!((base - 0.794).abs() < 0.0001, "gap above the cabinet");
    }

    #[test]
    fn upper_roll_stays_above_the_tangent_for_different_ball_sizes() {
        for radius in [0.02625, 0.028575, 0.03075, 0.038] {
            let rows = nose_rows(radius);
            let crown = rows.last().unwrap().1;
            assert!((0.66..0.67).contains(&(crown / (2. * radius))));
            // No fold between the tangent and the start of the flat deck.
            assert!(rows[..rows.len() - 1].windows(2).all(|w| w[0].1 < w[1].1));
        }
    }

    #[test]
    fn q8_exposes_the_top_third_of_a_ball_above_the_cushion() {
        let table: TableSpec =
            ron::from_str(include_str!("../../../assets/tables/chinese-nine-foot.ron")).unwrap();
        let radius = table.ball_radius_m;
        for rail in table.geometry().rails {
            let mut surface = Surface::default();
            surface.rail(&rail, table.height_m, radius);
            let mesh = surface.cushion.finish();
            let vertices = mesh
                .attribute(Mesh::ATTRIBUTE_POSITION)
                .unwrap()
                .as_float3()
                .unwrap();
            let top = vertices
                .iter()
                .map(|p| p[1])
                .fold(f32::NEG_INFINITY, f32::max);
            let exposed = table.height_m + 2. * radius - top;
            assert!((exposed - 0.01915).abs() < 1e-5, "{} at {exposed}", rail.id);
        }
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
                let p = point(back, table.height_m + rail_height(table.ball_radius_m));
                let inward = if i == 0 { axis } else { -axis };
                let cut = p + outward * (min - p.dot(outward)) + inward * HIDE_LAP;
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
    fn q8_nose_has_a_narrow_contact_band_at_ball_height() {
        let table: TableSpec =
            ron::from_str(include_str!("../../../assets/tables/chinese-nine-foot.ron")).unwrap();
        let radius = table.ball_radius_m;
        let rows = nose_rows(radius);
        assert!(rows.contains(&(0., radius)));
        assert!(rows.iter().all(|&(inset, _)| inset >= 0.));

        // Measure the part of the cloth within 0.3 mm of the collision plane.
        // Interpolate between rows so adding more samples cannot hide a flat face.
        const DEPTH: f32 = 0.0003;
        let mut edges = rows
            .array_windows()
            .filter(|&&[(a, _), (b, _)]| (a <= DEPTH) != (b <= DEPTH))
            .map(|&[(a, y), (b, z)]| y + (z - y) * (DEPTH - a) / (b - a));
        let lower = edges.next().unwrap();
        let upper = edges.next().unwrap();
        assert!(lower < radius && radius < upper && edges.next().is_none());
        assert!(
            upper - lower < 0.006,
            "contact band from {lower} to {upper}"
        );
    }

    #[test]
    fn q8_cloth_is_level_to_the_roundover_and_recessed_at_the_slate() {
        let table: TableSpec =
            ron::from_str(include_str!("../../../assets/tables/chinese-nine-foot.ron")).unwrap();
        let bed = table.height_m;
        for rail in table.geometry().rails {
            let mut surface = Surface::default();
            surface.rail(&rail, bed, table.ball_radius_m);
            let mesh = surface.cushion.finish();
            let points = mesh
                .attribute(Mesh::ATTRIBUTE_POSITION)
                .unwrap()
                .as_float3()
                .unwrap();
            let normals = mesh
                .attribute(Mesh::ATTRIBUTE_NORMAL)
                .unwrap()
                .as_float3()
                .unwrap();
            let path: Vec<_> = rail.face.iter().map(|&p| point(p, bed)).collect();
            for (i, &origin) in path.iter().enumerate() {
                // Include both curved jaws. The shoulder must be level in
                // geometry and in shading after the normals are smoothed.
                let shoulder = origin
                    + rail_normal(&path, i) * 0.008
                    + Vec3::Y * rail_height(table.ball_radius_m);
                assert!(
                    points
                        .iter()
                        .zip(normals)
                        .any(|(&p, n)| Vec3::from(p).distance(shoulder) < 1e-5 && n[1] > 0.99999),
                    "sloping cloth on {} at {i}",
                    rail.id
                );
            }
            // Intersect the long faces with the bed, excluding the pocket returns.
            let top = RailTop::new(&rail, bed);
            let middle = top.seam[0].midpoint(top.seam[1]);
            let mut contacts = 0;
            for face in points.as_chunks::<3>().0 {
                let [a, b, c] = face.map(Vec3::from);
                for (p, q) in [(a, b), (b, c), (c, a)] {
                    if p.y <= bed
                        && q.y > bed
                        && (p - middle).dot(top.axis) * (q - middle).dot(top.axis) < 0.
                    {
                        let hit = p.lerp(q, (bed - p.y) / (q.y - p.y));
                        let inset = (hit - path[path.len() / 2]).dot(top.outward);
                        assert!(
                            (0.016..0.018).contains(&inset),
                            "{} foot at {inset}",
                            rail.id
                        );
                        contacts += 1;
                    }
                }
            }
            assert!(contacts > 0, "floating cushion on {}", rail.id);
        }
    }

    #[test]
    fn leather_follows_the_sloped_impact_surface_between_the_jaws() {
        let table: TableSpec =
            ron::from_str(include_str!("../../../assets/tables/chinese-nine-foot.ron")).unwrap();
        let g = table.geometry();
        let [hem, crest] = PocketPath::lining_heights(table.ball_radius_m);
        for (i, pocket) in g.pockets.iter().enumerate() {
            let mut s = Surface::default();
            s.pocket(pocket, &g.rails[(i + 5) % 6], &g.rails[i], &table, true);
            let path = PocketPath::new(&table, pocket);
            let mesh = s.lining.finish();
            let vertices = mesh
                .attribute(Mesh::ATTRIBUTE_POSITION)
                .unwrap()
                .as_float3()
                .unwrap();
            for angle in [-PI / 4., 0., PI / 4.] {
                let radial = path.outward * angle.cos() + path.tangent * angle.sin();
                for y in [hem + 0.003, 0.5 * (hem + crest), crest] {
                    let expected = path.center
                        + radial * path.lining_radius(y)
                        + Vec3::Y * (table.height_m + y);
                    assert!(
                        vertices
                            .iter()
                            .any(|&p| Vec3::from(p).distance(expected) < 1e-5)
                    );
                }
            }
        }
    }

    #[test]
    fn every_capture_chord_opens_through_the_net_and_return() {
        let table: TableSpec =
            ron::from_str(include_str!("../../../assets/tables/chinese-nine-foot.ron")).unwrap();
        let g = table.geometry();
        for (i, pocket) in g.pockets.iter().enumerate() {
            let mut s = Surface::default();
            s.pocket(
                pocket,
                &g.rails[(i + g.rails.len() - 1) % g.rails.len()],
                &g.rails[i],
                &table,
                true,
            );
            let p = point((pocket.capture[0] + pocket.capture[1]) * 0.5, 0.0).xz();
            let mut top = f32::NEG_INFINITY;
            let (_, net, distant) = s.nets.pop().unwrap();
            for mut mesh in [
                s.hide.finish(),
                s.lining.finish(),
                net.finish(),
                distant.finish(),
                s.collar.finish(),
                s.steel.finish(),
                s.stitches.finish(),
                s.stamp.finish(),
                s.thread.finish(),
            ] {
                mesh.duplicate_vertices();
                let Some(VertexAttributeValues::Float32x3(normals)) =
                    mesh.attribute(Mesh::ATTRIBUTE_NORMAL)
                else {
                    unreachable!()
                };
                assert!(normals.iter().all(|n| Vec3::from(*n).is_normalized()));
                let Some(VertexAttributeValues::Float32x3(positions)) =
                    mesh.attribute(Mesh::ATTRIBUTE_POSITION)
                else {
                    unreachable!()
                };
                assert!(positions.iter().flatten().all(|f| f.is_finite()));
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
                top < table.height_m - 0.15,
                "{} has its first surface at {top}",
                pocket.id
            );
        }
    }

    #[test]
    fn cushion_occlusion_stays_inside_the_bed() {
        let table: TableSpec =
            ron::from_str(include_str!("../../../assets/tables/chinese-nine-foot.ron")).unwrap();
        let g = table.geometry();
        let mut s = Surface::default();
        for rail in &g.rails {
            s.cushion_ao(rail, &g.bed_outline, table.height_m);
        }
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
    }
}
