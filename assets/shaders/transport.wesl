// Four ordered compute kernels, run before the single main view. All distances
// in metres, with radiance stored before exposure or colour grading.
import package::shaders::table_light::{scene, Ball, tile_mask, canopy, room_light, strip_delta, strip_response, opening_gap, distance_to_cushion};
import package::shaders::visibility::{cue_shadow, sphere_shadow};
import package::shaders::radiance::{diffuse_pigment, incident_at, slate_dye, lamp_color, sphere_light, chart_origin, resin_flux};

struct History {
    estimate: vec4<f32>, // indirect only and effective sample count
    receiver: vec4<f32>, // world centre and identity
}
@group(0) @binding(0) var result_map: texture_storage_2d<rgba16float,write>;
@group(0) @binding(1) var<storage,read_write> history: array<History>;
@group(0) @binding(2) var samples: texture_2d<f32>;
const UP = vec3<f32>(0.,1.,0.);

// Direct illumination and near-field visibility are deliberately separated
// from the stochastic integral. Neither lamp occlusion nor contact is lagged.
struct Lighting {
    direct: f32,
    open: f32,
    room: f32,
    neighbor: vec3<f32>,
}

fn illuminate(p: vec3<f32>, n: vec3<f32>, skip: u32, pixel: f32) -> Lighting {
    var vis = array<f32,7>(1.,1.,1.,1.,1.,1.,1.);
    var sky = 1.;
    var nearby = vec3<f32>(0.);
    var bits = tile_mask(p.xz);
    var overflow = 32u;
    while bits != 0u || overflow < u32(scene.counts.w) {
        var index = overflow;
        if bits != 0u {
            index = countTrailingZeros(bits);
            bits &= bits-1u;
        } else { overflow++; }
        if index == skip { continue; }
        let ball = scene.balls[index];
        let d = (ball.sphere.xyz-p)/ball.sphere.w;
        let d2 = max(dot(d,d),1.);
        if d2 > 20.*max(1.,d.y*d.y) { continue; }
        let dist = sqrt(d2);
        if ball.sphere.y >= scene.bed.z && d.y > -1. {
            for (var i=0u; i<7u; i++) {
                vis[i] *= 1.-sphere_shadow(d,dist,p,scene.strip[i],pixel);
            }
        }
        if d2 >= 20. { continue; }
        let dir = d/dist;
        let coverage = saturate(dot(n,dir)) * (1.-smoothstep(12.,20.,d2)) / d2;
        if skip < 32u && coverage > .001 {
            // A broad view of the opposite hemisphere accounts for light
            // exchanged inside a rack. Avoid feeding a previous bounce back.
            let at = ball.sphere.xyz - dir*ball.sphere.w;
            let incident = room_light(-dir) + canopy(at,-dir);
            nearby += diffuse_pigment(ball,-dir)*incident*coverage;
        }
        sky *= 1.-.94*coverage;
    }
    var check_cue = false;
    if scene.tip.w > 0. {
        let d = scene.tip.xyz-p;
        let foot = d + scene.axis.xyz*clamp(-dot(d,scene.axis.xyz),0.,scene.axis.w);
        check_cue = dot(foot,foot) < .15;
    }
    var direct = 0.;
    var open = 0.;
    for (var j=0u; j<7u; j++) {
        let rect = scene.strip[j];
        let delta = strip_delta(p,rect);
        let e = strip_response(delta,n,rect).x;
        var weight = e*vis[j];
        if check_cue { weight *= 1.-cue_shadow(p,delta,rect); }
        open += e;
        direct += weight;
    }
    return Lighting(direct,open,sky,nearby);
}

fn bed_point(pixel: vec2<u32>) -> vec3<f32> {
    let uv = (vec2<f32>(pixel)+.5)/vec2<f32>(textureDimensions(result_map));
    let xz = (2.*uv-1.)*scene.bed.xy;
    return vec3<f32>(xz.x,scene.bed.z,xz.y);
}

@compute @workgroup_size(8,8,1)
fn slate(@builtin(global_invocation_id) id: vec3<u32>) {
    let p = bed_point(id.xy);
    let pixel = scene.bed.x / (scene.bed.w*f32(textureDimensions(result_map).x));
    let light = illuminate(p,UP,0xffffffffu,pixel);
    let value = scene.lamp.rgb*light.direct + room_light(UP)*light.room;
    textureStore(result_map,id.xy,vec4<f32>(value,scene.lamp.g*light.open));
}

// Both sampling frames need a stable azimuth at the vertical poles.
fn azimuth(n: vec3<f32>) -> vec3<f32> {
    let v = cross(n,UP);
    if dot(v,v)<1e-10 { return vec3<f32>(1.,0.,0.); }
    return normalize(v);
}

// Continue a cosine-weighted ray into the lower half space. In the unit
// projected disk the horizon is v = n.y * sqrt(1-u²). Compress each chord
// into the visible portion. Its area ratio (1-n.y)/2 is independent of u.
// No rejection and no noise from repeatedly sampling the empty upper room.
fn floor_integral(p: vec3<f32>, n: vec3<f32>, phase: f32) -> vec4<f32> {
    let share = .5-.5*n.y;
    if share < .001 || p.y <= scene.bed.z { return vec4<f32>(0.); }
    let side = azimuth(n);
    let down = cross(n,side);
    let count = u32(scene.transport.y);
    let height = p.y-scene.bed.z;
    var energy = vec3<f32>(0.);
    var blocked = 0.;
    // Equal-area annuli, with uniformly spaced directions on each ring.
    // Rotating within one sector refines the integral without swinging the
    // mean direction when a moving ball stops and starts accumulating.
    let sectors = select(select(3u,4u,count>=12u),8u,count>=32u);
    for (var i=0u; i<count; i++) {
        let ring = f32(i/sectors);
        let a = 6.2831853*(f32(i%sectors)+fract(ring*.61803399+phase))/f32(sectors);
        let r = sqrt((ring+.5)*f32(sectors)/f32(count));
        let u = r*cos(a);
        let v = share*r*sin(a) + (1.-share)*sqrt(max(0.,1.-u*u));
        let dir = side*u + down*v + n*sqrt(max(0.,1.-u*u-v*v));
        let t = height/max(-dir.y,.0001);
        let xz = p.xz + t*dir.xz;
        let gap = distance_to_cushion(xz);
        let width = clamp(t*.13,.0007,.018);
        let extent = smoothstep(-width,width,gap);
        let valid = extent * select(1.,smoothstep(-width,width,opening_gap(xz)),gap<.08);
        let incoming = incident_at(xz);
        let dye = slate_dye(xz,width);
        let shade = mix(.52,1.,smoothstep(0.,.04,gap));
        energy += dye*incoming.rgb * (valid*shade);
        blocked += valid;
    }
    return vec4<f32>(energy,blocked) * (share/f32(count));
}

// Fold the one-texel gutter across each octahedral seam. Adjacent balls
// never share a filter tap, even at the bottom pole of the sphere.
fn chart_normal(local: vec2<u32>, tile: u32) -> vec3<f32> {
    var v = 2.*(vec2<f32>(local)-.5)/f32(tile-2u)-1.;
    if abs(v.x)>1. { v = vec2<f32>(2.*sign(v.x)-v.x,-v.y); }
    if abs(v.y)>1. { v = vec2<f32>(-v.x,2.*sign(v.y)-v.y); }
    let y = 1.-abs(v.x)-abs(v.y);
    if y < 0. { v = (1.-abs(v.yx))*select(vec2<f32>(-1.),vec2<f32>(1.),v>=vec2<f32>(0.)); }
    return normalize(vec3<f32>(v.x,y,v.y));
}

fn receiver(ball: Ball) -> vec4<f32> {
    let key = ball.pigment.w + 16.*scene.transport.z;
    return vec4<f32>(ball.sphere.xyz,key);
}

// The history holds UNDYED incident light, so rigid rotation only changes
// the material evaluation. A world-normal texel reprojects to the same slot.
fn age_at(old: History, ball: Ball) -> f32 {
    let key = receiver(ball);
    if old.receiver.w != key.w { return 0.; }
    let motion = distance(old.receiver.xyz,key.xyz) / ball.sphere.w;
    if motion<.003 { return old.estimate.w; }
    return min(old.estimate.w,7.) * (1.-smoothstep(.003,.085,motion));
}

@compute @workgroup_size(8,8,1)
fn trace(@builtin(global_invocation_id) id: vec3<u32>) {
    let size = textureDimensions(result_map);
    let tile = size.x/8u;
    let at = chart_origin(id.z,tile) + id.xy;
    let ball = scene.balls[id.z];
    let n = chart_normal(id.xy,tile);
    let p = ball.sphere.xyz + n*ball.sphere.w;
    let direct = illuminate(p,n,id.z,.055);
    let old = history[at.y*size.x+at.x];
    // Lock the pattern on translating receivers. Rotating a sparse pattern
    // while history is rejected produces a shimmer around contact.
    let moving = distance(old.receiver.xyz,ball.sphere.xyz) > .003*ball.sphere.w;
    // Adjacent chart texels interleave directions by half a sector. Even
    // chart sizes preserve that parity across the folded octahedral edges.
    let parity = (id.x+id.y) & 1u;
    let phase = select(floor(age_at(old,ball))*.61803399,0.,moving) + .5*f32(parity);
    let floor_light = floor_integral(p,n,phase);
    let room = room_light(n);
    // The room probe lacks a table. Replace the portion covered by the
    // slate while retaining broad side illumination from the baked room.
    let ambient = room*(1.-.68*floor_light.a) + .82*floor_light.rgb;
    let indirect = ambient*direct.room + .48*direct.neighbor;
    textureStore(result_map,at,vec4<f32>(indirect,scene.lamp.g*direct.direct));
}

@compute @workgroup_size(8,8,1)
fn resolve(@builtin(global_invocation_id) id: vec3<u32>) {
    let size = textureDimensions(result_map);
    let tile = size.x/8u;
    let origin = chart_origin(id.z,tile);
    let at = origin + id.xy;
    let index = at.y*size.x+at.x;
    let ball = scene.balls[id.z];
    let value = textureLoad(samples,at,0);
    let old = history[index];
    var lo = value.rgb;
    var hi = lo;
    var sum = 4.*lo;
    var total = 4.;
    // Cross-bilateral spatial filter, gated on the visible lamp energy.
    for (var i=0u; i<4u; i++) {
        let delta = array<vec2<i32>,4>(vec2<i32>(-1,0),vec2<i32>(1,0),vec2<i32>(0,-1),vec2<i32>(0,1))[i];
        let q = vec2<i32>(origin) + clamp(vec2<i32>(id.xy)+delta,vec2<i32>(0),vec2<i32>(i32(tile)-1));
        let tap = textureLoad(samples,q,0);
        let w = 1./(1.+.02*abs(tap.a-value.a));
        lo = min(lo,tap.rgb);
        hi = max(hi,tap.rgb);
        sum += w*tap.rgb;
        total += w;
    }
    let current = sum/total;
    let age = age_at(old,ball);
    // Rejection also covers motion of neighbours, cue and rack template.
    let previous = clamp(old.estimate.rgb,lo,hi);
    let change = length(old.estimate.rgb-current)/max(1.,length(current));
    let count = min(age,7.) * (1.-smoothstep(.14,.50,change));
    let filtered = mix(current,previous,count/(count+1.));
    let next = select(age+1.,8.,age>=1023.);
    history[index] = History(vec4<f32>(filtered,next),receiver(ball));
    textureStore(result_map,at,vec4<f32>(filtered,value.a));
}

// Importance sample the solid angle subtended by a nearby ball. Each ray
// intersects the sphere and fetches the diffuse solution at its hit normal.
// Opposite azimuths integrate the cosine exactly for a uniform radiance cap.
fn cap_radiance(index: u32, ball: Ball, d: vec3<f32>, dist: f32) -> vec3<f32> {
    let axis = d/dist;
    let right = azimuth(axis);
    let high = cross(right,axis);
    let cos_max = sqrt(max(0.,1.-1./(dist*dist)));
    let count = select(4u,8u,scene.transport.x>2.5);
    let overhead = lamp_color()*sphere_light(index,UP).a;
    var light = vec3<f32>(0.);
    var weight = 0.;
    for (var i=0u; i<count; i++) {
        let ring = select(.50,select(.23,.77,i>=4u),count==8u);
        let c = mix(cos_max,1.,ring);
        let s = sqrt(max(0.,1.-c*c));
        let a = 1.5707963*f32(i) + select(.0,.78539816,i>=4u);
        let dir = axis*c + s*(right*cos(a)+high*sin(a));
        let t = dist*c - sqrt(max(0.,1.-dist*dist*s*s));
        let n = normalize(dir*t-d);
        let incoming = sphere_light(index,n);
        let pigment = diffuse_pigment(ball,n);
        let w = max(0.,dir.y);
        light += w*pigment*(incoming.rgb + resin_flux(incoming,overhead));
        weight += w;
    }
    return light / max(weight,.0001);
}

@compute @workgroup_size(8,8,1)
fn gather(@builtin(global_invocation_id) id: vec3<u32>) {
    let p = bed_point(id.xy);
    var bits = tile_mask(p.xz);
    var overflow = 32u;
    var visible = 1.;
    var total = 0.;
    var returned_light = vec3<f32>(0.);
    while bits != 0u || overflow < u32(scene.counts.w) {
        var index = overflow;
        if bits != 0u {
            index = countTrailingZeros(bits);
            bits &= bits-1u;
        } else { overflow++; }
        let ball = scene.balls[index];
        let d = (ball.sphere.xyz-p)/ball.sphere.w;
        let d2 = max(1.,dot(d,d));
        if d2 >= 20. || d.y <= 0. { continue; }
        let dist = sqrt(d2);
        let coverage = saturate(d.y/dist) * (1.-smoothstep(12.,20.,d2)) / d2;
        let gap = smoothstep(1.,1.65,d2);
        let w = coverage*gap;
        if index < 32u {
            returned_light += w*cap_radiance(index,ball,d,dist);
        } else {
            returned_light += w*diffuse_pigment(ball,-d/dist)*canopy(p,UP)*.15;
        }
        total += coverage;
        visible *= 1.-.94*coverage;
    }
    // Overlapping projected caps cannot occupy more than one hemisphere.
    let value = .88*returned_light / max(1.,total);
    textureStore(result_map,id.xy,vec4<f32>(value,1.+visible));
}
