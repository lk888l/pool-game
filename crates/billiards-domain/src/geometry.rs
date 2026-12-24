use crate::{PocketId, Point, RailId, TableSpec};
use std::f32::consts::{FRAC_1_SQRT_2, FRAC_PI_2, FRAC_PI_4, SQRT_2};

// Plan dimensions from the straight cushion nose, measured towards the timber.
pub const END_RAIL_RUN: f32 = 0.140;
pub const SIDE_RAIL_RUN: f32 = 0.135;

/// Model the Q8 at 38 mm above the cloth for a 57.15 mm ball.
/// Keep that proportion when a table uses a different ball size.
pub fn rail_height(ball_radius: f32) -> f32 {
    ball_radius * (38.0 / 28.575)
}

// (Inset, height above slate) from the pocket binding to the flat deck.
// Turn away from the collision line within a few millimetres on both sides
// of the ball's equator. Finish the bevel with a separate, tight roundover.
// Two coplanar rows keep its smoothed normals off the flat deck.
pub fn nose_rows(radius: f32) -> [(f32, f32); 9] {
    // Fit the upper roll between the tangent and the crown without
    // moving the tangent or stretching the raked face below the ball.
    let crown = rail_height(radius);
    let above = |t: f32| radius + (crown - radius) * t;
    [
        (0.0054, radius - 0.010),
        (0.00045, radius - 0.002),
        (0.0, radius),
        (0.00022, above(0.265)),
        (0.00036, above(0.425)),
        (0.00085, above(0.70)),
        (0.0022, above(0.925)),
        (0.0043, crown),
        (0.0080, crown),
    ]
}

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
    /// The first and last vertices supported by the slate.
    pub shelf_indices: [usize; 2],
    /// Implicitly closed CCW polygon, including the cushion backing.
    pub outline: Vec<Point>,
    /// Outer edge where the wooden rail meets the rubber, ordered like the face.
    pub backing: [Point; 2],
}

#[derive(Clone, Debug, PartialEq)]
pub struct Pocket {
    pub id: PocketId,
    /// Narrowest chord of the rubber. The slate ends sooner at a side pocket.
    pub mouth: [Point; 2],
    pub shelf_edge: ShelfEdge,
    /// Unit direction from the playing area into the pocket.
    pub outward: Point,
    /// Back of the jaws, in the same order as the narrowest chord.
    pub capture: [Point; 2],
}

/// Segment of a circle cut in the slate between the two rubber facings.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ShelfEdge {
    pub ends: [Point; 2],
    pub half_width: f32,
    pub sag: f32,
}

impl ShelfEdge {
    fn new(ends: [Point; 2], side: bool) -> Self {
        let half_width = (ends[0] - ends[1]).length() * 0.5;
        Self {
            ends,
            half_width,
            sag: half_width * if side { 0.57 } else { 0.36 },
        }
    }

    pub fn radius(self) -> f32 {
        (self.half_width * self.half_width + self.sag * self.sag) / (2. * self.sag)
    }

    pub fn inset(self, across: f32) -> f32 {
        let radius = self.radius();
        (self.sag + (radius * radius - across * across).max(0.).sqrt() - radius).max(0.)
    }
}

impl Pocket {
    /// Curved edge of the slate, from one jaw to the other. A ball loses
    /// support here, ahead of the narrowest part of the rubber.
    pub fn shelf(&self, t: f32) -> Point {
        let [a, b] = self.shelf_edge.ends;
        let inset = self
            .shelf_edge
            .inset((2. * t - 1.) * self.shelf_edge.half_width);
        a + (b - a) * t - self.outward * inset
    }
}

/// One micrometre of tolerance for positions serialized in metres.
pub(crate) const PLACEMENT_TOLERANCE: f32 = 1e-6;

impl TableGeometry {
    pub fn over_cushion(&self, at: Point) -> bool {
        self.rails.iter().any(|rail| contains(&rail.outline, at))
    }

    /// True where the slate supports the vertical projection of a centre.
    pub fn on_slate(&self, at: Point) -> bool {
        contains(&self.bed_outline, at)
    }

    /// The same bed cutouts and cushion faces constrain initial and in-game placement.
    pub fn supports_ball(&self, center: Point, radius: f32) -> bool {
        self.clears_cushions(center, radius) && contains(&self.bed_outline, center)
    }

    /// The space between the curved rubber faces continues beyond the slate.
    /// A ball there can strike the opposite facing before it falls below it.
    pub fn clears_cushions(&self, center: Point, radius: f32) -> bool {
        center.x.is_finite()
            && center.z.is_finite()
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
    lip: Point,
    throat: Point,
}

impl TableSpec {
    // Fit the plan silhouettes in ball diameters. Corners have a long, nearly
    // parallel channel. The side jaws continue to converge above the slate cut.
    fn jaw_radii(&self) -> (f32, f32) {
        (self.ball_radius_m * 2.65, self.ball_radius_m * 1.80)
    }

    /// Distances along the rail from the nominal corner/side opening to the straight nose.
    pub(crate) fn nose_offsets(&self) -> (f32, f32) {
        let (corner_radius, side_radius) = self.jaw_radii();
        // Project the end of the 45° corner fillet onto the diagonal mouth chord.
        let corner = self.corner_mouth_m * FRAC_1_SQRT_2 + corner_radius * (SQRT_2 - 1.0);
        let side = self.side_mouth_m / 2.0 + side_radius;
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
                shelf_indices: [start.lip, end.lip]
                    .map(|lip| face.iter().position(|&p| p == lip).expect("shelf on jaw")),
                face,
                outline,
                backing,
            });

            // Extend the cloth under the cushion, then cut an inward curve across
            // the next mouth. This leaves visible openings even at the side pockets.
            let under_cushion = *normal * (self.ball_radius_m * 1.25);
            bed_outline.extend([start.nose + under_cushion, end.nose + under_cushion]);
            let next = (i + 1) % 6;
            let pocket = Pocket {
                id: POCKET_NAMES[next].into(),
                mouth: [end.mouth, ends[next].0.mouth],
                shelf_edge: ShelfEdge::new([end.lip, ends[next].0.lip], next == 1 || next == 4),
                outward: OUTWARD[next],
                capture: [end.throat, ends[next].0.throat],
            };
            // Continue the slate a short way beneath each facing. Without
            // this return the cut runs diagonally out from under the rubber.
            let [left, right] = pocket.shelf_edge.ends;
            let chord = left - right;
            let allowance = chord * (0.65 * self.ball_radius_m / chord.length());
            let under_facing = pocket.outward * (0.10 * self.ball_radius_m);
            bed_outline.push(left + allowance + under_facing);
            bed_outline.extend((0..=24).map(|j| pocket.shelf(j as f32 / 24.)));
            bed_outline.push(right - allowance + under_facing);
            pockets.push(pocket);
        }
        // Pocket i sits between rails i - 1 and i.
        pockets.rotate_right(1);
        TableGeometry {
            rails,
            pockets,
            bed_outline,
        }
    }

    fn jaw(&self, pocket: usize, vertex: Point, into_rail: Point, normal: Point) -> Jaw {
        let (corner_radius, side_radius) = self.jaw_radii();
        let (corner, side) = self.nose_offsets();
        let is_side = pocket == 1 || pocket == 4;
        let (theta, offset, rx, rz) = if is_side {
            (FRAC_PI_2, side, side_radius, self.ball_radius_m * 2.45)
        } else {
            (FRAC_PI_4, corner, corner_radius, corner_radius)
        };
        let nose = vertex + into_rail * offset;
        let arc: Vec<_> = (0..=24)
            .map(|sample| {
                let angle = theta * sample as f32 / 24.0;
                nose - into_rail * (rx * angle.sin()) + normal * (rz * (1.0 - angle.cos()))
            })
            .collect();
        let mouth = arc[24];
        // The oval side nose is still turning when the slate ends. Only
        // the short section under the leather is parallel. On a corner the
        // circular nose ends at the slate, followed by a very slight relief.
        let lip = if is_side { arc[17] } else { mouth };
        let out = OUTWARD[pocket];
        let lateral = into_rail - out * into_rail.dot(out);
        let across = lateral * (1. / lateral.length());
        let depth = self.ball_radius_m * if is_side { 0.08 } else { 1.78 };
        let relief = if is_side {
            0.
        } else {
            1_f32.to_radians().tan()
        };
        let throat = mouth + (out + across * relief) * depth;
        Jaw {
            nose,
            arc,
            mouth,
            lip,
            throat,
        }
    }
}
