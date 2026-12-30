//! Numbered-ball openings and practice layouts for the free-play table.
use billiards_domain::{BallRole, BallSpec, Point, PracticeSpec, Setup, TableSpec};
use fastrand::Rng;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Rack {
    ChineseEight,
    Nine,
    Six,
    Four,
    SnakeHorizontal,
    SnakeVertical,
}

impl Rack {
    pub const ALL: [Self; 6] = [
        Self::ChineseEight,
        Self::Nine,
        Self::Six,
        Self::Four,
        Self::SnakeHorizontal,
        Self::SnakeVertical,
    ];

    pub fn is_practice(self) -> bool {
        matches!(self, Self::SnakeHorizontal | Self::SnakeVertical)
    }

    /// Rows run left to right in the overview, with each row numbered top to
    /// bottom. Chinese eight shuffles the numbers on these spots at each break.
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
            Self::Six => &[&[1], &[2, 3], &[4, 9, 5]],
            Self::Four => &[&[1], &[2, 3], &[9]],
            Self::SnakeHorizontal => &[
                &[1],
                &[2],
                &[3],
                &[4],
                &[5],
                &[6],
                &[7],
                &[8],
                &[9],
                &[10],
                &[11],
                &[12],
                &[13],
                &[14],
                &[15],
            ],
            Self::SnakeVertical => &[&[1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15]],
        }
    }

    /// Only offer the menu when the practice supplies a full numbered set.
    fn opening(practice: &PracticeSpec) -> Option<Self> {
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

    /// Centre spacing shared by the ball arrangement and the template holes.
    pub fn pitch(table: &TableSpec) -> f32 {
        // Two micrometres keep the rounded coordinates clear of overlap,
        // but are small relative to ball compression during a break.
        2. * table.ball_radius_m + 0.000002
    }

    fn layout(self, base: &PracticeSpec, table: &TableSpec) -> PracticeSpec {
        let mut practice = base.clone();
        let foot = table.length_m * 0.25;
        let spacing = Self::pitch(table);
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
                let position = match self {
                    Self::SnakeHorizontal => Point::new((i as f32 - 7.) * table.length_m / 16., 0.),
                    Self::SnakeVertical => Point::new(0., (j as f32 - 7.) * table.width_m / 16.),
                    _ => Point::new(
                        round_m(foot + i as f32 * step),
                        round_m((j as f32 - middle) * spacing),
                    ),
                };
                practice.balls.push(BallSpec {
                    id: number.to_string(),
                    role: BallRole::Object,
                    position,
                });
            }
        }
        if self.is_practice() {
            // Pocket 0 is the upper-left corner (-X, -Z) in the overview.
            let [a, b] = table.geometry().pockets[0].mouth;
            let first = practice.balls[1].position;
            let line = (a + b) * 0.5 - first;
            practice.aim = line * (1. / line.length());
            practice.balls[0].position = first - practice.aim * (table.width_m * 0.25);
        }
        practice
    }
}

/// A custom practice can offer the rack menu without starting on a template.
#[derive(Clone, Copy)]
pub(super) struct RackState {
    pub selected: Option<Rack>,
    pub paper: Option<Rack>,
    pub removed: bool,
}

impl RackState {
    fn preset(rack: Rack) -> Self {
        Self {
            selected: Some(rack),
            paper: matches!(rack, Rack::ChineseEight | Rack::Nine | Rack::Six).then_some(rack),
            removed: false,
        }
    }
}

pub(super) struct RackBuilder {
    rng: Rng,
    back_rows: Vec<[u8; 5]>,
    next: usize,
}

impl RackBuilder {
    pub fn new(seed: u64) -> Self {
        Self {
            rng: Rng::with_seed(seed),
            back_rows: Vec::new(),
            next: 0,
        }
    }

    pub fn opening(&mut self, setup: &mut Setup) -> RackState {
        let selected = Rack::opening(&setup.practice);
        // Only replace the authored standard opening. Preserve custom drills,
        // including a full set scattered over the table.
        if let Some(rack) = selected
            && setup.practice == rack.layout(&setup.practice, &setup.table)
            && let Some(state) = self.arrange(rack, setup)
        {
            return state;
        }
        RackState {
            selected,
            paper: None,
            removed: false,
        }
    }

    pub fn arrange(&mut self, rack: Rack, setup: &mut Setup) -> Option<RackState> {
        let mut practice = rack.layout(&setup.practice, &setup.table);
        if rack == Rack::ChineseEight {
            let objects = &mut practice.balls[1..];
            for (ball, number) in objects.iter_mut().zip(chinese_numbers(&mut self.rng)) {
                ball.id = number.to_string();
            }
            for (ball, dx) in objects[10..].iter_mut().zip(self.back_row()) {
                ball.position.x = ((ball.position.x * 1e6).round() + f32::from(dx)) / 1e6;
            }
        }
        practice.validate(&setup.table).ok()?;
        if rack == Rack::ChineseEight {
            self.next += 1;
        }
        setup.practice = practice;
        Some(RackState::preset(rack))
    }

    // Additional depth in micrometres by slot, independent of the numbers.
    // Leave the largest gaps one spot in from either corner. Shuffle all
    // 32 × 6 × 32 combinations once per cycle, advancing only on success.
    fn back_row(&mut self) -> [u8; 5] {
        if self.next == self.back_rows.len() {
            let last = self.back_rows.last().copied();
            if self.back_rows.is_empty() {
                let wings = (0..=1).flat_map(|corner| (90..=105).map(move |near| [corner, near]));
                for [a, b] in wings.clone() {
                    for [e, d] in wings.clone() {
                        self.back_rows.extend((0..=5).map(|c| [a, b, c, d, e]));
                    }
                }
            }
            self.rng.shuffle(&mut self.back_rows);
            if Some(self.back_rows[0]) == last {
                let other = self.rng.usize(1..self.back_rows.len());
                self.back_rows.swap(0, other);
            }
            self.next = 0;
        }
        self.back_rows[self.next]
    }
}

/// Row-major slots, starting at the apex. Each row is as evenly split as
/// possible. No straight line of three neighbours belongs to just one suit.
fn chinese_numbers(rng: &mut Rng) -> [u8; 15] {
    let mut solids = [1, 2, 3, 4, 5, 6, 7];
    let mut stripes = [9, 10, 11, 12, 13, 14, 15];
    rng.shuffle(&mut solids);
    rng.shuffle(&mut stripes);
    let mut solids = solids.into_iter();
    let mut stripes = stripes.into_iter();
    let head = rng.bool();
    let left = rng.bool();
    // Opposite colours on the two edges of rows 2 and 3 prevent a run
    // from the apex. Opposite back corners leave three inner spots.
    #[rustfmt::skip]
    let mut groups = [
                     head,
                  left, !left,
              !left, false, left,
           true, true, false, false,
        true, !head, !head, head, false,
    ];
    loop {
        rng.shuffle(&mut groups[6..10]);
        rng.shuffle(&mut groups[11..14]);
        if rng.bool() {
            groups.swap(10, 14);
        }
        // Only the diagonals spanning rows 3–5 and the ends of the
        // back row can still contain three of one colour.
        if [
            [3, 6, 10],
            [3, 7, 12],
            [5, 8, 12],
            [5, 9, 14],
            [10, 11, 12],
            [12, 13, 14],
        ]
        .iter()
        .all(|&[a, b, c]| groups[a] != groups[b] || groups[b] != groups[c])
        {
            break;
        }
    }
    std::array::from_fn(|i| match i {
        4 => 8,
        _ if groups[i] => solids.next().unwrap(),
        _ => stripes.next().unwrap(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use billiards_domain::Catalog;
    use std::path::Path;

    fn free() -> Setup {
        Catalog::load(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/catalog.ron"))
            .unwrap()
            .setup(0)
            .unwrap()
    }

    #[test]
    fn only_the_eight_has_a_fixed_slot_and_both_suits_are_spread_out() {
        let mut seen = [0_u16; 15];
        let mut rng = Rng::with_seed(2026);
        for _ in 0..1024 {
            let numbers = chinese_numbers(&mut rng);
            assert_eq!(numbers[4], 8);
            let mut ordered = numbers;
            ordered.sort_unstable();
            assert_eq!(ordered, std::array::from_fn(|i| i as u8 + 1));
            for (slot, n) in seen.iter_mut().zip(numbers) {
                *slot |= 1 << n;
            }
            let suit = numbers.map(|n| n.cmp(&8));
            assert_ne!(suit[10], suit[14]);
            // Count row by row and independently walk all three lattice axes.
            for row in 0..5 {
                let start = row * (row + 1) / 2;
                let solids = numbers[start..=start + row]
                    .iter()
                    .filter(|&&n| n < 8)
                    .count();
                let stripes = numbers[start..=start + row]
                    .iter()
                    .filter(|&&n| n > 8)
                    .count();
                assert!(solids.abs_diff(stripes) <= 1);
                for col in 0..=row {
                    let i = start + col;
                    let check = |j: usize, k: usize| {
                        assert!(suit[i] != suit[j] || suit[i] != suit[k], "{numbers:?}");
                    };
                    if col + 2 <= row {
                        check(i + 1, i + 2);
                    }
                    if row < 3 {
                        check(i + row + 1, i + 2 * row + 3);
                        check(i + row + 2, i + 2 * row + 5);
                    }
                }
            }
        }
        for (i, mask) in seen.into_iter().enumerate() {
            assert_eq!(mask, if i == 4 { 1 << 8 } else { 0xfffe ^ (1 << 8) });
        }
    }

    #[test]
    fn each_cycle_uses_every_back_row_once() {
        let mut racks = RackBuilder::new(711);
        let mut last = None;
        for _ in 0..2 {
            let mut seen = std::collections::BTreeSet::new();
            for _ in 0..6144 {
                let gaps = racks.back_row();
                assert_ne!(Some(gaps), last);
                last = Some(gaps);
                assert!(seen.insert(gaps));
                racks.next += 1;
            }
        }
    }

    #[test]
    fn only_back_row_depths_vary_and_never_repeat_on_consecutive_racks() {
        let mut setup = free();
        let original = setup.practice.clone();
        let mut racks = RackBuilder::new(99);
        let mut last = None;
        for _ in 0..512 {
            let state = racks.arrange(Rack::ChineseEight, &mut setup).unwrap();
            assert_eq!(state.paper, Some(Rack::ChineseEight));
            let balls = &setup.practice.balls;
            assert_eq!(balls[5], original.balls[5]);
            for (ball, reference) in balls[..11].iter().zip(&original.balls) {
                assert_eq!(ball.position, reference.position);
            }
            let gaps: [i32; 5] = std::array::from_fn(|i| {
                let p = balls[11 + i].position;
                let q = original.balls[11 + i].position;
                assert_eq!(p.z, q.z);
                ((p.x - q.x) * 1e6).round() as i32
            });
            assert!(matches!(gaps, [0..=1, 90..=105, 0..=5, 90..=105, 0..=1]));
            assert_ne!(last, Some(gaps));
            last = Some(gaps);
        }
    }

    #[test]
    fn snake_spacing_scales_with_the_table_and_an_invalid_layout_is_not_committed() {
        let mut setup = free();
        let mut racks = RackBuilder::new(42);
        setup.table.length_m = 2.8;
        setup.table.width_m = 1.4;
        for (rack, first) in [
            (Rack::SnakeHorizontal, Point::new(-1.225, 0.)),
            (Rack::SnakeVertical, Point::new(0., -0.6125)),
        ] {
            racks.arrange(rack, &mut setup).unwrap();
            let practice = &setup.practice;
            assert!((practice.balls[1].position - first).length() < 1e-6);
            assert!(((practice.cue_ball().position - first).length() - 0.35).abs() < 1e-6);
        }
        // With less than a ball diameter per interval, only the long line fits.
        setup.table.width_m = 0.85;
        racks.arrange(Rack::SnakeHorizontal, &mut setup).unwrap();
        let before = setup.practice.clone();
        assert!(racks.arrange(Rack::SnakeVertical, &mut setup).is_none());
        assert_eq!(setup.practice, before);
    }

    #[test]
    fn a_custom_full_set_is_left_as_authored_until_reracked() {
        let mut setup = free();
        setup.practice.balls[1].position = Point::new(0.1, 0.25);
        let original = setup.practice.clone();
        let mut racks = RackBuilder::new(42);
        let state = racks.opening(&mut setup);
        assert!(state.selected.is_some());
        assert_eq!(state.paper, None);
        assert_eq!(setup.practice, original);
        assert_eq!(
            racks.arrange(Rack::Six, &mut setup).unwrap().paper,
            Some(Rack::Six)
        );
    }
}
