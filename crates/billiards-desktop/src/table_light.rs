//! One render-pose snapshot feeds both the cloth and every glossy ball.
//! The CPU bins near-field shadow casters. Reflections may still hit objects
//! anywhere on the table, including objects outside the player's field of view.
mod rails;

use crate::{
    ball_set,
    cue::{CueSections, ShaftBend},
    replay::Replay,
    scene::{BallVisual, Cue},
    settings::LightingQuality,
    studio::{BelowFixture, CANOPY, ENVIRONMENT_SCALE, ROOM_DIFFUSE},
    transport::LightMaps,
};
use bevy::{
    prelude::*,
    render::{RenderApp, extract_resource::ExtractResource, storage::ShaderBuffer},
};
use billiards_domain::{Pocket, TableGeometry, TableSpec};
use billiards_game::{Rack, Session};

// Storage layout matches assets/shaders/table_light.wesl. Each cell carries
// one u32 bitset. This covers a full rack plus spare slots for custom layouts.
const GRID: UVec2 = UVec2::new(32, 16);
const POCKET_START: usize = 5 + 7;
const PAPER: usize = POCKET_START + 4;
const BEND: usize = PAPER + 1;
const SIDE_BEND: usize = BEND + 1;
const TRANSPORT: usize = SIDE_BEND + 1;
const TILE_START: usize = TRANSPORT + 1;
const CUE_START: usize = TILE_START + 32 * 16 / 4;
pub(crate) const MAX_SECTIONS: usize = 32;
const RING_CHORDS: usize = 6;
#[cfg(test)]
pub(crate) const BENT_SHAFT_SECTIONS: usize = 3 * RING_CHORDS;
const FIRST_BALL: usize = CUE_START + 2 * MAX_SECTIONS;
const STRIDE: usize = 3;
const MIN_ROWS: usize = FIRST_BALL + 16 * STRIDE;

#[derive(Resource, Clone, ExtractResource)]
#[extract_app(RenderApp)]
pub struct TableLight {
    pub snapshot: Handle<ShaderBuffer>,
    pub rails: Handle<ShaderBuffer>,
    pub room: Handle<Image>,
    pub maps: LightMaps,
    pub revision: u64,
    pub visible: u32,
    epoch: u16,
    layout: Option<(usize, Option<Rack>, bool, bool)>,
}

/// Symmetry reduces the six holes in the reflected slate to two profiles.
/// Pack the actual slate cuts when building the table, including custom sizes.
#[derive(Component)]
pub struct Openings {
    cuts: [[f32; 4]; 4],
    tree: Vec<[f32; 4]>,
    jaw_reach: f32,
}

impl Openings {
    pub fn new(geometry: &TableGeometry, table: &TableSpec) -> Self {
        let extent = crate::surface::outer_rail_size(table) * 0.5;
        let half = Vec2::new(table.length_m, table.width_m) * 0.5;
        // The straight part of each face joins its two jaw arcs directly.
        // Bound those arcs about the nominal mouths for the ray fast path.
        let jaw_reach = geometry
            .rails
            .iter()
            .flat_map(|rail| &rail.face)
            .map(|p| {
                let gap = half - Vec2::new(p.x.abs(), p.z.abs());
                gap.length().min(Vec2::new(p.x, gap.y).length())
            })
            .fold(0., f32::max);
        let profile = |p: &Pocket| {
            let [a, b] = p.capture;
            let center = (a + b) * 0.5;
            let depth = (a - p.shelf_edge.ends[0]).dot(p.outward);
            [
                center.x.abs(),
                center.z.abs(),
                (a - b).length() * 0.5,
                depth,
            ]
        };
        let [corner, side] = [&geometry.pockets[0], &geometry.pockets[1]];
        let [a, b] = [corner.shelf_edge, side.shelf_edge];
        Self {
            cuts: [
                profile(corner),
                profile(side),
                [a.half_width, a.sag, b.half_width, b.sag],
                [extent.x, extent.y, a.radius(), b.radius()],
            ],
            tree: rails::pack(geometry),
            jaw_reach: jaw_reach + 0.0001,
        }
    }
}

impl TableLight {
    pub fn new(
        quality: LightingQuality,
        server: &AssetServer,
        images: &mut Assets<Image>,
        buffers: &mut Assets<ShaderBuffer>,
    ) -> Self {
        Self {
            snapshot: buffers.add(ShaderBuffer::from(vec![[0.0_f32; 4]; MIN_ROWS])),
            rails: buffers.add(ShaderBuffer::from(vec![[0.0_f32; 4]; 2])),
            room: server.load(ROOM_DIFFUSE),
            maps: LightMaps::new(quality, images, buffers),
            revision: 0,
            visible: 0,
            epoch: 0,
            layout: None,
        }
    }
}

fn bin(tiles: &mut [[f32; 4]], half: Vec2, center: Vec2, height: f32, index: usize) {
    if index >= 32 {
        return;
    } // The shader also evaluates overflow casters.
    let cell = |p: Vec2| {
        ((p / half * 0.5 + 0.5) * GRID.as_vec2())
            .as_uvec2()
            .min(GRID - UVec2::ONE)
    };
    // Include the furthest possible penumbra at the end of the long strips.
    let margin = Vec2::splat(4.5 * height);
    let lo = cell(center - margin);
    let hi = cell(center + margin);
    for z in lo.y..=hi.y {
        for x in lo.x..=hi.x {
            let i = (z * GRID.x + x) as usize;
            let mask = &mut tiles[i / 4][i % 4];
            *mask = f32::from_bits(mask.to_bits() | (1 << index));
        }
    }
}

/// Leave the template at the foot spot, independent of the moving balls.
fn paper_geometry(rack: Option<Rack>, table: &TableSpec) -> [f32; 4] {
    let Some(rack @ (Rack::ChineseEight | Rack::Six | Rack::Nine)) = rack else {
        return [0.; 4];
    };
    let rows = rack.rows();
    let widest = rows.iter().map(|r| r.len()).max().unwrap();
    [
        table.length_m * 0.25,
        Rack::pitch(table),
        (rows.len() - 1) as f32,
        (widest - 1) as f32 * 0.5,
    ]
}

/// Split the ash only during motion. The ball shader intersects each short
/// taper along a chord of the same curve used for the visible mesh.
fn pack_cue(rows: &mut [[f32; 4]], pieces: &[[[f32; 4]; 2]], bend: ShaftBend, right: Vec3) {
    let [amount, bridge, peak, splice] = bend.shader();
    rows[BEND] = bend.shader();
    rows[SIDE_BEND] = bend.side_shader(right);
    let mut count = 0;
    for &[[start, end, r0, r1], tint] in pieces {
        let mut left = [start, r0];
        let mut span = |to: f32, steps: usize| {
            let from = left[0];
            for i in 1..=steps {
                let depth = if i == steps {
                    to
                } else {
                    from.lerp(to, i as f32 / steps as f32)
                };
                let radius = if depth == end {
                    r1
                } else {
                    r0.lerp(r1, (depth - start) / (end - start))
                };
                assert!(count < MAX_SECTIONS);
                rows[CUE_START + 2 * count] = [left[0], depth, left[1], radius];
                rows[CUE_START + 2 * count + 1] = tint;
                count += 1;
                left = [depth, radius];
            }
        };
        if end == splice && (amount != 0. || bend.side_m != 0.) {
            // Before contact up to 6 mm of vertical preload needs eight
            // chords per cubic. Both post-impact peaks are <= 3 mm, so six
            // suffice for < 0.07 mm error within the 32-section budget.
            let sideways = bend.side_m != 0.;
            span(bridge, if sideways { RING_CHORDS } else { 1 });
            if amount != 0. {
                let n = if sideways { RING_CHORDS } else { 8 };
                span(peak, n);
                span(end, n);
            } else {
                span(end, 1);
            }
        } else {
            span(end, 1);
        }
    }
    rows[4][0] = count as f32;
}

pub fn upload(
    (session, replay, openings): (Res<Session>, Res<Replay>, Single<Ref<Openings>>),
    profiles: Query<(&CueSections, &Visibility), BelowFixture>,
    mut light: ResMut<TableLight>,
    mut buffers: ResMut<Assets<ShaderBuffer>>,
    balls: Query<(&BallVisual, &Transform, &Visibility), BelowFixture>,
    cue: Single<(&Transform, &Visibility, &ShaftBend), (With<Cue>, BelowFixture)>,
    mut rows: Local<Vec<[f32; 4]>>,
) {
    let table = &session.setup().table;
    let half = Vec2::new(table.length_m, table.width_m) * 0.5;
    let radius = table.ball_radius_m;
    rows.clear();
    rows.resize(
        MIN_ROWS.max(FIRST_BALL + STRIDE * balls.iter().len()),
        [0.; 4],
    );
    let [r, g, b] = CANOPY.radiance;
    rows[0] = [r, g, b, CANOPY.height];
    rows[4][1] = ENVIRONMENT_SCALE;
    rows[4][2] = crate::surface::rail_height(radius);
    rows[1] = [half.x, half.y, table.height_m, radius];
    let (pose, visibility, bend) = cue.into_inner();
    if *visibility != Visibility::Hidden {
        let (profile, _) = profiles
            .iter()
            .find(|(_, vis)| **vis != Visibility::Hidden)
            .expect("one selected cue");
        let pieces = &profile.pieces;
        let length = pieces.last().unwrap()[0][1];
        rows[2] = pose.translation.extend(profile.tip).to_array();
        rows[3] = (-(pose.rotation * Vec3::Y)).extend(length).to_array();
        pack_cue(&mut rows, pieces, *bend, pose.rotation * Vec3::NEG_Z);
    }
    for (i, (x, z, w, d)) in CANOPY.strips.into_iter().enumerate() {
        rows[5 + i] = [x, z, 0.5 * w, 0.5 * d];
    }
    rows[POCKET_START..PAPER].copy_from_slice(&openings.cuts);
    if openings.is_changed() {
        let mut tree = buffers.get_mut(&light.rails).unwrap();
        tree.clear();
        tree.extend_from_slice(&openings.tree);
    }
    let paper = match replay.active() {
        Some((clip, player)) => clip.rack_template(player.time),
        None => session.rack_template(),
    };
    rows[PAPER] = paper_geometry(paper, table);
    let mut count = 0;
    for (ball, pose, vis) in &balls {
        if *vis == Visibility::Hidden {
            continue;
        }
        let n = ball.number;
        let p = pose.translation;
        let offset = FIRST_BALL + count * STRIDE;
        rows[offset] = p.extend(radius).to_array();
        rows[offset + 1] = ball_set::color(n)
            .to_linear()
            .to_vec3()
            .extend(n as f32)
            .to_array();
        rows[offset + 2] = pose.rotation.conjugate().to_array();
        bin(
            &mut rows[TILE_START..CUE_START],
            half,
            p.xz(),
            (p.y - table.height_m).max(radius),
            count,
        );
        count += 1;
    }
    rows[4][3] = count as f32;
    // A vacated chart must not retain history when the same ball is
    // reintroduced at the same position, e.g. by a re-rack or replay cut.
    let layout = (
        session.practice_index(),
        paper,
        replay.active().is_some(),
        session.reset_pending(),
    );
    if openings.is_changed() || light.visible != count as u32 || light.layout != Some(layout) {
        light.epoch = light.epoch.wrapping_add(1);
        light.layout = Some(layout);
    }
    rows[TRANSPORT] = [
        light.maps.quality.reflections() as f32,
        light.maps.quality.samples() as f32,
        f32::from(light.epoch),
        openings.jaw_reach,
    ];
    // Compare raw words. Large custom layouts may have a tile bit pattern
    // that would otherwise compare as a NaN or as negative zero.
    let buffer = buffers.get(&light.snapshot).expect("table light buffer");
    if openings.is_changed()
        || !buffer.cast_slice::<[u32; 4]>().is_some_and(|cached| {
            cached
                .iter()
                .copied()
                .eq(rows.iter().map(|r| r.map(f32::to_bits)))
        })
    {
        let mut buffer = buffers.get_mut(&light.snapshot).unwrap();
        buffer.clear();
        buffer.extend_from_slice(rows.as_slice());
        light.revision = light.revision.wrapping_add(1);
        light.visible = count as u32;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn snooker_reflection_tracks_the_same_bridge_peak_and_taper_as_the_mesh() {
        use crate::{cue::CueLine, settings::CueKind};
        use billiards_domain::{CueTipOffset, DEFAULT_ELEVATION_RAD};
        let line = CueLine::new(
            Vec3::X,
            0.028575,
            CueTipOffset::CENTER,
            CueKind::Snooker,
            DEFAULT_ELEVATION_RAD,
        );
        let splice = ShaftBend::default().shader()[3];
        let ash = [[0.013, splice, 0.00483, 0.01121], [1.; 4]];
        let mut rows = [[0.; 4]; MIN_ROWS];
        for (advance, vertical, side, sections) in [
            (-0.45, 0.006, 0., 17),
            (-0.12, 0.006, 0., 17),
            (0., 0.006, 0., 17),
            (0.125, 0.006, 0., 17),
            (0., 0., -0.0026, 7),
            (0.015, -0.003, 0.0026, 18),
            (0.125, 0.003, -0.0026, 18),
        ] {
            let bend = ShaftBend::new(&line, advance, vertical, side);
            pack_cue(&mut rows, &[ash], bend, Vec3::Z);
            assert_eq!(rows[BEND], bend.shader());
            assert_eq!(rows[SIDE_BEND], [side, ash[0][0], 0., 1.]);
            assert_eq!(rows[4][0], sections as f32);
            let mut prev = [ash[0][0], ash[0][2]];
            let offset = |d| Vec2::new(bend.at(d).0, bend.side_at(d).0);
            for i in 0..sections {
                let [x, y, a, b] = rows[CUE_START + 2 * i];
                assert_eq!([x, a], prev);
                assert!(y > x && b > a);
                for j in 0..=12 {
                    let t = j as f32 / 12.;
                    let chord = offset(x).lerp(offset(y), t);
                    assert!(chord.distance(offset(x.lerp(y, t))) < 0.00007);
                }
                prev = [y, b];
            }
            assert_eq!(prev, [splice, ash[0][3]]);
        }
        pack_cue(&mut rows, &[ash], default(), Vec3::Z);
        assert_eq!(rows[4][0], 1.);
        assert_eq!(rows[CUE_START], ash[0]);
        assert_eq!(rows[BEND][0], 0.);
        assert_eq!(rows[SIDE_BEND][0], 0.);
    }

    #[test]
    fn templates_use_the_foot_spot_and_the_correct_outline() {
        let table: TableSpec =
            ron::from_str(include_str!("../../../assets/tables/chinese-nine-foot.ron")).unwrap();
        let x = table.length_m * 0.25;
        let pitch = Rack::pitch(&table);
        for (rack, last, half) in [
            (Rack::ChineseEight, 4., 2.),
            (Rack::Nine, 4., 1.),
            (Rack::Six, 2., 1.),
        ] {
            assert_eq!(paper_geometry(Some(rack), &table), [x, pitch, last, half]);
        }
        assert_eq!(paper_geometry(None, &table), [0.; 4]);
        assert_eq!(paper_geometry(Some(Rack::Four), &table), [0.; 4]);
    }

    #[test]
    fn reflected_openings_share_the_positions_and_curvature_of_all_six_cuts() {
        let table: billiards_domain::TableSpec =
            ron::from_str(include_str!("../../../assets/tables/chinese-nine-foot.ron")).unwrap();
        let geometry = table.geometry();
        let extent = crate::surface::outer_rail_size(&table) * 0.5;
        let openings = Openings::new(&geometry, &table);
        let [corner, side, shelf, frame] = openings.cuts;
        assert!((0.095..0.11).contains(&openings.jaw_reach));
        assert_eq!(Vec2::new(frame[0], frame[1]), extent);
        for p in &geometry.pockets {
            let middle = p.outward.x == 0.;
            let [x, z, r, depth] = if middle { side } else { corner };
            let centre = (p.capture[0] + p.capture[1]) * 0.5;
            assert!((centre.x.abs() - x).abs() < 1e-6 && (centre.z.abs() - z).abs() < 1e-6);
            assert!(((p.capture[0] - centre).length() - r).abs() < 1e-6);
            let index = usize::from(middle);
            let sag = shelf[2 * index + 1];
            assert!(((centre - p.shelf(0.5)).length() - depth - sag).abs() < 1e-6);
            assert!((frame[2 + index] - p.shelf_edge.radius()).abs() < 1e-6);
        }
    }

    #[test]
    fn near_field_masks_cover_edges_and_do_not_wrap_rows() {
        let half = Vec2::new(1.27, 0.635);
        let mut tiles = [[0.; 4]; 128];
        for i in 0..16 {
            bin(&mut tiles, half, Vec2::ZERO, 0.028575, i);
        }
        for z in 7..=8 {
            for x in 15..=16 {
                let k = z * 32 + x;
                assert_eq!(tiles[k / 4][k % 4].to_bits(), 65535);
            }
        }
        bin(&mut tiles, half, half, 0.028575, 31);
        assert_eq!(tiles[127][3].to_bits(), 1 << 31);
        assert_eq!(tiles[120][0], 0.);
        assert_eq!(tiles[0][0], 0.);
    }

    #[test]
    fn strips_match_the_aperture_area_and_crown_plane() {
        let area: f32 = CANOPY.strips.iter().map(|(_, _, x, z)| x * z).sum();
        assert!((area - 0.28768).abs() < 0.0001);
        assert!((CANOPY.height - 2.215).abs() < 0.001);
    }
}
