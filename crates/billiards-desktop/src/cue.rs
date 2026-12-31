//! Complete cues, in metres, with +Y pointing at the chalked face.
//! The rounded crown is tangent to the selected point in the shaft's frame.
mod bending;
pub(crate) mod clearance;
mod snooker;
mod styles;
pub(crate) use bending::ShaftBend;

use crate::{
    chalk::{Chalk, Face},
    settings::{CueKind, SideSpinMode},
    shaders::{CueFinish, CueMaterial},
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
use std::collections::HashMap;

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

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Finish {
    Copper,
    Ebony,
    Brass,
    Chalk,
    Chrome,
    Graphite,
    Grip,
    Inlay,
    Ivory,
    Leather,
    Maple,
    Wrap,
}

impl Finish {
    fn satin(self, kind: CueKind) -> Option<CueFinish> {
        // The floor acts on the sampled roughness. Graphite and maple have
        // median ORM values of .39 and .31, giving finishes near .58 and .52.
        let (roughness_floor, grazing_reflection) = match (kind, self) {
            (_, Self::Chalk | Self::Leather) => return None,
            (CueKind::Break, Self::Inlay) | (_, Self::Graphite) => (0.47, 0.20),
            (CueKind::Snooker, Self::Inlay) | (_, Self::Maple) => (0.44, 0.30),
            (_, Self::Ebony | Self::Inlay) => (0.40, 0.25),
            (_, Self::Grip | Self::Wrap) => (0., 0.35),
            (_, Self::Brass | Self::Copper) => (0.25, 0.65),
            (_, Self::Chrome) => (0.31, 0.65),
            (_, Self::Ivory) => (0.39, 0.35),
        };
        Some(CueFinish {
            roughness_floor,
            grazing_reflection,
        })
    }
}

impl CueFinish {
    fn material(self, stock: &StandardMaterial) -> CueMaterial {
        // Keep shared hardware untouched. The single satin interface replaces
        // the separate lacquer lobe, which has its own grazing Fresnel term.
        let mut base = stock.clone();
        base.clearcoat = 0.;
        if base.metallic == 0. {
            base.reflectance = base.reflectance.min(0.34);
        }
        // A subtle directional sheen on maple lets every normal-mapped piece
        // use the pipeline warmed by the brushed hardware on all cues.
        if base.normal_map_texture.is_some() {
            base.anisotropy_strength = base.anisotropy_strength.max(0.12);
        }
        CueMaterial {
            base,
            extension: self,
        }
    }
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

impl Section {
    // The ash and the inlaid butt share a finish. Only the taper between
    // the brass ferrule and the splice can flex, both here and in clearance.
    fn is_snooker_shaft(self, kind: CueKind) -> bool {
        kind == CueKind::Snooker
            && self.start == snooker::FERRULE_END
            && self.end == snooker::BUTT_START
    }

    fn mesh(self, kind: CueKind, artwork: Option<TextureSpan>) -> Mesh {
        const SIDES: u32 = 48;
        let segments = if self.is_snooker_shaft(kind) {
            bending::RINGS
        } else {
            1
        };
        let mut mesh = ConicalFrustum {
            radius_top: self.radius,
            radius_bottom: self.bottom,
            height: self.end - self.start,
        }
        .mesh()
        .resolution(SIDES)
        .segments(segments)
        .build();
        if self.finish == Finish::Chalk {
            // All six rings and the small disc closing the apex share one
            // projection. Frustum cap UVs would repeat the entire texture.
            let diameter = kind.tip_mm() * 0.001;
            let uvs: Vec<_> = crown_vertices(&mesh)
                .iter()
                .map(|&[x, _, z]| [0.5 + x / diameter, 0.5 - z / diameter])
                .collect();
            mesh.insert_attribute(Mesh::ATTRIBUTE_UV_0, uvs);
            // Include the vertex-colour pipeline in the initial GPU warmup.
            mesh.insert_attribute(Mesh::ATTRIBUTE_COLOR, vec![[1.0; 4]; mesh.count_vertices()]);
        } else if (self.finish == Finish::Graphite || artwork.is_some())
            && let Some(VertexAttributeValues::Float32x2(uvs)) =
                mesh.attribute_mut(Mesh::ATTRIBUTE_UV_0)
        {
            // Remap every side ring, leaving the two cap projections alone.
            let side_vertices = ((segments + 1) * (SIDES + 1)) as usize;
            for [_, v] in &mut uvs[..side_vertices] {
                let depth = self.end - *v * (self.end - self.start);
                *v = artwork.map_or_else(|| 1. - depth / 0.29, |span| span.v(depth));
            }
        }
        mesh.with_generated_tangents().expect("cue tangents")
    }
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
            section(0.0062, tip, Finish::Ivory);
            section(0.014, 0.00535, Finish::Ebony);
            section(0.30, 0.00655, Finish::Graphite);
            section(0.84, 0.0109, Finish::Graphite);
            section(0.8435, 0.01095, Finish::Chrome);
            section(0.8465, 0.01100, Finish::Brass);
            section(0.850, 0.01104, Finish::Chrome);
            section(1.058, 0.01260, Finish::Inlay);
            section(1.063, 0.01265, Finish::Chrome);
            section(1.356, 0.01450, Finish::Grip);
            section(1.361, 0.01453, Finish::Chrome);
            section(1.431, 0.01488, Finish::Inlay);
            section(1.435, 0.01490, Finish::Brass);
            section(1.439, 0.01490, Finish::Inlay);
            section(1.448, 0.0143, Finish::Wrap);
        }
        CueKind::Snooker => {
            section(snooker::FERRULE_END, tip + 0.00008, Finish::Brass);
            // A change of taper, not a joint. The wood shares one finish and
            // one UV interval from the ferrule to the heel.
            section(snooker::BUTT_START, 0.01121, Finish::Inlay);
            section(1.444, 0.01460, Finish::Inlay);
            section(1.4475, 0.01462, Finish::Brass);
            section(snooker::BUTT_END, 0.0147, Finish::Inlay);
            section(1.473, 0.014, Finish::Wrap);
        }
        CueKind::American => {
            section(0.023, tip, Finish::Ivory);
            section(0.29, 0.0067, Finish::Maple);
            section(0.745, 0.0104, Finish::Maple);
            section(0.766, 0.0108, Finish::Chrome);
            section(1.020, 0.0128, Finish::Inlay);
            section(1.320, 0.0146, Finish::Grip);
            section(1.414, 0.01522, Finish::Inlay);
            section(1.428, 0.0153, Finish::Ivory);
            section(1.445, 0.0148, Finish::Wrap);
        }
        CueKind::Jump => {
            // Short two-piece jump cue, light maple shaft and brass joint.
            section(0.014, tip, Finish::Ivory);
            section(0.018, tip, Finish::Ebony);
            section(0.021, tip, Finish::Brass);
            section(0.34, 0.0082, Finish::Maple);
            section(0.69, 0.0112, Finish::Maple);
            section(0.700, 0.0114, Finish::Brass);
            section(0.706, 0.01148, Finish::Chrome);
            section(0.842, 0.01265, Finish::Inlay);
            section(0.846, 0.01268, Finish::Brass);
            section(0.988, 0.01370, Finish::Grip);
            section(0.992, 0.01373, Finish::Brass);
            section(1.036, 0.014, Finish::Inlay);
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
            section(1.002, 0.0131, Finish::Inlay);
            section(1.008, 0.0132, Finish::Copper);
            section(1.365, 0.0149, Finish::Grip);
            section(1.371, 0.015, Finish::Copper);
            section(1.451, 0.0153, Finish::Inlay);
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

fn cue_texture(pattern: &styles::Pattern, span: TextureSpan) -> Image {
    let (mut w, mut h) = (pattern.width, pattern.height);
    debug_assert!(w.is_power_of_two() && h.is_power_of_two());
    let mut pixels = Vec::with_capacity(w * h * 6);
    for y in 0..h {
        let z = span.z_mm((y as f32 + 0.5) / h as f32);
        for x in 0..w {
            let u = (x as f32 + 0.5) / w as f32;
            pixels.extend((pattern.color)(u, z));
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
    // Include all mips so the grain and fine veneers stay stable when zooming out.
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

/// A single cylindrical map can span several tapers or resume past a grip.
/// Derive its extent from the lathe so a change in length cannot restart a pattern.
#[derive(Clone, Copy)]
struct TextureSpan {
    start: f32,
    end: f32,
    gap_start: f32,
    gap_length: f32,
}

impl TextureSpan {
    fn for_finish(sections: &[Section], finish: Finish) -> Self {
        let mut matching = sections.iter().filter(|s| s.finish == finish);
        let first = matching.next().expect("finish on this cue");
        let end = matching.next_back().unwrap_or(first).end;
        // Pack the forearm and sleeve together. Preserve 4 mm of bleed on
        // each side for filtering, without wasting half the map under a grip.
        let (gap_start, gap_length) = sections
            .iter()
            .find(|s| s.finish == Finish::Grip && s.start > first.start && s.end < end)
            .map_or((end, 0.), |s| {
                (s.start + 0.004, (s.end - s.start - 0.008).max(0.))
            });
        Self {
            start: first.start,
            end,
            gap_start,
            gap_length,
        }
    }

    fn v(self, depth: f32) -> f32 {
        let skip = (depth - self.gap_start).clamp(0., self.gap_length);
        1. - (depth - self.start - skip) / (self.end - self.start - self.gap_length)
    }

    fn z_mm(self, v: f32) -> f32 {
        let mut z = (1. - v) * (self.end - self.start - self.gap_length);
        if z > self.gap_start - self.start {
            z += self.gap_length;
        }
        z * 1000.
    }
}

struct Artwork {
    material: Handle<StandardMaterial>,
    span: TextureSpan,
    pattern: styles::Pattern,
}

impl Artwork {
    fn bake(
        kind: CueKind,
        finish: Finish,
        profile: &[Section],
        base: &Handle<StandardMaterial>,
        materials: &mut Assets<StandardMaterial>,
        images: &mut Assets<Image>,
    ) -> Self {
        let pattern = styles::pattern(kind, finish);
        let span = TextureSpan::for_finish(profile, finish);
        let mut coat = materials.get(base).expect("cue finish").clone();
        if kind == CueKind::Snooker {
            // Retain the ash satin finish and ORM across the whole shaft.
            // Maple relief would run through the ebony veneers and inlaid badge.
            coat.normal_map_texture = None;
        }
        coat.base_color = Color::WHITE;
        coat.base_color_texture = Some(images.add(cue_texture(&pattern, span)));
        Self {
            material: materials.add(coat),
            span,
            pattern,
        }
    }

    // The ball shader reads one linear colour per taper. Only average the
    // part of the artwork on this section, staggering rows past repeating inlays.
    fn reflection(&self, start: f32, end: f32) -> Vec3 {
        let mut sum = Vec3::ZERO;
        for j in 0..32 {
            let z = (start.lerp(end, (j as f32 + 0.5) / 32.) - self.span.start) * 1000.;
            for i in 0..32 {
                let u = (i as f32 + (j % 4) as f32 * 0.25 + 0.125) / 32.;
                let [r, g, b, _] = (self.pattern.color)(u, z);
                sum += Color::srgb_u8(r, g, b).to_linear().to_vec3();
            }
        }
        sum / (32. * 32.)
    }
}

pub fn spawn(
    commands: &mut Commands,
    parent: Entity,
    palette: &Palette,
    meshes: &mut Assets<Mesh>,
    materials: &mut Assets<StandardMaterial>,
    cue_materials: &mut Assets<CueMaterial>,
    images: &mut Assets<Image>,
) {
    let ebony = materials.add(StandardMaterial {
        base_color: Color::srgb_u8(26, 19, 16),
        perceptual_roughness: 0.25,
        ..default()
    });
    let copper = materials.add(StandardMaterial {
        base_color: Color::srgb_u8(225, 117, 60),
        metallic: 0.86,
        perceptual_roughness: 0.29,
        ..default()
    });
    let mut finishes = HashMap::new();
    for kind in CueKind::PLAYABLE {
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
        let profile = sections(kind);
        let mut artwork = HashMap::new();
        for &section in &profile {
            let Section {
                start: position,
                end,
                radius,
                bottom,
                finish,
            } = section;
            let base = match finish {
                Finish::Copper => &copper,
                Finish::Brass => &palette.brass,
                Finish::Chalk => &palette.chalk,
                Finish::Chrome => &palette.chrome,
                Finish::Graphite => &palette.graphite,
                Finish::Ivory => &palette.ivory,
                Finish::Leather => &palette.leather,
                Finish::Maple => &palette.maple,
                Finish::Grip | Finish::Wrap => &palette.wrap,
                Finish::Inlay if kind == CueKind::Break => &palette.graphite,
                Finish::Inlay if kind == CueKind::Snooker => &palette.maple,
                Finish::Inlay | Finish::Ebony => &ebony,
            };
            let art = matches!(finish, Finish::Inlay | Finish::Grip | Finish::Maple).then(|| {
                &*artwork.entry(finish).or_insert_with(|| {
                    Artwork::bake(kind, finish, &profile, base, materials, images)
                })
            });
            let material = art.map_or(base, |a| &a.material);
            let coat = materials.get(material).expect("cue finish");
            let tint = match (art, finish) {
                (Some(art), _) => art.reflection(position, end),
                (_, Finish::Graphite) => Color::srgb_u8(41, 45, 48).to_linear().to_vec3(),
                (_, Finish::Chalk) => Color::srgb_u8(49, 100, 126).to_linear().to_vec3(),
                _ => coat.base_color.to_linear().to_vec3(),
            };
            pieces.push([
                [position, end, radius, bottom],
                tint.extend(coat.metallic).to_array(),
            ]);
            let piece = section.mesh(kind, art.map(|a| a.span));
            let flexible = section
                .is_snooker_shaft(kind)
                .then(|| bending::AshMesh::new(&piece));
            let mesh = meshes.add(piece);
            if finish == Finish::Chalk {
                crown.push(mesh.clone());
            }
            let mut entity = commands.spawn((
                ChildOf(cue),
                Span {
                    start: position,
                    length: end - position,
                    snooker_head: kind == CueKind::Snooker && end <= snooker::FERRULE_END,
                },
                Mesh3d(mesh),
                Transform::from_xyz(0., -(position + end) * 0.5, 0.),
            ));
            if let Some(extension) = finish.satin(kind) {
                // Artwork has its own base handle. Plain sections, including
                // brass shared with the rails, reuse one cue-only copy.
                let satin = finishes
                    .entry(material.id())
                    .or_insert_with(|| cue_materials.add(extension.material(coat)));
                entity.insert(MeshMaterial3d(satin.clone()));
            } else {
                entity.insert(MeshMaterial3d(material.clone()));
            }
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
    snooker_head: bool,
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
        } else if span.snooker_head {
            // The local Z axis points left. Move all six chalk rings, the
            // leather and the rigid ferrule by the same amount as the ash.
            pose.translation.z = -bend.side_m;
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
        } else if let Some(impact) = self.controls.live_impact(&self.session, &self.replay) {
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
            .is_some_and(|(cue, until)| now < until && cue == self.current().0)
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
    fn all_cues_keep_tip_materials_and_use_satin_on_the_full_body() {
        for kind in CueKind::ALL {
            for section in sections(kind) {
                let finish = section.finish;
                let satin = finish.satin(kind);
                if matches!(finish, Finish::Chalk | Finish::Leather) {
                    assert!(satin.is_none());
                    continue;
                }
                let satin = satin.unwrap();
                assert!((0.0..1.0).contains(&satin.roughness_floor));
                if matches!(finish, Finish::Chrome | Finish::Brass | Finish::Copper) {
                    assert!((0.5..1.0).contains(&satin.grazing_reflection));
                } else {
                    assert!((0.0..=0.4).contains(&satin.grazing_reflection));
                }
            }
        }
    }

    #[test]
    fn satin_preserves_pigment_maps_and_shares_the_brushed_hardware_pipeline() {
        use bevy::pbr::StandardMaterialKey;

        let maple = StandardMaterial {
            base_color: Color::srgb_u8(213, 166, 110),
            base_color_texture: Some(default()),
            normal_map_texture: Some(default()),
            metallic_roughness_texture: Some(default()),
            occlusion_texture: Some(default()),
            clearcoat: 0.24,
            ..default()
        };
        let wood = Finish::Maple
            .satin(CueKind::American)
            .unwrap()
            .material(&maple)
            .base;
        assert_eq!(wood.base_color, maple.base_color);
        assert_eq!(wood.base_color_texture, maple.base_color_texture);
        assert_eq!(wood.normal_map_texture, maple.normal_map_texture);
        assert_eq!(
            wood.metallic_roughness_texture,
            maple.metallic_roughness_texture
        );
        assert_eq!(wood.occlusion_texture, maple.occlusion_texture);
        assert_eq!(wood.clearcoat, 0.);
        assert_eq!(maple.clearcoat, 0.24);
        let brass = StandardMaterial {
            metallic: 1.,
            normal_map_texture: Some(default()),
            anisotropy_strength: 0.38,
            ..default()
        };
        let ring = Finish::Brass
            .satin(CueKind::Chinese)
            .unwrap()
            .material(&brass)
            .base;
        assert_eq!(ring.metallic, brass.metallic);
        assert_eq!(ring.anisotropy_strength, brass.anisotropy_strength);
        assert!(StandardMaterialKey::from(&wood) == StandardMaterialKey::from(&ring));
    }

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
        use crate::table_light::{BENT_SHAFT_SECTIONS, MAX_SECTIONS};

        for kind in CueKind::ALL {
            let profile = sections(kind);
            let flexible = profile.iter().filter(|s| s.is_snooker_shaft(kind)).count();
            assert_eq!(flexible, usize::from(kind == CueKind::Snooker));
            let count = profile.len() + flexible * (BENT_SHAFT_SECTIONS - 1);
            assert!(
                count <= MAX_SECTIONS,
                "{kind:?} needs {count} light sections"
            );
            for s in profile {
                assert!(s.end > s.start);
                assert!(s.radius.max(s.bottom) <= 0.016);
            }
        }
    }

    #[test]
    fn snooker_has_one_continuous_wood_finish_from_ferrule_to_heel() {
        let profile = sections(CueKind::Snooker);
        let wood = TextureSpan::for_finish(&profile, Finish::Inlay);
        assert_eq!(wood.start, 0.013);
        assert_eq!(wood.end, 1.459);
        assert_eq!(wood.v(wood.start), 1.);
        assert_eq!(wood.v(wood.end), 0.);
        for s in &profile {
            if s.start < 1.44 && s.end > wood.start {
                assert_eq!(s.finish, Finish::Inlay, "break at {} m", s.start);
            }
        }
        assert_eq!(profile.last().unwrap().end, 1.473);
    }

    #[test]
    fn artwork_wraps_around_every_taper_and_grip() {
        for kind in CueKind::ALL {
            let profile = sections(kind);
            for s in &profile {
                if !matches!(s.finish, Finish::Inlay | Finish::Maple | Finish::Grip) {
                    continue;
                }
                let span = TextureSpan::for_finish(&profile, s.finish);
                let pattern = styles::pattern(kind, s.finish);
                assert!(pattern.width.is_power_of_two() && pattern.height.is_power_of_two());
                assert!(1. >= span.v(s.start) && span.v(s.start) > span.v(s.end));
                assert!(span.v(s.end) >= 0.);
                for i in 0..=200 {
                    let depth = s.start.lerp(s.end, i as f32 / 200.);
                    let z = (depth - span.start) * 1000.;
                    assert!((span.z_mm(span.v(depth)) - z).abs() < 0.001);
                    let a = (pattern.color)(0., z);
                    let b = (pattern.color)(1., z);
                    assert!(
                        a.iter().zip(b).all(|(l, r)| l.abs_diff(r) <= 1),
                        "{kind:?} {:?} seam at {z} mm, {a:?} vs {b:?}",
                        s.finish
                    );
                    assert_eq!(a[3], 255);
                }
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
