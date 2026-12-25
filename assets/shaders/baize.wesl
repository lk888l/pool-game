import bevy_pbr::render::{
    forward_io::{VertexOutput, FragmentOutput},
    mesh_view_bindings as bindings,
    pbr_fragment::pbr_input_from_standard_material,
    pbr_functions::main_pass_post_lighting_processing,
};
import package::shaders::table_light::{scene, DYE, CLOTH, CUE_BOUND, strip_response, strip_delta, strip_axis, cue_radius, cue_bend, cue_down, chalk_mark, room_light, paper_mask, PAPER_DYE};

struct BaizeParams {
    pile: vec4<f32>,
    tuft_size_m: vec2<f32>,
    tuft_bend: f32,
    tuft_strength: f32,
    tuft_response: vec4<f32>,
}

@group(constants::MATERIAL_BIND_GROUP) @binding(100)
var<uniform> baize: BaizeParams;
@group(constants::MATERIAL_BIND_GROUP) @binding(104)
var pile_orm: texture_2d<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(105)
var pile_sampler: sampler;

// Hash integer cells, including negative UVs. Taking fract after a large
// floating-point multiply used to repeat patches at millimetre scales.
fn hash(cell: u32) -> f32 {
    let h = (cell ^ (cell >> 16u)) * 0x7feb352du;
    let j = (h ^ (h >> 15u)) * 0x846ca68bu;
    return f32(j >> 8u) / 16777216.;
}

fn brushed_patch(p: vec2<f32>) -> f32 {
    let dx = 0x9e3779b9u;
    let dy = 0x85ebca6bu;
    let i = bitcast<vec2<u32>>(vec2<i32>(floor(p)));
    let base = i.x * dx + i.y * dy + 1u;
    let f = fract(p);
    let u = f * f * (3.0 - 2.0 * f);
    return mix(mix(hash(base), hash(base+dx), u.x),
               mix(hash(base+dy), hash(base+dy+dx), u.x), u.y) - .5;
}

fn tuft_visibility(span: vec2<f32>) -> f32 {
    return 1. - smoothstep(.45, 1.30, max(span.x,span.y));
}

struct Tuft {
    density: f32,
    bend_m: f32,
}

// The mesh UVs wrap around each cushion in metres. Rotate the noise
// lattice after scaling along the nap to break up straight rows.
fn tuft_field(uv: vec2<f32>) -> Tuft {
    let cell = uv / baize.tuft_size_m;
    let span = fwidth(cell);
    let scale = vec2<f32>(.75,.45);
    let cluster = brushed_patch(cell * scale);
    let bend = cluster * baize.tuft_bend;
    let bent = cell + vec2<f32>(.35,1.) * bend;
    let lattice = mat2x2<f32>(vec2<f32>(.8,.6),vec2<f32>(-.6,.8));
    // Neighbouring tufts bend together. Fade their shared density later
    // than the fine detail, keeping the diffuse modulation within bounds.
    let fine = 2. * brushed_patch(lattice * bent) * tuft_visibility(span);
    let density = clamp(fine + 1.1 * cluster * tuft_visibility(span * scale), -1., 1.);
    return Tuft(density * baize.tuft_strength, bend * baize.tuft_size_m.y * baize.tuft_strength);
}

// Fraction of a finite line source hidden by a sphere. In the plane of
// the wedge between the two endpoints, a sphere cuts out a circle. Map
// its two tangencies to a fraction of the strip, filtering across the
// diffuser width and the pixel footprint. This is continuous at contact.
fn hidden(d: vec3<f32>, side: vec3<f32>, ends: mat2x3<f32>, blur: f32) -> f32 {
    let offset = abs(dot(d,side));
    if offset >= 1.+blur { return 0.; }
    let a = dot(d,ends[0]);
    let b = dot(d,ends[1]);
    let mid = 0.5*(a+b);
    let span = max(0.5*abs(b-a), blur);
    let half_chord = sqrt(max(1. - offset*offset, 0.)) + blur*0.38;
    let overlap = min(mid+span, half_chord) - max(mid-span, -half_chord);
    return saturate(overlap/(2.*span)) * (1.-smoothstep(1.-blur,1.+blur,offset));
}

// On the receiver plane, project the tapered shaft away from the centre of
// this strip, then convolve the projected width with its angular extent.
fn cue_shadow(p: vec3<f32>, light: vec3<f32>, rect: vec4<f32>) -> f32 {
    var start = scene.tip.xyz-p;
    var axis = scene.axis.xyz;
    let ray_slope = light.xz / light.y;
    var projected = axis.xz - ray_slope*axis.y;
    var front = start.xz - ray_slope*start.y;
    var t = -dot(projected,front)/max(dot(projected,projected),0.01);
    if scene.bend.x != 0. && t > scene.bend.y && t < scene.bend.w {
        // Reproject the local tangent at the straight-line estimate.
        let b = cue_bend(t);
        let down = cue_down();
        start += down * (b.x - t*b.y);
        axis += down * b.y;
        projected = axis.xz - ray_slope*axis.y;
        front = start.xz - ray_slope*start.y;
        t = -dot(projected,front)/max(dot(projected,projected),0.01);
    }
    let h = start.y + axis.y*t;
    let side = normalize(vec2<f32>(-projected.y,projected.x));
    let gap = abs(dot(front,side));
    let scale = sqrt(1.+pow(abs(dot(ray_slope,side)),2.));
    // Combine emitter width with a small diffuse spread at the fibre tips.
    let penumbra = length(vec2<f32>(dot(abs(side),rect.zw)*h/light.y,0.0025));
    // Only search the taper where its widest possible projection can overlap.
    if t <= -penumbra || t >= scene.axis.w+penumbra || gap-penumbra >= CUE_BOUND*scale { return 0.; }
    let radius = cue_radius(t);
    let half_width = radius * scale;
    let overlap = min(gap+penumbra,half_width) - max(gap-penumbra,-half_width);
    let tip = smoothstep(-penumbra,penumbra,t);
    let end = 1.-smoothstep(scene.axis.w-penumbra,scene.axis.w+penumbra,t);
    return saturate(overlap/(2.*penumbra)) * tip * end * smoothstep(-radius,radius,h);
}

// All seven strips share a plane. Reuse the same distance and caster
// bounds for their shadows and for the indirect, near-contact lobe.
fn sphere_shadow(d: vec3<f32>, dist: f32, p: vec3<f32>, rect: vec4<f32>, pixel: f32) -> f32 {
    let light = strip_delta(p,rect);
    if dot(d,light) <= 0. { return 0.; }
    let axis = strip_axis(rect);
    let half_axis = axis*max(rect.z,rect.w);
    let side = normalize(cross(light,axis));
    let ends = mat2x3<f32>(cross(side,normalize(light-half_axis)),cross(side,normalize(light+half_axis)));
    let blur = clamp(pixel + min(rect.z,rect.w)*dist/light.y, 0.093,0.33);
    return hidden(d,side,ends,blur);
}

@fragment
fn fragment(in: VertexOutput, @builtin(front_facing) is_front: bool) -> FragmentOutput {
    let tuft = tuft_field(in.uv);
    // Bend the existing dye, normal and roughness maps together. Keep the
    // offset independent of the camera so the fibres stay fixed on the cloth.
    var swatch = in;
    swatch.uv.y += tuft.bend_m * .7;
    let pbr = pbr_input_from_standard_material(swatch, is_front);
    // The two channels share the same bent UVs, mip bias and 16x sampler.
    let uv = (pbr.material.uv_transform * vec3<f32>(swatch.uv, 1.)).xy;
    let orm = textureSampleBias(pile_orm, pile_sampler, uv, bindings::view.mip_bias).rg;
    let p = pbr.world_position.xyz;
    let n = pbr.N;
    let t = normalize(in.world_tangent.xyz);
    let view = pbr.V;
    let nv = clamp(dot(n,view),0.001,1.);
    let along = dot(view,t);
    let sweep = brushed_patch(p.xz * vec2<f32>(1.65,9.2)+vec2<f32>(0.72,3.1));
    let lay = baize.pile.x + tuft.density*baize.tuft_response.x + sweep*0.044;
    let fibre = normalize(n+t*lay);
    // Mix chalk into the dyed fibres before lighting. Ball contact and
    // the cue shadow now cross the string without a bright overlay.
    let bed = select(0.,1.,abs(p.y-scene.bed.z)<0.00005 && in.world_normal.y>.9);
    let width = .5*fwidth(p.xz);
    let mark = chalk_mark(p.xz,width) * bed;
    let paper = paper_mask(p.xz,max(width.x,width.y)) * bed;
    let dye = mix(pbr.material.base_color.rgb * DYE,vec3<f32>(0.76,0.80,0.70),mark);
    let sheen = mix(dye,sqrt(dye),0.22) * baize.pile.z;
    let nap = 1. + baize.pile.y*along + sweep*(0.019+0.017*along);
    let reflectance = dye * nap * (1.+tuft.density*baize.tuft_response.y) * (1.-max(sheen.g,sheen.r));

    let grid = vec2<u32>(saturate(.5+.5*p.xz/scene.bed.xy) * vec2<f32>(31.99999,15.99999));
    let mask = scene.tiles[grid.x+grid.y*32u];
    let pixel = clamp(0.36*length(fwidth(p))/scene.bed.w,0.018,0.20);
    var cue = false;
    if scene.tip.w>0. {
        let d = scene.tip.xyz-p;
        let foot = d + scene.axis.xyz*clamp(-dot(d,scene.axis.xyz),0.,scene.axis.w);
        cue = dot(foot,foot)<0.15;
    }
    // Transfer some light returned by the underside of a nearby ball. Its
    // projected solid angle simultaneously displaces the room illumination.
    // Limit this to the indirect lobe, never tinting the direct shadow.
    var visibility = array<f32,7>(1.,1.,1.,1.,1.,1.,1.);
    var ambient = 1.;
    var bounce = vec3<f32>(0.);
    var bits = mask;
    var overflow = 32u;
    while bits!=0u || overflow<u32(scene.counts.w) {
        var index = overflow;
        if bits!=0u {
            index = countTrailingZeros(bits);
            bits = bits & (bits-1u);
        } else { overflow++; }
        let ball = scene.balls[index];
        let sphere = ball.sphere;
        let d = (sphere.xyz-p)/sphere.w;
        let dist2 = dot(d,d);
        if dist2 <= 20.*max(1.,d.y*d.y) && sphere.y >= scene.bed.z && sphere.y <= scene.bed.z+(scene.lamp.w-p.y) {
            let dist = sqrt(dist2);
            for (var i=0u; i<7u; i++) {
                visibility[i] *= 1.-sphere_shadow(d,dist,p,scene.strip[i],pixel);
            }
        }
        if dist2 >= 20. { continue; }
        let d2 = max(1.,dist2);
        let occlusion = saturate(dot(n,d)*inverseSqrt(d2)) * (1.-smoothstep(12.,20.,d2)) / d2;
        let average = mix(ball.pigment.rgb,vec3<f32>(.94,.92,.85),select(.07,.47,ball.pigment.w>8.));
        bounce += average * occlusion * smoothstep(1.,1.6,d2);
        ambient *= 1.-0.94*occlusion;
    }
    var lambert = 0.;
    var velvet = 0.;
    let rough = baize.pile.w * orm.g / .89;
    let inv_alpha = 1. / max(rough*rough,.04);
    for (var i=0u; i<7u; i++) {
        let rect = scene.strip[i];
        let delta = strip_delta(p,rect);
        let inv_distance = inverseSqrt(dot(delta,delta));
        let l = delta * inv_distance;
        let response = strip_response(delta,n,rect);
        let nl = saturate(response.y * inv_distance);
        var weight = response.x * visibility[i];
        if cue { weight *= 1.-cue_shadow(p,delta,rect); }
        lambert += weight;
        // Charlie's cloth distribution with Neubelt visibility.
        let nh = saturate(dot(fibre,normalize(l+view)));
        let d = (2.+inv_alpha)*pow(max(1.-nh*nh,0.),.5*inv_alpha);
        velvet += weight * d * .125 / max(nl+nv-nl*nv,0.001);
    }
    let room = room_light(n) + CLOTH*170.*(1.-n.y);
    let grazing = pow(1.-nv,3.) * (0.90+0.10*along);
    // The baked ORM is smoother at cut tips and rougher in hollows. Its
    // mip chain already filters this finer detail independently of the tufts.
    let tips = clamp((.89-orm.g)*16.,-1.,1.);
    let tip_light = 1. + tuft.density*baize.tuft_response.z + tips*baize.tuft_strength*baize.tuft_response.w;
    var fuzz = vec3<f32>(0.019,0.021,0.018)*grazing*tip_light;
    // Match the baked occlusion already applied to the cushion dye.
    @if(VERTEX_COLORS)
    fuzz *= in.color.rgb;
    let indirect = (ambient * room + bounce*vec3<f32>(39.,76.,39.)) * (reflectance+sheen*grazing);
    let direct = scene.lamp.rgb * (lambert*(reflectance+fuzz) + velvet*sheen);
    // The paper receives the same ball shadows, interreflection and cue
    // occlusion as the bed, without the grazing fuzz of the exposed cloth.
    let sheet = (PAPER_DYE*(1.+.05*sweep) + vec3<f32>(.018*paper.y + .009*grazing)) *
        (scene.lamp.rgb*lambert + ambient*room + bounce*vec3<f32>(39.,76.,39.));
    let cloth = (direct + indirect) * min(pbr.diffuse_occlusion,vec3<f32>(orm.r));
    var out: FragmentOutput;
    out.color = main_pass_post_lighting_processing(pbr,vec4<f32>(
        bindings::view.exposure * mix(cloth,sheet,paper.x),1.));
    return out;
}
