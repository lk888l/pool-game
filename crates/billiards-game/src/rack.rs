//! Numbered-ball openings for the free-play table. Rows run from head to foot.
use billiards_domain::{BallRole, BallSpec, Point, PracticeSpec, TableSpec};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Rack {
    ChineseEight,
    Nine,
    Six,
    Four,
}

impl Rack {
    pub const ALL: [Self; 4] = [Self::ChineseEight, Self::Nine, Self::Six, Self::Four];

    /// Also used for the miniature racks in the desktop menu.
    pub fn rows(self) -> &'static [&'static [u8]] {
        match self {
            Self::ChineseEight => &[
                &[1],
                &[10, 5],
                &[3, 8, 14],
                &[12, 6, 15, 2],
                &[7, 13, 4, 11, 9],
            ],
            Self::Nine => &[&[1], &[3, 7], &[5, 9, 4], &[8, 6], &[2]],
            Self::Six => &[&[1], &[2, 3], &[4, 6, 5]],
            Self::Four => &[&[1], &[2, 3], &[4]],
        }
    }

    /// Only offer the menu when the practice supplies a full numbered set.
    pub(super) fn opening(practice: &PracticeSpec) -> Option<Self> {
        let full_set = practice.balls.len() == 16
            && (1..=15).all(|n| {
                let id = n.to_string();
                practice
                    .balls
                    .iter()
                    .any(|b| b.role == BallRole::Object && b.id == id)
            });
        full_set.then_some(Self::ChineseEight)
    }

    pub(super) fn arrange(self, base: &PracticeSpec, table: &TableSpec) -> Option<PracticeSpec> {
        let mut practice = base.clone();
        let foot = table.length_m * 0.25;
        // Two micrometres keep the rounded coordinates clear of overlap,
        // but are small relative to ball compression during a break.
        let spacing = 2. * table.ball_radius_m + 0.000002;
        let step = spacing * 3.0_f32.sqrt() * 0.5;
        // Match the micrometre precision in free.ron. Sub-micron differences
        // can change the order of simultaneous contacts on a repeated break.
        let round_m = |x: f32| (x * 1_000_000.).round() / 1_000_000.;
        let mut cue = base.cue_ball().clone();
        cue.position = Point::new(-foot - 0.005, 0.);
        practice.aim = Point::new(1., 0.);
        practice.balls = vec![cue];
        for (i, row) in self.rows().iter().enumerate() {
            let middle = (row.len() - 1) as f32 * 0.5;
            for (j, number) in row.iter().enumerate() {
                practice.balls.push(BallSpec {
                    id: number.to_string(),
                    role: BallRole::Object,
                    position: Point::new(
                        round_m(foot + i as f32 * step),
                        round_m((j as f32 - middle) * spacing),
                    ),
                });
            }
        }
        practice.validate(table).ok()?;
        Some(practice)
    }
}
