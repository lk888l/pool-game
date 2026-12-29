import bevy_pbr::render::{
    forward_io::{VertexOutput, FragmentOutput},
    mesh_view_bindings as bindings,
    pbr_fragment::pbr_input_from_standard_material,
    pbr_functions::main_pass_post_lighting_processing,
};
import package::shaders::table_light::{scene, DYE, CLOTH, strip_response, strip_delta, chalk_mark, room_light, paper_mask, PAPER_DYE, tile_mask};
import package::shaders::visibility::{sphere_shadow, cue_shadow};
import package::shaders::radiance::{bed_bounce, diffuse_pigment};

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
    lay_delta: vec2<f32>,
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
    let group = cluster * tuft_visibility(span * scale);
    let density = clamp(fine + 1.1 * group, -1., 1.);

    // A fresh brush leaves a common grain, with short runs of tips lying
    // the other way. Warp 16 x 2 mm runs with a softer 60 x 8 mm pass.
    // Only filter the response: the pattern stays fixed in the metre UVs.
    let pass_scale = vec2<f32>(.10,.15);
    let run_scale = vec2<f32>(.375,.60);
    let drift = brushed_patch(lattice * (cell * pass_scale) + vec2<f32>(7.1,43.7));
    let run = brushed_patch(transpose(lattice) * (cell * run_scale + vec2<f32>(0.,1.25*drift)));
    let stroke = drift * tuft_visibility(span * pass_scale);
    let variation = 1.3 * stroke + 3. * run * tuft_visibility(span * run_scale) + 1.4 * group;
    // Relative to the brushed slope, -2 reverses it and +1 doubles it.
    let lay_delta = vec2<f32>(clamp(variation, -2., 1.), .48 * stroke - .22 * group);
    return Tuft(density * baize.tuft_strength, bend * baize.tuft_size_m.y * baize.tuft_strength,
                lay_delta * baize.tuft_strength);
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
    let b = cross(in.world_normal,t) * in.world_tangent.w;
    let tilt = t * tuft.lay_delta.x + b * tuft.lay_delta.y;
    let view = pbr.V;
    let nv = clamp(dot(n,view),0.001,1.);
    let along = dot(view,t);
    let view_tilt = dot(view,tilt);
    let lay = baize.pile.x + tuft.density*baize.tuft_response.x;
    let fibre = normalize(n + t*lay + tilt*baize.pile.x);
    // Mix chalk into the dyed fibres before lighting. Ball contact and
    // the cue shadow now cross the string without a bright overlay.
    let bed = select(0.,1.,abs(p.y-scene.bed.z)<0.00005 && in.world_normal.y>.9);
    let width = .5*fwidth(p.xz);
    let mark = chalk_mark(p.xz,width) * bed;
    let paper = paper_mask(p.xz,max(width.x,width.y)) * bed;
    let dye = mix(pbr.material.base_color.rgb * DYE,vec3<f32>(0.76,0.80,0.70),mark);
    let sheen = mix(dye,sqrt(dye),0.22) * baize.pile.z;
    // The roots retain the overall grain. Only the tips fully follow the local lay.
    let nap = 1. + baize.pile.y*(along+.56*view_tilt);
    let reflectance = dye * nap * (1.+tuft.density*baize.tuft_response.y) * (1.-max(sheen.g,sheen.r));

    let mask = tile_mask(p.xz);
    let pixel = clamp(0.36*length(fwidth(p))/scene.bed.w,0.018,0.20);
    var cue = false;
    if scene.tip.w>0. {
        let d = scene.tip.xyz-p;
        let foot = d + scene.axis.xyz*clamp(-dot(d,scene.axis.xyz),0.,scene.axis.w);
        cue = dot(foot,foot)<0.15;
    }
    // The cache is flat. Keep the curved cushions and the narrow vertical
    // cut in the slate in the local tangent frame. Evaluate sharp shadow
    // edges and the fibres at native resolution on both surfaces.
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
        if bed>0. || dist2 >= 20. { continue; }
        let d2 = max(1.,dist2);
        let occlusion = saturate(dot(n,d)*inverseSqrt(d2)) * (1.-smoothstep(12.,20.,d2)) / d2;
        let average = diffuse_pigment(ball,-d*inverseSqrt(d2));
        bounce += average * occlusion * smoothstep(1.,1.6,d2)*vec3<f32>(39.,76.,39.);
        ambient *= 1.-0.94*occlusion;
    }
    if bed>0. {
        let cached = bed_bounce(p.xz);
        bounce = cached.rgb;
        ambient = cached.a;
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
    var fuzz = vec3<f32>(0.019,0.021,0.018)*grazing*tip_light*(1.+.10*view_tilt);
    // Match the baked occlusion already applied to the cushion dye.
    @if(VERTEX_COLORS)
    fuzz *= in.color.rgb;
    let indirect = (ambient * room + bounce) * (reflectance+sheen*grazing) + bounce*fuzz;
    let direct = scene.lamp.rgb * (lambert*(reflectance+fuzz) + velvet*sheen);
    var cloth = (direct + indirect) * min(pbr.diffuse_occlusion,vec3<f32>(orm.r));
    // The paper receives the same ball shadows, interreflection and cue
    // occlusion as the bed, without the grazing fuzz of the exposed cloth.
    if paper.x > 0. {
        let sweep = brushed_patch(p.xz * vec2<f32>(1.65,9.2)+vec2<f32>(0.72,3.1));
        let sheet = (PAPER_DYE*(1.+.05*sweep) + vec3<f32>(.018*paper.y + .009*grazing)) *
            (scene.lamp.rgb*lambert + ambient*room + bounce);
        cloth = mix(cloth,sheet,paper.x);
    }
    var out: FragmentOutput;
    out.color = main_pass_post_lighting_processing(pbr,vec4<f32>(bindings::view.exposure*cloth,1.));
    return out;
}
