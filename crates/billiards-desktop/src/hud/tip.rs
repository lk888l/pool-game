//! A cue-frame sight. The spots painted on the physical ball turn with the
//! ball, so they cannot serve as an indicator of the selected contact point.
use super::ink;
use crate::{controls::Controls, settings::Settings};
use bevy::{
    asset::RenderAssetUsages,
    prelude::*,
    render::render_resource::{Extent3d, TextureDimension, TextureFormat},
    ui::Val2,
};
use billiards_domain::CueTipOffset;
use billiards_game::{Session, SessionPhase};

#[derive(Component)]
pub struct Dial;
#[derive(Component)]
pub struct Marker;

// Bake the ivory body and the softbox reflection once. The reticle and
// marker are independent UI primitives so they stay sharp as the dial grows.
pub(super) fn ivory() -> Image {
    const D: u32 = 256;
    let mut pixels = Vec::with_capacity((D * D * 4) as usize);
    let light = Vec3::new(-0.32, -0.63, 0.71).normalize();
    for y in 0..D {
        for x in 0..D {
            let p = (Vec2::new(x as f32, y as f32) + 0.5) * (2. / D as f32) - 1.;
            let z = (1. - p.length_squared()).max(0.).sqrt();
            let normal = p.extend(z);
            let diffuse = (normal.dot(light) * 0.5 + 0.5).clamp(0., 1.);
            let reflection = p + Vec2::new(0.26, 0.64);
            let glow = (reflection * Vec2::new(3.8, 12.)).length_squared();
            let rgb = Vec3::new(60., 87., 92.)
                .lerp(Vec3::new(246., 245., 232.), 1. - (1. - diffuse).powf(1.8))
                + 38. * (-glow).exp()
                + 21. * (1. - z).powi(4)
                - 40. * (1. - z).powi(2);
            pixels.extend([rgb.x as u8, rgb.y as u8, rgb.z as u8, 255]);
        }
    }
    Image::new(
        Extent3d {
            width: D,
            height: D,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        pixels,
        TextureFormat::Rgba8UnormSrgb,
        RenderAssetUsages::RENDER_WORLD,
    )
}

pub(super) fn spawn(p: &mut ChildSpawnerCommands, ivory: Handle<Image>) {
    let absolute = Node {
        position_type: PositionType::Absolute,
        ..default()
    };
    p.spawn((
        Dial,
        Node {
            top: percent(100),
            margin: UiRect::top(px(14)),
            right: px(0),
            align_items: AlignItems::Center,
            justify_content: JustifyContent::Center,
            border_radius: BorderRadius::MAX,
            ..absolute.clone()
        },
        ImageNode::new(ivory),
        BoxShadow::new(Color::BLACK.with_alpha(0.48), px(0), px(3), px(1), px(9)),
    ))
    .with_children(|p| {
        let guide = ink(32, 62, 70);
        for (width, height) in [(percent(73), px(1)), (px(1), percent(73))] {
            p.spawn((
                Node {
                    width,
                    height,
                    ..absolute.clone()
                },
                BackgroundColor(guide.with_alpha(0.45)),
            ));
        }
        p.spawn((
            Node {
                width: percent(100. * CueTipOffset::MAX_RADIUS),
                height: percent(100. * CueTipOffset::MAX_RADIUS),
                border: UiRect::all(px(1.3)),
                border_radius: BorderRadius::MAX,
                ..absolute.clone()
            },
            BorderColor::all(guide.with_alpha(0.72)),
        ));
        p.spawn((
            Marker,
            Node {
                border: UiRect::all(px(1.5)),
                border_radius: BorderRadius::MAX,
                ..absolute
            },
            BorderColor::all(Color::WHITE),
            BackgroundColor(ink(212, 36, 45)),
            BoxShadow::new(guide.with_alpha(0.63), px(0), px(1), px(0), px(3)),
        ));
    });
}

pub fn update_tip(
    (controls, replay): (Res<Controls>, Res<crate::replay::Replay>),
    session: Res<Session>,
    settings: Res<Settings>,
    time: Res<Time<Real>>,
    mut amount: Local<f32>,
    dial: Single<&mut Node, (With<Dial>, Without<Marker>)>,
    marker: Single<(&mut Node, &mut UiTransform), With<Marker>>,
) {
    let visible = controls.engaged
        && replay.player.is_none()
        && controls.observer.is_none()
        && !controls.overview
        && !controls.holding_cue()
        && controls.placement.is_none()
        && settings.draft.is_none()
        && session.phase() == SessionPhase::Ready;
    let mut dial = dial.into_inner();
    if !visible {
        if dial.display != Display::None {
            dial.display = Display::None;
        }
        *amount = 0.;
        return;
    }
    let goal = if controls.adjusting_tip() { 1. } else { 0. };
    *amount = goal + (*amount - goal) * (-time.delta_secs() / 0.045).exp();
    if (goal - *amount).abs() < 0.001 {
        *amount = goal;
    }
    let size = 76. + *amount * 148.;
    if dial.width != px(size) || dial.display == Display::None {
        dial.display = Display::Flex;
        dial.width = px(size);
        dial.height = px(size);
    }
    let tip = controls.tip();
    let dot = 10. + *amount * 6.;
    let (mut marker, mut transform) = marker.into_inner();
    if marker.width != px(dot) {
        marker.width = px(dot);
        marker.height = px(dot);
    }
    // Layout coordinates are pixel-rounded. Move the dot after layout so
    // small Shift adjustments interpolate with the tip in the 3D view.
    transform.set_if_neq(UiTransform::from_translation(Val2::px(
        tip.side * size * 0.5,
        -tip.height * size * 0.5,
    )));
}
