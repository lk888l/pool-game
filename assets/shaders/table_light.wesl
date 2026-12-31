// Shared by the resin and baize shaders. All vectors are world space, metres.
// Data is packed once per rendered pose in table_light.rs.
// Conservative for the thickest end of every lathed shaft and butt.
const CUE_BOUND: f32 = .016;

struct Ball {
    sphere: vec4<f32>,     // centre, radius
    pigment: vec4<f32>,    // linear dye, number
    inverse: vec4<f32>,    // world to the physical inlay frame, xyzw
}
struct CueSection {
    shape: vec4<f32>, // start, end, start radius, end radius
    tint: vec4<f32>,  // average linear pigment and metallic weight
}
struct TableLight {
    lamp: vec4<f32>,       // radiance, height
    bed: vec4<f32>,        // half length, half width, cloth height, radius
    tip: vec4<f32>,        // apex, tip radius (zero when hidden)
    axis: vec4<f32>,       // toward the butt, length
    counts: vec4<f32>,     // sections, environment intensity, rail height above cloth, visible balls
    strip: array<vec4<f32>, 7>, // x,z and half widths
    corner: vec4<f32>,     // absolute centre x,z, back radius, facing depth
    middle: vec4<f32>,
    shelf: vec4<f32>,      // corner and middle shelf half-width and sag
    frame: vec4<f32>,      // outer half-extents and radii of the two slate arcs
    paper: vec4<f32>,      // apex x, pitch (zero when absent), last row, widest half-row
    bend: vec4<f32>,       // signed downward deflection, support, peak, splice in metres
    side_bend: vec4<f32>,  // signed right deflection, ferrule end, right direction xz
    transport: vec4<f32>, // reflection limit, hemisphere samples, history epoch, jaw reach
    tiles: array<u32, 512>,
    pieces: array<CueSection, 32>,
    balls: array<Ball>,
}
@group(constants::MATERIAL_BIND_GROUP) @binding(106)
var<storage, read> scene: TableLight;
@group(constants::MATERIAL_BIND_GROUP) @binding(102)
var room_sampler: sampler;
@group(constants::MATERIAL_BIND_GROUP) @binding(103)
var room_diffuse: texture_cube<f32>;

const DYE = vec3<f32>(0.62, 1.21, 0.53);
// Mean of the 96 mm reference swatch in linear light, before DYE.
const CLOTH = vec3<f32>(0.0070, 0.162, 0.0232) * DYE;
const PAPER_DYE = vec3<f32>(0.012, 0.0135, 0.015);

fn tile_mask(xz: vec2<f32>) -> u32 {
    let grid = vec2<u32>(saturate(.5+.5*xz/scene.bed.xy) * vec2<f32>(31.99999,15.99999));
    return scene.tiles[grid.x+grid.y*32u];
}

fn distance_to_cushion(xz: vec2<f32>) -> f32 {
    let gap = scene.bed.xy - abs(xz);
    return min(gap.x, gap.y);
}

// Negative inside the opening. In front of the leather semicircle, clip
// the facing channel against the circular cut in the slate.
fn opening_gap(xz: vec2<f32>) -> f32 {
    let corner = abs(xz.x) > scene.bed.x*.5;
    let shape = select(scene.middle, scene.corner, corner);
    let shelf = select(scene.shelf.zw, scene.shelf.xy, corner);
    let arc = select(scene.frame.w, scene.frame.z, corner);
    let axis = select(vec2<f32>(0.,1.), vec2<f32>(.70710678), corner);
    let d = abs(xz) - shape.xy;
    let along = dot(d, axis);
    if along >= 0. { return length(d) - shape.z; }
    let across = abs(dot(d,vec2<f32>(axis.y,-axis.x)));
    let half_width = mix(shape.z,shelf.x,saturate(-along/max(shape.w,1e-6)));
    let inset = shelf.y + sqrt(max(arc*arc - across*across,0.)) - arc;
    return max(across - half_width, -along - shape.w - max(inset,0.));
}

fn room_light(n: vec3<f32>) -> vec3<f32> {
    // Match the environment multiplier on the camera. Z is reversed in
    // Bevy's cubemap convention. Cycles has already convolved the sky.
    return scene.counts.y * textureSampleLevel(room_diffuse,room_sampler,n*vec3<f32>(1.,1.,-1.),0.).rgb;
}

// Same 2.5 mm head string and three spots as the physical cloth, filtered
// in world units. This keeps a subpixel line stable at the far end.
fn chalk_mark(p: vec2<f32>, width: vec2<f32>) -> f32 {
    let quarter = 0.5 * scene.bed.x;
    let u = p.x + quarter;
    let w = max(width,vec2<f32>(0.00005));
    let span = min(u + w.x,0.00125) - max(u - w.x,-0.00125);
    let line = saturate(0.5*span/w.x) * saturate(0.5 + 0.5*(scene.bed.y - 0.004 - abs(p.y))/w.y);
    let dx = min(abs(p.x),abs(abs(p.x)-quarter));
    let radius = select(0.0046,0.0056,p.x > 0.5*quarter);
    let filter_r = max(w.x,w.y);
    let spot = (1.-smoothstep(radius-filter_r,radius+filter_r,length(vec2<f32>(dx,p.y))))
        * min(1.,radius/filter_r);
    return 0.16*max(line,spot);
}

// A single thin die-cut sheet in the plane of the bed. Fold across the long
// axis, then again across the waist of the nine-ball diamond. Distances are
// in ball pitches until the final edge filter, shared with ball reflections.
fn strip_distance(p: vec2<f32>, a: vec2<f32>, b: vec2<f32>) -> f32 {
    let v = b-a;
    return length(p-a-v*saturate(dot(p-a,v)/dot(v,v)));
}

fn paper_mask(xz: vec2<f32>, blur_m: f32) -> vec2<f32> {
    let rack = scene.paper;
    let run = rack.z * 0.8660254;
    let local = vec2<f32>(xz.x-rack.x, abs(xz.y));
    let margin = rack.y * .24 + blur_m;
    if rack.y <= 0. || local.x < -margin || local.x > run*rack.y+margin || local.y > rack.w*rack.y+margin {
        return vec2<f32>(0.);
    }
    var p = local / rack.y;
    let diamond = rack.z > 2.*rack.w;
    if diamond { p.x = min(p.x,run-p.x); }
    let corner = vec2<f32>(1.7320508*rack.w, rack.w);
    var edge = strip_distance(p,vec2<f32>(0.),corner) - .15;
    if diamond {
        // The waist supports the central nine.
        edge = min(edge,strip_distance(p,corner,vec2<f32>(corner.x,0.)) - .072);
    } else {
        let base = vec2<f32>(run,0.);
        edge = min(edge,strip_distance(p,corner,base) - .15);
        if rack.w > 1. {
            // Inverted inner triangle through the three interior spots.
            let mid = corner*.5;
            edge = min(edge,min(strip_distance(p,mid,base),
                strip_distance(p,mid,vec2<f32>(mid.x,0.))) - .072);
        }
    }
    // Outside the nearest row no other hole or reinforcement can reach us.
    let row = clamp(round(p.x / .8660254),0.,2.*rack.w);
    let half_row = .5*row;
    let z = min(round(p.y+half_row)-half_row,half_row);
    let spot = length(p-vec2<f32>(row*.8660254,z));
    edge = max(min(edge,spot-.192), .0525-spot) * rack.y;
    let w = max(.000035,blur_m);
    let cover = 1.-smoothstep(-w,w,edge);
    // A faint 0.14 mm cut lip, attenuated once it becomes subpixel.
    let rim = (1.-smoothstep(0.,w+.00014,abs(edge))) * min(1.,.00014/w);
    return vec2<f32>(cover,rim);
}

fn strip_delta(p: vec3<f32>, rect: vec4<f32>) -> vec3<f32> {
    return vec3<f32>(rect.x, scene.lamp.w, rect.y) - p;
}

fn strip_axis(rect: vec4<f32>) -> vec3<f32> {
    return select(vec3<f32>(0.,0.,1.), vec3<f32>(1.,0.,0.), rect.z > rect.w);
}

// Unit Lambert response, two Gauss points along the long dimension.
// Each aperture is small along its other axis. E/pi per unit radiance.
fn strip_response(delta: vec3<f32>, normal: vec3<f32>, rect: vec4<f32>) -> vec2<f32> {
    let offset = strip_axis(rect) * (max(rect.z,rect.w) * 0.57735027);
    let a = delta - offset;
    let b = delta + offset;
    let ia = 1.0 / max(dot(a,a), 1e-5);
    let ib = 1.0 / max(dot(b,b), 1e-5);
    let lit = max(vec2<f32>(dot(normal,a),dot(normal,b)),vec2<f32>(0.));
    let sum = lit.x*ia*ia + lit.y*ib*ib;
    let weight = (0.63661977*rect.z*rect.w)*max(delta.y,0.)*sum;
    // Mean projected length of the same two lit samples. Near a curved
    // cushion one end can still be bright when the midpoint is hidden.
    return vec2<f32>(weight, 0.5*(lit.x+lit.y));
}

fn canopy(p: vec3<f32>, normal: vec3<f32>) -> vec3<f32> {
    var energy = 0.;
    for (var i = 0u; i < 7u; i++) {
        let rect = scene.strip[i];
        energy += strip_response(strip_delta(p,rect),normal,rect).x;
    }
    return scene.lamp.rgb * energy;
}

// World-space displacement and its derivative along the shaft, in the
// same frame as the visible mesh. The tip and ferrule translate rigidly.
fn cue_bend(depth: f32) -> mat2x3<f32> {
    let b = scene.bend;
    let s = scene.side_bend;
    var delta: vec3<f32>;
    var base: f32;
    var width: f32;
    if depth < b.y && s.x != 0. {
        delta = s.x*vec3<f32>(s.z,0.,s.w);
        if depth <= s.y { return mat2x3<f32>(delta,vec3<f32>(0.)); }
        base = b.y;
        width = s.y-base;
    } else if depth > b.y && depth < b.w && b.x != 0. {
        delta = b.x*normalize(scene.axis.xyz*scene.axis.y-vec3<f32>(0.,1.,0.));
        base = select(b.w,b.y,depth<b.z);
        width = b.z-base;
    } else {
        return mat2x3<f32>(vec3<f32>(0.),vec3<f32>(0.));
    }
    let t = (depth-base)/width;
    return mat2x3<f32>(delta*(t*t*(3.-2.*t)),delta*(6.*t*(1.-t)/width));
}

fn cue_radius(t: f32) -> f32 {
    // The sections are sorted by axial distance, including the curved cap.
    var lo = 0u;
    var hi = u32(scene.counts.x)-1u;
    while lo < hi {
        let mid = (lo+hi)/2u;
        if scene.pieces[mid].shape.y < t { lo=mid+1u; } else { hi=mid; }
    }
    let shape = scene.pieces[lo].shape;
    return mix(shape.z,shape.w,saturate((t-shape.x)/(shape.y-shape.x)));
}
