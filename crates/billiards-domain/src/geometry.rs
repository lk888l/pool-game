use crate::{PocketId, Point, RailId, TableSpec};
use std::f32::consts::{FRAC_1_SQRT_2, FRAC_PI_2, FRAC_PI_4, SQRT_2};

#[derive(Clone, Debug, PartialEq)]
pub struct TableGeometry {
    pub rails: Vec<RailProfile>,
    pub pockets: Vec<Pocket>,
    /// Implicitly closed CCW polygon in X-Z coordinates, with six pocket cutouts.
    pub bed_outline: Vec<Point>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct RailProfile {
    pub id: RailId,
    /// Open collision polyline from throat to throat, following the cushion nose.
    pub face: Vec<Point>,
    /// Implicitly closed CCW polygon, including the cushion backing.
    pub outline: Vec<Point>,
    /// Outer edge where the wooden rail meets the rubber, ordered like the face.
    pub backing: [Point; 2],
}

#[derive(Clone, Debug, PartialEq)]
pub struct Pocket {
    pub id: PocketId,
    pub mouth: [Point; 2],
    /// Unit direction from the playing area into the pocket.
    pub outward: Point,
    /// Ordered like the mouth, one throat depth farther into the pocket.
    pub capture: [Point; 2],
}

/// One micrometre of tolerance for positions serialized in metres.
pub(crate) const PLACEMENT_TOLERANCE: f32 = 1e-6;

impl TableGeometry {
    /// The same bed cutouts and cushion faces constrain initial and in-game placement.
    pub fn supports_ball(&self, center: Point, radius: f32) -> bool {
        center.x.is_finite()
            && center.z.is_finite()
            && contains(&self.bed_outline, center)
            && self.rails.iter().all(|rail| {
                !contains(&rail.outline, center)
                    && rail.face.windows(2).all(|edge| {
                        segment_distance(center, edge[0], edge[1]) + PLACEMENT_TOLERANCE >= radius
                    })
            })
    }
}

fn segment_distance(point: Point, a: Point, b: Point) -> f32 {
    let edge = b - a;
    let t = ((point - a).dot(edge) / edge.dot(edge)).clamp(0.0, 1.0);
    (point - (a + edge * t)).length()
}

fn contains(polygon: &[Point], point: Point) -> bool {
    let mut inside = false;
    for (&a, &b) in polygon.iter().zip(polygon.iter().cycle().skip(1)) {
        if segment_distance(point, a, b) <= PLACEMENT_TOLERANCE {
            return true;
        }
        if (a.z > point.z) != (b.z > point.z) {
            let intersection_x = a.x + (point.z - a.z) * (b.x - a.x) / (b.z - a.z);
            if point.x < intersection_x {
                inside = !inside;
            }
        }
    }
    inside
}

const RAIL_NAMES: [&str; 6] = [
    "rail-south-west",
    "rail-south-east",
    "rail-east",
    "rail-north-east",
    "rail-north-west",
    "rail-west",
];
const POCKET_NAMES: [&str; 6] = [
    "pocket-south-west",
    "pocket-south-middle",
    "pocket-south-east",
    "pocket-north-east",
    "pocket-north-middle",
    "pocket-north-west",
];
const OUTWARD: [Point; 6] = [
    Point::new(-FRAC_1_SQRT_2, -FRAC_1_SQRT_2),
    Point::new(0.0, -1.0),
    Point::new(FRAC_1_SQRT_2, -FRAC_1_SQRT_2),
    Point::new(FRAC_1_SQRT_2, FRAC_1_SQRT_2),
    Point::new(0.0, 1.0),
    Point::new(-FRAC_1_SQRT_2, FRAC_1_SQRT_2),
];

struct Jaw {
    nose: Point,
    arc: Vec<Point>,
    mouth: Point,
    throat: Point,
}

impl TableSpec {
    fn jaw_radius(&self) -> f32 {
        self.ball_radius_m * 0.68
    }

    /// Distances along the rail from the nominal corner/side opening to the straight nose.
    pub(crate) fn nose_offsets(&self) -> (f32, f32) {
        let radius = self.jaw_radius();
        // Project the end of the 45° corner fillet onto the diagonal mouth chord.
        let corner = self.corner_mouth_m * FRAC_1_SQRT_2 + radius * (SQRT_2 - 1.0);
        let side = self.side_mouth_m / 2.0 + radius;
        (corner, side)
    }

    pub fn geometry(&self) -> TableGeometry {
        let (x, z) = (self.length_m / 2.0, self.width_m / 2.0);
        let corners = [
            Point::new(-x, -z),
            Point::new(0.0, -z),
            Point::new(x, -z),
            Point::new(x, z),
            Point::new(0.0, z),
            Point::new(-x, z),
        ];

        let ends: Vec<_> = (0..6)
            .map(|i| {
                let next = (i + 1) % 6;
                let edge = corners[next] - corners[i];
                let tangent = edge * (1.0 / edge.length());
                let normal = Point::new(tangent.z, -tangent.x);
                let a = self.jaw(i, corners[i], tangent, normal);
                let b = self.jaw(next, corners[next], tangent * -1.0, normal);
                (a, b, normal)
            })
            .collect();

        let mut rails = Vec::with_capacity(6);
        let mut pockets = Vec::with_capacity(6);
        let mut bed_outline = Vec::new();
        for (i, (start, end, normal)) in ends.iter().enumerate() {
            let mut face = vec![start.throat];
            face.extend(start.arc.iter().rev().copied());
            face.extend(end.arc.iter().copied());
            face.push(end.throat);

            let mut outline = face.clone();
            let width = self.ball_radius_m * 2.8;
            let backing = [start, end].map(|jaw| {
                let depth = (jaw.throat - jaw.nose).dot(*normal);
                jaw.throat + *normal * (width - depth)
            });
            outline.extend([backing[1], backing[0]]);
            outline.reverse();
            rails.push(RailProfile {
                id: RAIL_NAMES[i].into(),
                face,
                outline,
                backing,
            });

            let previous_end = &ends[(i + 5) % 6].1;
            pockets.push(Pocket {
                id: POCKET_NAMES[i].into(),
                mouth: [previous_end.mouth, start.mouth],
                outward: OUTWARD[i],
                capture: [previous_end.throat, start.throat],
            });

            // Extend the cloth under the cushion, then cut an inward curve across
            // the next mouth. This leaves visible openings even at the side pockets.
            let under_cushion = *normal * (self.ball_radius_m * 1.25);
            bed_outline.extend([start.nose + under_cushion, end.nose + under_cushion]);
            let next = (i + 1) % 6;
            let a = end.mouth;
            let b = ends[next].0.mouth;
            let control = (a + b) * 0.5 - OUTWARD[next] * ((b - a).length() * 0.36);
            for sample in 0..=8 {
                let t = sample as f32 / 8.0;
                let s = 1.0 - t;
                bed_outline.push(a * (s * s) + control * (2.0 * s * t) + b * (t * t));
            }
        }
        TableGeometry {
            rails,
            pockets,
            bed_outline,
        }
    }

    fn jaw(&self, pocket: usize, vertex: Point, into_rail: Point, normal: Point) -> Jaw {
        let radius = self.jaw_radius();
        let (corner, side) = self.nose_offsets();
        let (theta, offset) = if pocket == 1 || pocket == 4 {
            (FRAC_PI_2, side)
        } else {
            (FRAC_PI_4, corner)
        };
        let nose = vertex + into_rail * offset;
        let arc: Vec<_> = (0..=8)
            .map(|sample| {
                let angle = theta * sample as f32 / 8.0;
                nose - into_rail * (radius * angle.sin()) + normal * (radius * (1.0 - angle.cos()))
            })
            .collect();
        let mouth = arc[8];
        let throat = mouth + OUTWARD[pocket] * (self.ball_radius_m * 1.4);
        Jaw {
            nose,
            arc,
            mouth,
            throat,
        }
    }
}
