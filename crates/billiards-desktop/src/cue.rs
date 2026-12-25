//! Complete cues, in metres, with +Y pointing at the chalked face.
//! The rounded crown is tangent to the selected point in the shaft's frame.
mod bending;
pub(crate) mod clearance;
mod snooker;
pub(crate) use bending::ShaftBend;

use crate::{
    chalk::{Chalk, Face},
    settings::{CueKind, SideSpinMode},
    surface::Palette,
};
use bevy::{
    asset::RenderAssetUsages,
    ecs::system::SystemParam,
    image::{ImageAddressMode, ImageSampler, ImageSamplerDescriptor},
    mesh::VertexAttributeValues,
    prelude::*,
    render::render_resource::{Extent3d, TextureDimension, TextureFormat},
};
use billiards_domain::CueTipOffset;

const BRIDGE_DISTANCE_M: f32 = 0.25;

/// Horizontal shaft direction before squirt. The camera stays on `aim`.
pub(crate) fn shaft_direction(
    aim: Vec3,
    radius: f32,
    side: f32,
    kind: CueKind,
    mode: SideSpinMode,
) -> Vec3 {
    if mode == SideSpinMode::Parallel || side == 0. {
        return aim;
    }
    // In plan view the crown centre is (ball + crown radius) * side
    // off the ball centre, perpendicular to the new shaft. For that line
    // to pass through the bridge, this offset must equal D * sin(yaw).
    let offset = (radius + kind.crown_radius()) * side;
    let sin = (offset / BRIDGE_DISTANCE_M).clamp(-1., 1.);
    let cos = (1. - sin * sin).sqrt();
    aim * cos + aim.cross(Vec3::Y) * sin
}

pub(crate) struct CueLine {
    pub(crate) axis: Vec3,
    /// Offset from the original ball centre to the centre of the rounded
    /// chalk cap at contact. The cue model's origin is the apex of that cap.
    pub(crate) crown: Vec3,
    pub(crate) radius: f32,
    pub(crate) kind: CueKind,
}

impl CueLine {
    pub(crate) fn new(
        dir: Vec3,
        radius: f32,
        tip: CueTipOffset,
        kind: CueKind,
        angle: f32,
    ) -> Self {
        let dir = dir.normalize();
        let (rise, run) = angle.sin_cos();
        let axis = dir * run - Vec3::Y * rise;
        let right = dir.cross(Vec3::Y);
        let up = right.cross(axis);
        let depth = (1. - tip.side * tip.side - tip.height * tip.height).sqrt();
        let normal = right * tip.side + up * tip.height - axis * depth;
        Self {
            axis,
            crown: normal * (radius + kind.crown_radius()),
            radius,
            kind,
        }
    }

    pub(crate) fn apex(&self, advance: f32) -> Vec3 {
        self.crown + self.axis * (self.kind.crown_radius() + advance)
    }

    /// Distance from the apex at impact to the virtual bridge plane.
    fn bridge_depth(&self) -> f32 {
        let run = self.axis.xz().length();
        (BRIDGE_DISTANCE_M + self.apex(0.).xz().dot(self.axis.xz()) / run) / run
    }
}

#[derive(Clone, Copy)]
enum Finish {
    Ash,
    Copper,
    Ebony,
    Brass,
    Chalk,
    Chrome,
    Graphite,
    Ivory,
    Leather,
    Maple,
    Walnut,
    Wrap,
}

/// Axial distances from the chalk apex and the radius at each end, in metres.
/// Both the lathe and the swept collision shape use the uncut shaft.
#[derive(Clone, Copy)]
struct Section {
    start: f32,
    end: f32,
    radius: f32,
    bottom: f32,
    finish: Finish,
}

fn sections(kind: CueKind) -> Vec<Section> {
    let tip = kind.tip_mm() * 0.0005;
    let mut sections = Vec::with_capacity(22);
    let mut start = 0.;
    let mut radius = 0.0005;
    let mut section = |end, bottom, finish| {
        sections.push(Section {
            start,
            end,
            radius,
            bottom,
            finish,
        });
        start = end;
        radius = bottom;
    };
    let crown = kind.crown_radius();
    for i in 1..=6 {
        let r = tip * (i as f32 / 6.);
        section(crown - (crown * crown - r * r).sqrt(), r, Finish::Chalk);
    }
    section(0.0049, tip, Finish::Leather);
    match kind {
        CueKind::Chinese => {
            section(0.0057, tip, Finish::Ivory);
            section(0.014, 0.00535, Finish::Ebony);
            section(0.30, 0.00655, Finish::Graphite);
            section(0.84, 0.0109, Finish::Graphite);
            section(0.843, 0.011, Finish::Brass);
            section(1.057, 0.0126, Finish::Ebony);
            section(1.065, 0.0127, Finish::Chrome);
            section(1.39, 0.0147, Finish::Ebony);
            section(1.394, 0.0147, Finish::Brass);
            section(1.437, 0.0149, Finish::Ebony);
            section(1.448, 0.0143, Finish::Wrap);
        }
        CueKind::Snooker => {
            section(0.013, tip + 0.00008, Finish::Brass);
            section(snooker::BUTT_START, 0.01121, Finish::Ash);
            section(1.082, 0.0123, Finish::Ebony);
            section(1.096, 0.0124, Finish::Brass);
            section(1.435, 0.0146, Finish::Ebony);
            section(1.439, 0.0146, Finish::Ivory);
            section(snooker::BUTT_END, 0.0147, Finish::Ebony);
            section(1.473, 0.014, Finish::Wrap);
        }
        CueKind::American => {
            section(0.024, tip, Finish::Ivory);
            section(0.29, 0.0067, Finish::Maple);
            section(0.745, 0.0104, Finish::Maple);
            section(0.751, 0.0105, Finish::Wrap);
            section(0.756, 0.0106, Finish::Chrome);
            section(0.768, 0.0108, Finish::Brass);
            section(0.773, 0.0109, Finish::Chrome);
            section(0.779, 0.0110, Finish::Wrap);
            section(1.02, 0.0128, Finish::Walnut);
            section(1.32, 0.0146, Finish::Wrap);
            section(1.326, 0.0147, Finish::Brass);
            section(1.425, 0.0153, Finish::Walnut);
            section(1.445, 0.0148, Finish::Wrap);
        }
        CueKind::Jump => {
            // Short two-piece jump cue, light maple shaft and brass joint.
            section(0.013, tip, Finish::Ivory);
            section(0.017, tip, Finish::Ebony);
            section(0.020, tip, Finish::Brass);
            section(0.34, 0.0082, Finish::Maple);
            section(0.69, 0.0112, Finish::Maple);
            section(0.698, 0.0114, Finish::Brass);
            section(0.738, 0.0118, Finish::Ebony);
            section(0.743, 0.0119, Finish::Ivory);
            section(0.96, 0.0135, Finish::Walnut);
            section(0.97, 0.0136, Finish::Brass);
            section(1.036, 0.014, Finish::Ebony);
            section(1.05, 0.0136, Finish::Wrap);
        }
        CueKind::Break => {
            // Stiff, broad carbon shaft with a short reinforced ferrule
            // and twin copper rings visible from the address position.
            section(0.016, tip, Finish::Ivory);
            section(0.019, tip, Finish::Copper);
            section(0.023, tip, Finish::Ebony);
            section(0.0245, tip, Finish::Copper);
            section(0.34, 0.00715, Finish::Graphite);
            section(0.73, 0.0108, Finish::Graphite);
            section(0.734, 0.01085, Finish::Copper);
            section(0.751, 0.011, Finish::Ebony);
            section(0.755, 0.01105, Finish::Copper);
            section(1.00, 0.0131, Finish::Graphite);
            section(1.008, 0.0132, Finish::Copper);
            section(1.365, 0.0149, Finish::Wrap);
            section(1.371, 0.015, Finish::Copper);
            section(1.451, 0.0153, Finish::Ebony);
            section(1.466, 0.0148, Finish::Wrap);
        }
    }
    sections
}

#[cfg(test)]
pub(crate) fn shaft_radius_at(kind: CueKind, depth: f32) -> Option<f32> {
    let piece = sections(kind)
        .into_iter()
        .find(|s| (s.start..=s.end).contains(&depth))?;
    let t = (depth - piece.start) / (piece.end - piece.start);
    Some(piece.radius.lerp(piece.bottom, t))
}

/// Each entry describes the very same lathed section used for the mesh.
/// Store the axial interval, both radii, mean linear tint and metallic weight.
#[derive(Component)]
pub struct CueSections {
    pub tip: f32,
    pub pieces: Vec<[[f32; 4]; 2]>,
    crown: Vec<Handle<Mesh>>,
}

fn crown_vertices(mesh: &Mesh) -> &[[f32; 3]] {
    mesh.attribute(Mesh::ATTRIBUTE_POSITION)
        .and_then(VertexAttributeValues::as_float3)
        .expect("cue crown positions")
}

impl CueSections {
    fn show_chalk(&self, face: &Face, meshes: &mut Assets<Mesh>) {
        for handle in &self.crown {
            let mut mesh = meshes.get_mut(handle).expect("cue crown mesh");
            let colors: Vec<_> = crown_vertices(&mesh)
                .iter()
                .map(|&[x, _, z]| {
                    // Local X is up and Z points to the player's left. Tint the
                    // existing blue chalk texture towards bare brown leather.
                    let level = face.level_at(Vec2::new(-z, x) / self.tip);
                    let tint = Vec3::ONE.lerp(Vec3::new(2.5, 0.20, 0.06), 1. - level * level);
                    tint.extend(1.).to_array()
                })
                .collect();
            mesh.insert_attribute(Mesh::ATTRIBUTE_COLOR, colors);
        }
    }
}

fn wood_grain(height: usize, length_mm: f32, color: impl Fn(f32, f32) -> [u8; 4]) -> Image {
    let (mut w, mut h) = (snooker::WIDTH, height);
    let mut pixels = Vec::with_capacity(w * h * 6);
    for y in 0..h {
        let z = (1. - (y as f32 + 0.5) / h as f32) * length_mm;
        for x in 0..w {
            let u = (x as f32 + 0.5) / w as f32;
            pixels.extend(color(u, z));
        }
    }
    let mut image = Image::new_uninit(
        Extent3d {
            width: w as u32,
            height: h as u32,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        TextureFormat::Rgba8UnormSrgb,
        RenderAssetUsages::RENDER_WORLD,
    );
    // Include all mips so the end grain does not flicker when zooming out.
    while w > 1 || h > 1 {
        let start = pixels.len() - w * h * 4;
        for y in 0..(h / 2).max(1) {
            for x in 0..(w / 2).max(1) {
                let base = start + 8 * (y * w + x);
                let dx = if w > 1 { 4 } else { 0 };
                let dy = if h > 1 { 4 * w } else { 0 };
                for i in base..base + 4 {
                    let sum = [i, i + dx, i + dy, i + dx + dy]
                        .map(|j| pixels[j] as u16)
                        .iter()
                        .sum::<u16>();
                    pixels.push(((sum + 2) / 4) as u8);
                }
            }
        }
        w = (w / 2).max(1);
        h = (h / 2).max(1);
        image.texture_descriptor.mip_level_count += 1;
    }
    image.data = Some(pixels);
    image.sampler = ImageSampler::Descriptor(ImageSamplerDescriptor {
        address_mode_u: ImageAddressMode::Repeat,
        anisotropy_clamp: 16,
        ..ImageSamplerDescriptor::linear()
    });
    image
}

pub fn spawn(
    commands: &mut Commands,
    parent: Entity,
    palette: &Palette,
    meshes: &mut Assets<Mesh>,
    materials: &mut Assets<StandardMaterial>,
    images: &mut Assets<Image>,
) {
    let ebony = StandardMaterial {
        base_color: Color::srgb_u8(26, 19, 16),
        perceptual_roughness: 0.25,
        clearcoat: 0.55,
        clearcoat_perceptual_roughness: 0.13,
        ..default()
    };
    // The inlay map includes the ebony tint. Retain the original finish and
    // use its plain tint for the ball reflection, as for the shaft below.
    let ebony_tint = ebony.base_color;
    let inlaid_ebony = materials.add(StandardMaterial {
        base_color: Color::WHITE,
        base_color_texture: Some(images.add(wood_grain(
            2048,
            snooker::BUTT_LENGTH * 1000.,
            snooker::butt_color,
        ))),
        ..ebony.clone()
    });
    let ebony = materials.add(ebony);
    let copper = materials.add(StandardMaterial {
        base_color: Color::srgb_u8(225, 117, 60),
        metallic: 0.86,
        perceptual_roughness: 0.29,
        ..default()
    });
    let ash = materials.add(StandardMaterial {
        base_color_texture: Some(images.add(wood_grain(
            4096,
            snooker::ASH_LENGTH_MM,
            snooker::ash_color,
        ))),
        // The shaft ORM already contains the burnished wood roughness.
        // Keep the finish satin so specular sparkle cannot mask the points.
        perceptual_roughness: 1.0,
        clearcoat: 0.10,
        clearcoat_perceptual_roughness: 0.34,
        ..materials
            .get(&palette.maple)
            .expect("shaft material")
            .clone()
    });
    for kind in CueKind::ALL {
        let cue = commands
            .spawn((
                kind,
                ChildOf(parent),
                Transform::default(),
                Visibility::Hidden,
            ))
            .id();
        let tip = kind.tip_mm() * 0.0005;
        let mut pieces = Vec::new();
        let mut crown = Vec::new();
        const SIDES: u32 = 48;
        for Section {
            start: position,
            end,
            radius,
            bottom,
            finish,
        } in sections(kind)
        {
            let material = match finish {
                Finish::Ash => &ash,
                Finish::Copper => &copper,
                Finish::Ebony if kind == CueKind::Snooker => &inlaid_ebony,
                Finish::Ebony => &ebony,
                Finish::Brass => &palette.brass,
                Finish::Chalk => &palette.chalk,
                Finish::Chrome => &palette.chrome,
                Finish::Graphite => &palette.graphite,
                Finish::Ivory => &palette.ivory,
                Finish::Leather => &palette.leather,
                Finish::Maple => &palette.maple,
                Finish::Walnut => &palette.walnut,
                Finish::Wrap => &palette.wrap,
            };
            let finish = materials.get(material).expect("cue finish");
            let tint = if *material == palette.graphite {
                Color::srgb_u8(41, 45, 48)
            } else if *material == ash {
                Color::srgb_u8(221, 181, 128)
            } else if *material == inlaid_ebony {
                ebony_tint
            } else if *material == palette.maple {
                Color::srgb_u8(234, 202, 154)
            } else if *material == palette.walnut {
                Color::srgb_u8(82, 34, 35)
            } else if *material == palette.chalk {
                Color::srgb_u8(49, 100, 126)
            } else {
                finish.base_color
            };
            pieces.push([
                [position, end, radius, bottom],
                tint.to_linear()
                    .to_vec3()
                    .extend(finish.metallic)
                    .to_array(),
            ]);
            let mut piece = ConicalFrustum {
                radius_top: radius,
                radius_bottom: bottom,
                height: end - position,
            }
            .mesh()
            .resolution(SIDES)
            .segments(if *material == ash { bending::RINGS } else { 1 })
            .build();
            if *material == palette.chalk {
                // All six rings and the small disc closing the apex share one
                // projection. Frustum cap UVs would repeat the entire texture.
                let uvs: Vec<_> = crown_vertices(&piece)
                    .iter()
                    .map(|&[x, _, z]| [0.5 + x / (2. * tip), 0.5 - z / (2. * tip)])
                    .collect();
                piece.insert_attribute(Mesh::ATTRIBUTE_UV_0, uvs);
                // Include the vertex-colour pipeline in the initial GPU warmup.
                piece.insert_attribute(
                    Mesh::ATTRIBUTE_COLOR,
                    vec![[1.0; 4]; piece.count_vertices()],
                );
            } else if (*material == palette.graphite || *material == inlaid_ebony)
                && let Some(VertexAttributeValues::Float32x2(uvs)) =
                    piece.attribute_mut(Mesh::ATTRIBUTE_UV_0)
            {
                // Map only the sides. Continue the inlays across the brass joint
                // and the graphite fibres across the two carbon tapers.
                for [_, v] in uvs.iter_mut().take(2 * (SIDES as usize + 1)) {
                    let depth = end - *v * (end - position);
                    *v = if *material == inlaid_ebony {
                        (snooker::BUTT_END - depth) / snooker::BUTT_LENGTH
                    } else {
                        1. - depth / 0.29
                    };
                }
            }
            let piece = piece.with_generated_tangents().expect("cue tangents");
            let flexible = (*material == ash).then(|| bending::AshMesh::new(&piece));
            let mesh = meshes.add(piece);
            if *material == palette.chalk {
                crown.push(mesh.clone());
            }
            let mut entity = commands.spawn((
                ChildOf(cue),
                Span {
                    start: position,
                    length: end - position,
                },
                Mesh3d(mesh),
                MeshMaterial3d(material.clone()),
                Transform::from_xyz(0., -(position + end) * 0.5, 0.),
            ));
            if let Some(flexible) = flexible {
                entity.insert(flexible);
            }
        }
        commands
            .entity(cue)
            .insert(CueSections { tip, pieces, crown });
    }
}

#[derive(Component)]
pub struct Span {
    start: f32,
    length: f32,
}

// Move the *visible* end of the cue away from the lens as it rises through
// the eye line. The real shaft still casts a shadow. Changing the camera's
// near plane here would also cut a hole in the cloth and nearby balls.
fn visible_length(eye: Vec3, cue: &Transform) -> f32 {
    let axis = -(cue.rotation * Vec3::Y);
    let to_eye = eye - cue.translation;
    let distance = to_eye.dot(axis);
    if distance <= 0. || distance >= 1.6 {
        return f32::INFINITY;
    }
    let clearance = to_eye.cross(axis).length();
    let t = ((clearance - 0.008) / 0.065).clamp(0., 1.);
    let t = t * t * (3. - 2. * t);
    distance * t / (1. - 0.999 * t)
}

type SectionFilter = (
    Without<Camera3d>,
    Without<crate::scene::Cue>,
    Without<crate::scene::BallVisual>,
    Without<CueKind>,
);

pub fn clip_near_eye(
    eye: Single<&Transform, With<Camera3d>>,
    cue: Single<(&Transform, &ShaftBend), With<crate::scene::Cue>>,
    mut pieces: Query<
        (
            &Span,
            &mut Transform,
            &mut Visibility,
            &Mesh3d,
            Option<&mut bending::AshMesh>,
        ),
        SectionFilter,
    >,
    mut meshes: ResMut<Assets<Mesh>>,
) {
    let (cue, bend) = cue.into_inner();
    let reach = visible_length(eye.translation, cue);
    for (span, mut transform, mut visibility, mesh, ash) in &mut pieces {
        let length = (reach - span.start).min(span.length);
        if length <= 0. {
            visibility.set_if_neq(Visibility::Hidden);
            continue;
        }
        visibility.set_if_neq(Visibility::Inherited);
        let mut pose = Transform::from_xyz(0., -span.start - 0.5 * length, 0.);
        pose.scale.y = length / span.length;
        if let Some(mut ash) = ash {
            ash.update(&mut meshes, mesh, span, pose.scale.y, *bend);
        }
        transform.set_if_neq(pose);
    }
}

/// The mesh and the HUD must follow the same cue, including a borrowed
/// break cue and playback of an earlier shot during a live roll.
#[derive(SystemParam)]
pub struct TipView<'w> {
    settings: Res<'w, crate::settings::Settings>,
    controls: Res<'w, crate::controls::Controls>,
    replay: Res<'w, crate::replay::Replay>,
    session: Res<'w, billiards_game::Session>,
    chalk: Res<'w, Chalk>,
}

impl TipView<'_> {
    pub fn current(&self) -> (CueKind, &Face, CueTipOffset) {
        if let Some((clip, player)) = self.replay.active() {
            (
                clip.impact.cue,
                clip.chalk_at(player.time),
                clip.impact.shot.tip,
            )
        } else if (self.controls.finish.is_some()
            || self.session.phase() == billiards_game::SessionPhase::InMotion)
            && let Some((impact, _)) = self.replay.latest()
        {
            (impact.cue, self.chalk.face(impact.cue), impact.shot.tip)
        } else {
            let cue = self.settings.cue();
            (cue, self.chalk.face(cue), self.controls.tip())
        }
    }

    pub fn can_chalk(&self) -> bool {
        self.replay.player.is_none() && self.controls.can_chalk(&self.session)
    }

    pub fn just_chalked(&self, now: f64) -> bool {
        self.controls
            .chalk_notice
            .is_some_and(|(cue, until)| cue == self.settings.cue() && now < until)
    }
}

pub fn select(
    view: TipView,
    mut meshes: ResMut<Assets<Mesh>>,
    mut shown: Local<[Option<Face>; CueKind::ALL.len()]>,
    mut cues: Query<(&CueKind, &CueSections, &mut Visibility), Without<crate::scene::Cue>>,
) {
    let (selected, face, _) = view.current();
    for (kind, profile, mut visible) in &mut cues {
        if selected != *kind {
            visible.set_if_neq(Visibility::Hidden);
            continue;
        }
        visible.set_if_neq(Visibility::Inherited);
        let last = &mut shown[*kind as usize];
        if !last.as_ref().is_some_and(|old| face.unchanged(old)) {
            profile.show_chalk(face, &mut meshes);
            *last = Some(face.clone());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use billiards_domain::{DEFAULT_ELEVATION_RAD, MAX_ELEVATION_RAD};

    #[test]
    fn side_spin_pivots_the_projected_shaft_at_the_bridge_for_every_cue() {
        use SideSpinMode::*;
        let radius = 0.028575;
        for kind in CueKind::ALL {
            for aim in [Vec3::X, Vec3::NEG_Z, Vec3::new(-0.8, 0., 0.6)] {
                let right = aim.cross(Vec3::Y);
                let bridge = -aim * 0.25;
                for (side, height) in [(0.5, 0.), (-0.5, 0.), (0.3, -0.4), (-0.3, 0.4)] {
                    let tip = CueTipOffset { side, height };
                    let dir = shaft_direction(aim, radius, side, kind, BridgePivot);
                    assert!(dir.is_normalized() && dir.dot(right) * side > 0.);
                    assert_eq!(shaft_direction(aim, radius, side, kind, Parallel), aim);
                    for angle in [0., DEFAULT_ELEVATION_RAD, MAX_ELEVATION_RAD] {
                        let line = CueLine::new(dir, radius, tip, kind, angle);
                        let parallel = CueLine::new(aim, radius, tip, kind, angle);
                        // Intersect the actual shaft with the plane 25 cm behind the ball.
                        let head = line.apex(0.);
                        let depth = (head - bridge).dot(aim) / line.axis.dot(aim);
                        assert!(line.apex(-depth).xz().abs_diff_eq(bridge.xz(), 1e-6));
                        assert!(head.dot(right) * side > 0.);
                        assert!(line.apex(-0.9).dot(right) * side < 0.);
                        assert!((head.y - parallel.apex(0.).y).abs() < 1e-7);
                        assert_eq!(line.axis.y, parallel.axis.y);
                    }
                }
            }
        }
    }

    #[test]
    fn all_tapers_fit_the_shader_shadow_and_reflection_bound() {
        for kind in CueKind::ALL {
            for s in sections(kind) {
                assert!(s.radius.max(s.bottom) <= 0.016);
            }
        }
    }

    #[test]
    fn eye_clearance_only_clips_the_part_of_the_shaft_near_the_lens() {
        let shaft = Transform::from_xyz(0., 1., 0.);
        assert_eq!(visible_length(Vec3::ZERO, &shaft), 0.);
        assert!((0.0..1.).contains(&visible_length(Vec3::X * 0.03, &shaft)));
        assert!(visible_length(Vec3::X * 0.10, &shaft) > 1.5);
        assert!(visible_length(Vec3::Y * 2., &shaft) > 1.5);
    }

    #[test]
    fn ash_rings_close_on_the_crown_and_meet_the_seam() {
        use snooker::ash_color;

        let crests = |u| {
            let dark = |mm| ash_color(u, mm as f32)[0] < 160;
            (1..710)
                .filter(|&mm| dark(mm) && !dark(mm - 1))
                .collect::<Vec<_>>()
        };
        let crown = crests(0.);
        assert!((6..=9).contains(&crown.len()), "{crown:?}");
        for z in 1..700 {
            assert!(ash_color(0., z as f32)[0].abs_diff(ash_color(1., z as f32)[0]) <= 1);
        }
        for u in [0.05, -0.05] {
            let side = crests(u);
            for apex in crown.iter().filter(|&&mm| mm < 630) {
                assert!(
                    side.iter().any(|mm| (3..68).contains(&(mm - apex))),
                    "tip {apex}, side {u} {side:?}"
                );
            }
        }
    }
}
