//! TV colours and an original signed-distance numeral atlas. One R8 texture
//! serves all 15 balls, including two-digit inlays and the 6/9 baselines.
use bevy::{
    asset::RenderAssetUsages,
    image::{ImageSampler, ImageSamplerDescriptor},
    prelude::*,
    render::render_resource::{Extent3d, TextureDimension, TextureFormat},
};
use billiards_domain::BallRole;

pub const COLORS: [[u8; 3]; 8] = [
    [255, 191, 5],
    [14, 58, 185],
    [214, 13, 23],
    [246, 97, 151],
    [249, 91, 9],
    [0, 103, 61],
    [152, 69, 24],
    [17, 16, 18],
];

pub fn color(number: usize) -> Color {
    if number == 0 {
        return Color::WHITE;
    }
    let [r, g, b] = COLORS[(number - 1) % 8];
    Color::srgb_u8(r, g, b)
}

pub fn number(role: BallRole, id: &str, ordinal: usize) -> usize {
    if role == BallRole::Cue {
        return 0;
    }
    id.parse::<usize>()
        .ok()
        .filter(|n| (1..=15).contains(n))
        .unwrap_or(ordinal % 15 + 1)
}

// Coordinates are in the tangent plane of an ivory medallion, Y pointing up.
fn digit(p: Vec2, n: usize) -> f32 {
    let line = |x, y, u, v, width| {
        let a = p - Vec2::new(x, y);
        let b = Vec2::new(u - x, v - y);
        (a - b * (a.dot(b) / b.length_squared()).clamp(0., 1.)).length() - width
    };
    let ring = |x, y, rx: f32, ry: f32, width| {
        (((p - Vec2::new(x, y)) / Vec2::new(rx, ry)).length() - 1.).abs() * rx.min(ry) - width
    };
    let six = || {
        let bowl = ring(0., -0.28, 0.35, 0.33, 0.105);
        let hook = ring(0.02, 0., 0.37, 0.61, 0.102)
            .max((-p.y).min(p.x + 0.12))
            .max(p.x - 0.19);
        bowl.min(hook)
    };
    match n {
        0 => ring(0., 0., 0.34, 0.59, 0.13),
        1 => line(0.04, -0.6, 0.04, 0.59, 0.125)
            .min(line(-0.23, 0.42, 0.06, 0.62, 0.086))
            .min(line(-0.23, -0.62, 0.26, -0.62, 0.084)),
        2 => ring(-0.01, 0.32, 0.335, 0.29, 0.11)
            .max(0.28 - p.y)
            .min(line(0.32, 0.3, 0.23, 0.09, 0.108))
            .min(line(0.23, 0.09, -0.34, -0.57, 0.11))
            .min(line(-0.34, -0.6, 0.35, -0.6, 0.11)),
        3 => ring(-0.025, 0.325, 0.335, 0.28, 0.108)
            .max((-p.x - 0.04).min(0.32 - p.y))
            .min(ring(-0.025, -0.28, 0.35, 0.325, 0.11).max((-p.x - 0.04).min(p.y + 0.29))),
        4 => line(0.17, -0.61, 0.17, 0.61, 0.114)
            .min(line(0.14, 0.61, -0.4, -0.18, 0.087))
            .min(line(-0.4, -0.18, 0.37, -0.18, 0.091)),
        5 => line(-0.28, 0.6, 0.3, 0.6, 0.1)
            .min(line(-0.28, 0.6, -0.32, 0.04, 0.1))
            .min(ring(0., -0.22, 0.35, 0.38, 0.11).max((-p.x - 0.17).min(p.y + 0.33))),
        6 => six(),
        7 => line(-0.34, 0.6, 0.34, 0.6, 0.11).min(line(0.33, 0.56, -0.17, -0.61, 0.118)),
        8 => ring(0., 0.316, 0.31, 0.29, 0.11).min(ring(0., -0.29, 0.35, 0.32, 0.113)),
        9 => digit(-p, 6),
        _ => unreachable!(),
    }
}

fn inscription(p: Vec2, number: usize) -> f32 {
    if number >= 10 {
        let point = |x| Vec2::new((p.x - x) / 0.71, p.y / 0.87);
        digit(point(-0.33), 1).min(digit(point(0.24), number - 10)) * 0.75
    } else if number == 6 || number == 9 {
        let baseline = (p.x.abs() - 0.225).max((p.y + 0.716).abs() - 0.042);
        digit((p - Vec2::Y * 0.08) / 0.90, number).min(baseline)
    } else {
        digit(p, number)
    }
}

const TILE: u32 = 96;

pub fn numbers() -> Image {
    let width = 4 * TILE;
    let mut data = vec![255; (width * width) as usize];
    for n in 1..=15 {
        for y in 0..TILE {
            for x in 0..TILE {
                let p = (Vec2::new(x as f32, y as f32) + Vec2::splat(0.5)) * (2. / TILE as f32)
                    - Vec2::ONE;
                let dist = inscription(p, n as usize);
                let index = (n / 4 * TILE + y) * width + n % 4 * TILE + x;
                data[index as usize] = (127.5 + dist * 510.).round() as u8;
            }
        }
    }
    let mut image = Image::new(
        Extent3d {
            width,
            height: width,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        data,
        TextureFormat::R8Unorm,
        RenderAssetUsages::RENDER_WORLD,
    );
    image.sampler = ImageSampler::Descriptor(ImageSamplerDescriptor::linear());
    image
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tv_numbers_have_distinct_inlays_and_matching_stripes() {
        let atlas = numbers().data.unwrap();
        let mut glyphs = std::collections::HashSet::new();
        let tile = TILE as usize;
        for n in 1..=15 {
            assert_eq!(number(BallRole::Object, &n.to_string(), 0), n);
            if n > 8 {
                assert_eq!(color(n), color(n - 8));
            }
            let mut bits = Vec::new();
            for y in 0..tile {
                let start = (n / 4 * tile + y) * 4 * tile + n % 4 * tile;
                bits.extend(atlas[start..start + tile].iter().map(|v| *v < 128));
            }
            assert!(bits.iter().filter(|v| **v).count() > tile * tile / 15);
            assert!(glyphs.insert(bits));
        }
    }
}
