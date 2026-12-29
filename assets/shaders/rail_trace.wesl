import package::shaders::table_light::scene;

// Stackless traversal of the extruded collision polylines and pocket rolls.
// Branches carry an escape index. Leaves carry the edge and inward normal.
struct RailNode {
    shape: vec4<f32>,
    link: vec4<f32>,
}
@group(constants::MATERIAL_BIND_GROUP) @binding(110)
var<storage, read> tree: array<RailNode>;

fn wedge(a: vec2<f32>, b: vec2<f32>) -> f32 {
    return a.x*b.y - a.y*b.x;
}

// Distance, material (0 miss, 1 cloth, 2 hide), x/z normal.
fn rail_hit(p: vec3<f32>, r: vec3<f32>, limit: f32) -> vec4<f32> {
    let safe = select(vec2<f32>(-1.),vec2<f32>(1.),r.xz>=vec2<f32>(0.)) * max(abs(r.xz),vec2<f32>(1e-7));
    let inv = 1./safe;
    var best = vec4<f32>(limit,0.,0.,0.);
    var i = 0u;
    while i<arrayLength(&tree) {
        let node = tree[i];
        let edge = node.shape;
        i++;
        if node.link.y == 0. {
            let a = (edge.xy - p.xz)*inv;
            let b = (edge.zw - p.xz)*inv;
            let lo = min(a,b);
            let hi = max(a,b);
            if max(max(lo.x,lo.y),.00001) > min(min(hi.x,hi.y),best.x)+.00001 {
                i = u32(node.link.x);
            }
            continue;
        }
        let det = wedge(r.xz,edge.zw);
        if abs(det)<1e-9 { continue; }
        let delta = edge.xy-p.xz;
        let t = wedge(delta,edge.zw)/det;
        let u = wedge(delta,r.xz)/det;
        let height = p.y-scene.bed.z + r.y*t;
        if t>.00001 && t<best.x && u>=0. && u<=1. && height>=-.006 && height<=scene.counts.z {
            best = vec4<f32>(t,node.link.y,node.link.zw);
        }
    }
    return best;
}
