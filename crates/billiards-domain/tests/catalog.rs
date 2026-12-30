use billiards_domain::{BallFriction, BallRole, Catalog, Point};
use std::{
    fs,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};

fn assets() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets")
}

#[test]
fn free_play_starts_with_a_complete_set() {
    let catalog = Catalog::load(assets().join("catalog.ron")).unwrap();
    assert_eq!(catalog.practice_count(), 1);
    assert!(catalog.setup(1).is_none());
    let setup = catalog.setup(0).unwrap();
    assert_eq!(setup.practice.id, "free");
    let t = &setup.table;
    assert_eq!((t.length_m, t.width_m, t.height_m), (2.540, 1.270, 0.812));
    assert_eq!((t.ball_radius_m * 2.0, t.ball_mass_kg), (0.05715, 0.165));
    assert_eq!((t.corner_mouth_m, t.side_mouth_m), (0.084, 0.087));
    assert_eq!(setup.cloth.rail_restitution, 0.78);
    assert_eq!(setup.cloth.bed_restitution, 0.50);
    assert_eq!(setup.cloth.bed_friction, 0.20);
    assert_eq!(setup.cloth.rail_restitution_drop, 0.14);
    assert_eq!(setup.cloth.rail_friction, 0.30);
    assert_eq!(setup.cloth.rail_roll_loss_scale, 1.0);
    assert_eq!(setup.cloth.ball_friction, BallFriction::Alciatore);
    let practice = setup.practice;
    assert_eq!(practice.balls.len(), 16);
    assert_eq!(practice.cue_ball().id, "cue");
    for n in 1..=15 {
        assert!(
            practice
                .balls
                .iter()
                .any(|b| b.role == BallRole::Object && b.id == n.to_string())
        );
    }
    assert!((practice.aim.length() - 1.0).abs() < 1e-5);
}

#[test]
fn independent_resin_and_rubber_curves_round_trip_and_read_legacy_ranges() {
    let mut cloth = Catalog::load(assets().join("catalog.ron"))
        .unwrap()
        .setup(0)
        .unwrap()
        .cloth;
    assert_eq!(cloth.ball_impact_range(), [0.8, 9.]);
    assert_eq!(cloth.impact_loss_fraction(4.5), 1.);
    assert!(cloth.ball_loss_fraction(4.5) < 0.5);
    for range in [Some([0.5, 8.]), None] {
        cloth.ball_impact_range_mps = range;
        let stored = ron::to_string(&cloth).unwrap();
        let parsed: billiards_domain::ClothSpec = ron::from_str(&stored).unwrap();
        assert_eq!(parsed, cloth);
        assert_eq!(parsed.ball_impact_range(), range.unwrap_or([0.8, 4.5]));
    }
}

#[test]
fn rail_roll_loss_scale_accepts_only_the_supported_range() {
    let mut cloth = Catalog::load(assets().join("catalog.ron"))
        .unwrap()
        .setup(0)
        .unwrap()
        .cloth;
    for value in [0.1, 0.5, 2.0] {
        cloth.rail_roll_loss_scale = value;
        cloth.validate().unwrap();
    }
    for value in [0.09, 2.01, f32::NAN, f32::INFINITY] {
        cloth.rail_roll_loss_scale = value;
        assert!(cloth.validate().is_err(), "unexpectedly accepted {value}");
    }
}

fn cross(a: Point, b: Point) -> f32 {
    a.x * b.z - a.z * b.x
}

fn assert_simple_ccw(points: &[Point]) {
    let edges: Vec<_> = points
        .iter()
        .copied()
        .zip(points.iter().copied().cycle().skip(1))
        .collect();
    let double_area: f32 = edges.iter().map(|&(a, b)| cross(a, b)).sum();
    assert!(double_area > 0.0);
    for (i, &(a, b)) in edges.iter().enumerate() {
        assert!((a - b).length() > 1e-6);
        for &(c, d) in &edges[i + 1..] {
            let ab = b - a;
            let cd = d - c;
            let intersects = cross(ab, c - a) * cross(ab, d - a) < 0.0
                && cross(cd, a - c) * cross(cd, b - c) < 0.0;
            assert!(
                !intersects,
                "polygon edges {a:?}–{b:?} and {c:?}–{d:?} cross"
            );
        }
    }
}

#[test]
fn shared_geometry_has_open_mouths_rounded_shoulders_and_deeper_capture() {
    let table = Catalog::load(assets().join("catalog.ron"))
        .unwrap()
        .setup(0)
        .unwrap()
        .table;
    let geo = table.geometry();
    assert_eq!((geo.rails.len(), geo.pockets.len()), (6, 6));
    assert_simple_ccw(&geo.bed_outline);
    for (i, pocket) in geo.pockets.iter().enumerate() {
        let width = if i == 1 || i == 4 {
            table.side_mouth_m
        } else {
            table.corner_mouth_m
        };
        assert!(((pocket.mouth[1] - pocket.mouth[0]).length() - width).abs() < 1e-5);
        assert!((pocket.outward.length() - 1.0).abs() < 1e-6);
        let across = (pocket.mouth[1] - pocket.mouth[0]) * (1. / width);
        let side = i == 1 || i == 4;
        let expected_angle: f32 = if side { 0. } else { 1. };
        let edge = pocket.shelf_edge;
        assert!((edge.half_width * 2. - if side { 0.0976 } else { 0.084 }).abs() < 0.001);
        for j in 0..2 {
            let tunnel = pocket.capture[j] - edge.ends[j];
            assert!(tunnel.dot(pocket.outward) > table.ball_radius_m);
            let sign = if j == 0 { -1. } else { 1. };
            assert_eq!(sign * tunnel.dot(across) < 0., side);
            let jaw = if j == 0 {
                &geo.rails[(i + 5) % 6].face
            } else {
                &geo.rails[i].face
            };
            let neighbor = if j == 0 { jaw[jaw.len() - 2] } else { jaw[1] };
            let facing = pocket.capture[j] - neighbor;
            let angle = (sign * facing.dot(across)).atan2(facing.dot(pocket.outward));
            assert!((angle.to_degrees() - expected_angle).abs() < 0.01);
            // Neither the oval nor the relief can pinch the calibrated opening.
            let middle = (pocket.mouth[0] + pocket.mouth[1]) * 0.5;
            for &v in jaw {
                assert!(sign * (v - middle).dot(across) >= 0.5 * width - 1e-5);
            }
        }
        for j in 0..=24 {
            assert!(geo.bed_outline.contains(&pocket.shelf(j as f32 / 24.)));
        }
        let rail = &geo.rails[i];
        assert_simple_ccw(&rail.outline);
        assert_eq!(rail.face[0], pocket.capture[1]);
        assert_eq!(
            *geo.rails[(i + 5) % 6].face.last().unwrap(),
            pocket.capture[0]
        );
        assert!(rail.face.len() > 6);
    }
}

// A private copy allows exercising invalid content through the public loader.
struct Fixture(PathBuf);

impl Fixture {
    fn new() -> Self {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let id = COUNTER.fetch_add(1, Ordering::Relaxed);
        let path =
            std::env::temp_dir().join(format!("billiards-domain-{}-{id}", std::process::id()));
        fs::create_dir(&path).unwrap();
        let fixture = Self(path);
        fixture.set(
            "catalog.ron",
            r#"(tables:["t"],cloths:["c"],practices:["p"])"#,
        );
        for (src, dest) in [
            ("tables/chinese-nine-foot.ron", "t"),
            ("cloths/chinese-cloth.ron", "c"),
        ] {
            fs::copy(assets().join(src), fixture.0.join(dest)).unwrap();
        }
        fixture.set(
            "p",
            r#"(
            id: "straight", name: "Validation fixture",
            table: "chinese-nine-foot", cloth: "chinese-cloth",
            balls: [
                (id: "cue", role: Cue, position: (x: -0.64, z: 0.0)),
                (id: "object", role: Object, position: (x: 0.24, z: 0.0)),
            ],
            aim: (x: 1.0, z: 0.0),
        )"#,
        );
        fixture
    }

    fn set(&self, name: &str, contents: &str) {
        fs::write(self.0.join(name), contents).unwrap();
    }

    fn replace(&self, name: &str, from: &str, to: &str) {
        let text = fs::read_to_string(self.0.join(name)).unwrap();
        assert!(text.contains(from));
        self.set(name, &text.replace(from, to));
    }

    fn load(&self) -> Result<Catalog, String> {
        Catalog::load(self.0.join("catalog.ron")).map_err(|e| e.to_string())
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        for name in ["catalog.ron", "t", "c", "p", "t2", "c2", "p2"] {
            let _ = fs::remove_file(self.0.join(name));
        }
        let _ = fs::remove_dir(&self.0);
    }
}

#[test]
fn accepts_frozen_balls_and_valid_mouth_positions_but_rejects_jaw_penetration() {
    let original = "(x: -0.64, z: 0.0)";
    for (position, valid) in [
        ("(x: -0.64, z: 0.606425)", true), // Tangent to the straight rail.
        ("(x: 0.0, z: 0.625)", true),      // Resting in front of the side pocket.
        ("(x: 0.18285, z: 0.0)", true),    // Tangent to the object ball.
        ("(x: -0.64, z: 0.607)", false),
        ("(x: 0.050, z: 0.624)", false), // Would penetrate the rounded jaw.
        ("(x: 1.265, z: 0.630)", false), // Centre is beyond the corner cutout.
    ] {
        let fixture = Fixture::new();
        fixture.replace("p", original, position);
        assert_eq!(fixture.load().is_ok(), valid, "{position}");
    }
}

#[test]
fn ordered_practices_resolve_their_own_equipment_and_allow_single_cue() {
    let fixture = Fixture::new();
    for (src, dst) in [("t", "t2"), ("c", "c2"), ("p", "p2")] {
        fs::copy(fixture.0.join(src), fixture.0.join(dst)).unwrap();
    }
    fixture.replace("t2", "chinese-nine-foot", "second-table");
    fixture.replace("t2", "2.540", "2.600");
    fixture.set(
        "c2",
        r#"(
        id: "second-cloth", slide_friction: 0.20, roll_friction: 0.009,
        ball_restitution: 0.96, rail_restitution: 0.75, max_speed_mps: 5.0,
    )"#,
    );
    fixture.replace("p2", "chinese-nine-foot", "second-table");
    fixture.replace("p2", "chinese-cloth", "second-cloth");
    fixture.replace("p2", r#""straight""#, r#""one-ball""#);
    fixture.replace(
        "p2",
        r#"(id: "object", role: Object, position: (x: 0.24, z: 0.0)),"#,
        "",
    );
    fixture.set(
        "catalog.ron",
        r#"(tables:["t","t2"],cloths:["c","c2"],practices:["p2","p"])"#,
    );
    let catalog = fixture.load().unwrap();
    let one = catalog.setup(0).unwrap();
    assert_eq!(one.practice.balls.len(), 1);
    assert_eq!(one.cloth.rail_restitution_drop, 0.0);
    assert_eq!(one.cloth.bed_restitution, 0.60);
    assert_eq!(one.cloth.bed_friction, 0.20);
    assert_eq!(one.cloth.rail_friction, 0.0);
    assert_eq!(one.cloth.rail_roll_loss_scale, 1.0);
    assert_eq!(one.cloth.ball_friction_scale, 1.0);
    assert_eq!(one.cloth.ball_restitution_drop, 0.0);
    assert_eq!(one.cloth.spin_decel_rad_s2, 10.9);
    assert_eq!(one.cloth.impact_range_mps, [2.0, 5.0]);
    assert_eq!(one.cloth.ball_impact_range_mps, None);
    assert_eq!(one.cloth.ball_impact_range(), [2.0, 5.0]);
    assert_eq!(one.cloth.ball_friction, BallFriction::Frictionless);
    assert_eq!(
        (one.table.length_m, one.cloth.rail_restitution),
        (2.6, 0.75)
    );
    let two = catalog.setup(1).unwrap();
    assert_eq!(two.practice.balls.len(), 2);
    assert_eq!(
        (two.table.length_m, two.cloth.rail_restitution),
        (2.54, 0.78)
    );
}

#[test]
fn rejects_ambiguous_or_missing_content_with_context() {
    for (field, id, error) in [
        ("tables", "t", "duplicate table"),
        ("cloths", "c", "duplicate cloth"),
        ("practices", "p", "duplicate practice"),
    ] {
        let fixture = Fixture::new();
        fixture.replace(
            "catalog.ron",
            &format!(r#"{field}:["{id}"]"#),
            &format!(r#"{field}:["{id}","{id}"]"#),
        );
        assert!(fixture.load().unwrap_err().contains(error));
    }
    for (file, from, to, expected) in [
        ("p", "chinese-nine-foot", "unknown", "unknown table"),
        ("p", "chinese-cloth", "unknown", "unknown cloth"),
        ("p", r#""object""#, r#""cue""#, "duplicate ball"),
        ("p", "role: Object", "role: Cue", "exactly one cue"),
        ("p", "x: 0.24", "x: -0.64", "overlap"),
        ("p", "x: -0.64", "x: 3.0", "on the cloth"),
        ("p", "x: 1.0", "x: 0.0", "aim"),
        ("t", "0.084", "0.05", "pocket mouths"),
        ("c", "0.78", "1.2", "restitution"),
        ("c", "0.14", "0.82", "rail restitution drop"),
        (
            "c",
            "bed_restitution: 0.50",
            "bed_restitution: 1.",
            "bed restitution",
        ),
        (
            "c",
            "bed_friction: 0.20",
            "bed_friction: -0.1",
            "bed friction",
        ),
        ("c", "0.30", "-0.1", "rail friction"),
        (
            "c",
            "ball_restitution_drop: 0.025",
            "ball_restitution_drop: 0.99",
            "ball restitution drop",
        ),
        (
            "c",
            "Some((0.8, 9.0))",
            "Some((2.0, 1.0))",
            "impact speed range",
        ),
        (
            "c",
            "ball_poisson: 0.375",
            "ball_poisson: 0.6",
            "contact material",
        ),
        (
            "c",
            "rubber_modulus_mpa: 2.8",
            "rubber_modulus_mpa: -1.0",
            "contact material",
        ),
        (
            "c",
            "ball_friction_scale: 1.00",
            "ball_friction_scale: -0.1",
            "ball friction scale",
        ),
        ("c", "10.9", "0.0", "spin deceleration"),
        ("c", "(0.8, 4.5)", "(4.5, 0.8)", "impact speed range"),
        ("c", "(0.8, 4.5)", "(0.8, 0.8)", "impact speed range"),
        ("c", "0.150", "NaN", "finite"),
        ("catalog.ron", r#"["p"]"#, "[]", "include a practice"),
        (
            "catalog.ron",
            r#"["p"]"#,
            r#"["missing.ron"]"#,
            "missing.ron",
        ),
    ] {
        let fixture = Fixture::new();
        fixture.replace(file, from, to);
        let error = fixture.load().unwrap_err();
        assert!(error.contains(expected), "{error}");
    }
}
