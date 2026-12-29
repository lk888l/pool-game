//! An escape-index BVH over vertical sections through the cushion noses
//! and the back of each pocket. The vertices come from the physics table.
//! The tree is built once per table, never sorted in a render loop.
use bevy::prelude::*;
use billiards_domain::{Point, TableGeometry};

#[derive(Clone, Copy)]
struct Edge {
    a: Vec2,
    b: Vec2,
    leather: bool,
}

type Row = [f32; 4];

fn build(edges: &mut [Edge], nodes: &mut Vec<Row>) {
    let slot = nodes.len();
    if let [e] = edges {
        let v = e.b - e.a;
        let n = v.perp().normalize();
        nodes.push([e.a.x, e.a.y, v.x, v.y]);
        nodes.push([0., if e.leather { 2. } else { 1. }, n.x, n.y]);
        return;
    }

    let mut lo = Vec2::splat(f32::INFINITY);
    let mut hi = -lo;
    for edge in edges.iter() {
        lo = lo.min(edge.a).min(edge.b);
        hi = hi.max(edge.a).max(edge.b);
    }
    nodes.push([lo.x, lo.y, hi.x, hi.y]);
    nodes.push([0.; 4]);
    let span = hi - lo;
    let axis = usize::from(span.y > span.x);
    let mid = edges.len() / 2;
    let key = |edge: &Edge| edge.a[axis] + edge.b[axis];
    edges.select_nth_unstable_by(mid, |a, b| key(a).total_cmp(&key(b)));
    let (left, right) = edges.split_at_mut(mid);
    build(left, nodes);
    build(right, nodes);
    nodes[slot + 1][0] = (nodes.len() / 2) as f32;
}

pub(super) fn pack(table: &TableGeometry) -> Vec<Row> {
    let xy = |p: Point| Vec2::new(p.x, p.z);
    let mut edges = Vec::new();
    for rail in &table.rails {
        for pair in rail.face.windows(2) {
            edges.push(Edge {
                a: xy(pair[0]),
                b: xy(pair[1]),
                leather: false,
            });
        }
    }
    for pocket in &table.pockets {
        let [a, b] = pocket.capture.map(xy);
        let center = (a + b) * 0.5;
        let radius = a.distance(b) * 0.5;
        let mut prev = a;
        for i in 1..=16 {
            let angle = std::f32::consts::PI * (i as f32 / 16.);
            let next = if i == 16 {
                b
            } else {
                center + (a - center) * angle.cos() + xy(pocket.outward) * (radius * angle.sin())
            };
            edges.push(Edge {
                a: prev,
                b: next,
                leather: true,
            });
            prev = next;
        }
    }
    edges.retain(|e| e.a.distance_squared(e.b) > 1e-14);
    let mut nodes = Vec::with_capacity(4 * edges.len());
    build(&mut edges, &mut nodes);
    nodes
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn escape_indices_enclose_all_the_actual_jaw_and_back_segments() {
        let spec: billiards_domain::TableSpec = ron::from_str(include_str!(
            "../../../../assets/tables/chinese-nine-foot.ron"
        ))
        .unwrap();
        let table = spec.geometry();
        let nodes = pack(&table);
        let (nodes, rest) = nodes.as_chunks::<2>();
        assert!(rest.is_empty());
        assert_eq!(nodes[0][1][0] as usize, nodes.len());
        let mut counts = [0_usize; 3];
        for (i, pair) in nodes.iter().enumerate() {
            let [skip, kind, x, y] = pair[1];
            counts[kind as usize] += 1;
            if kind != 0. {
                assert!((x * x + y * y - 1.).abs() < 1e-5);
                continue;
            }
            assert!((i + 3..=nodes.len()).contains(&(skip as usize)));
            let [x0, y0, x1, y1] = pair[0];
            for child in &nodes[i + 1..skip as usize] {
                if child[1][1] == 0. {
                    continue;
                }
                let [a, b, u, v] = child[0];
                for (x, y) in [(a, b), (a + u, b + v)] {
                    assert!(x >= x0 - 1e-6 && y >= y0 - 1e-6 && x <= x1 + 1e-6 && y <= y1 + 1e-6);
                }
            }
        }
        assert_eq!(
            counts[1],
            table.rails.iter().map(|r| r.face.len() - 1).sum::<usize>()
        );
        assert_eq!(counts[2], 16 * table.pockets.len());
        assert_eq!(counts[0] + 1, counts[1] + counts[2]);
    }
}
