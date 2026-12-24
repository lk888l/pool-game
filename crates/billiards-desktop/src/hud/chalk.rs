//! The tip as seen through the shaft. The ring follows the actual contact
//! while the image only changes on wear, chalking, cue changes and replay.
use super::{Language, ink};
use crate::{
    chalk::{CONTACT_RADIUS, Face, SIZE, contact},
    cue::TipView,
};
use bevy::{
    asset::RenderAssetUsages,
    prelude::*,
    render::render_resource::{Extent3d, TextureDimension, TextureFormat},
    text::FontWeight,
    ui::Val2,
};
use billiards_domain::CueTipOffset;

const DIAMETER: f32 = 58.;

#[derive(Component)]
pub struct Crown;
#[derive(Component)]
pub struct ContactRing;
#[derive(Component)]
pub struct Amount;
#[derive(Component)]
pub struct Shortcut;

type AmountFilter = (With<Amount>, Without<Shortcut>);

pub(super) fn caption(p: &mut ChildSpawnerCommands, font: impl Fn(f32, FontWeight) -> TextFont) {
    p.spawn(Node {
        align_items: AlignItems::Center,
        column_gap: px(8),
        ..default()
    })
    .with_children(|p| {
        p.spawn((
            Amount,
            Text::default(),
            font(13., FontWeight::SEMIBOLD),
            TextColor::default(),
        ));
        p.spawn((
            Shortcut,
            Node {
                padding: UiRect::axes(px(5), px(1)),
                border_radius: BorderRadius::all(px(4)),
                border: UiRect::all(px(1)),
                ..default()
            },
            BorderColor::all(ink(107, 132, 144).with_alpha(0.65)),
            BackgroundColor::default(),
            Text::default(),
            font(12., FontWeight::MEDIUM),
            TextColor(ink(224, 234, 238)),
        ));
    });
}

pub(super) fn icon(p: &mut ChildSpawnerCommands, images: &mut Assets<Image>) {
    let handle = images.add(Image::new_fill(
        Extent3d {
            width: SIZE as u32,
            height: SIZE as u32,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        &[0, 0, 0, 255],
        TextureFormat::Rgba8UnormSrgb,
        RenderAssetUsages::default(),
    ));
    p.spawn((
        Crown,
        Node {
            width: px(DIAMETER),
            height: px(DIAMETER),
            flex_shrink: 0.,
            border_radius: BorderRadius::MAX,
            align_items: AlignItems::Center,
            justify_content: JustifyContent::Center,
            ..default()
        },
        ImageNode::new(handle),
        BoxShadow::new(ink(120, 83, 56), px(0), px(0), px(2), px(0)),
        children![(
            ContactRing,
            Node {
                position_type: PositionType::Absolute,
                width: px(DIAMETER * CONTACT_RADIUS),
                height: px(DIAMETER * CONTACT_RADIUS),
                border: UiRect::all(px(1.5)),
                border_radius: BorderRadius::MAX,
                ..default()
            },
            BorderColor::all(Color::WHITE),
            BoxShadow::new(Color::BLACK.with_alpha(0.75), px(0), px(0), px(1), px(2)),
        )],
    ));
}

fn paint(face: &Face, pixels: &mut [u8]) {
    let blue = Vec3::new(70., 166., 216.);
    let leather = Vec3::new(156., 85., 40.);
    let mut grain = 5283_u32;
    for ((p, fraction), pixel) in face.samples().zip(pixels.as_chunks_mut::<4>().0) {
        // Fixed grain and a shallow bevel keep the powder legible at HUD size.
        grain = grain.wrapping_mul(1664525).wrapping_add(1013904223);
        let shade = 1. - 0.08 * p.x + 0.11 * p.y - 0.38 * p.length_squared().powi(4);
        let rgb =
            leather.lerp(blue, fraction * fraction) * shade + ((grain >> 24) as f32 - 127.) * 0.20;
        pixel.copy_from_slice(&[rgb.x as u8, rgb.y as u8, rgb.z as u8, 255]);
    }
}

pub fn update_chalk(
    (view, lang, time): (TipView, Res<Language>, Res<Time<Real>>),
    mut images: ResMut<Assets<Image>>,
    icon: Single<&ImageNode, With<Crown>>,
    mut ring: Single<&mut UiTransform, With<ContactRing>>,
    amount: Single<(&mut Text, &mut TextColor), AmountFilter>,
    shortcut: Single<(&mut Node, &mut Text, &mut BackgroundColor), With<Shortcut>>,
    mut last: Local<Option<(Face, CueTipOffset)>>,
) {
    let (mut shortcut, mut text, mut bg) = shortcut.into_inner();
    let display = if view.can_chalk() {
        Display::Flex
    } else {
        Display::None
    };
    if shortcut.display != display {
        shortcut.display = display;
    }
    let (caption, tint) = if view.just_chalked(time.elapsed_secs_f64()) {
        (lang.text("已补满", "Chalked"), ink(29, 112, 82))
    } else {
        (
            lang.text("G  补粉", "G  Rechalk"),
            ink(40, 56, 65).with_alpha(0.8),
        )
    };
    bg.set_if_neq(BackgroundColor(tint));
    if text.0 != caption {
        text.0 = caption.to_owned();
    }
    let (_, face, tip) = view.current();
    if let Some((old, prev)) = last.as_ref()
        && face.unchanged(old)
    {
        if *prev == tip {
            return;
        }
    } else {
        let mut image = images.get_mut(&icon.image).expect("chalk HUD image");
        paint(face, image.data.as_mut().expect("CPU-writable chalk image"));
    }
    let point = contact(tip) * (DIAMETER * 0.5);
    ring.set_if_neq(UiTransform::from_translation(Val2::px(point.x, -point.y)));
    let level = face.coverage(tip);
    let (mut label, mut color) = amount.into_inner();
    let value = format!(
        "{} {:.0}%",
        lang.text("打点余粉", "Chalk here"),
        level * 100.
    );
    if label.0 != value {
        label.0 = value;
    }
    color.set_if_neq(TextColor(if level < 0.25 {
        ink(255, 137, 99)
    } else if level < 0.5 {
        ink(255, 201, 112)
    } else {
        ink(136, 211, 244)
    }));
    *last = Some((face.clone(), tip));
}
