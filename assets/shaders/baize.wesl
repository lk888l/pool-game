import bevy_pbr::render::{
    pbr_fragment::pbr_input_from_standard_material,
    pbr_functions::alpha_discard,
    mesh_view_bindings::view,
};

@if(PREPASS_PIPELINE)
import bevy_pbr::{
    prepass::io::{VertexOutput, FragmentOutput},
    deferred::functions::deferred_output,
};
@else
import bevy_pbr::render::{
    forward_io::{VertexOutput, FragmentOutput},
    pbr_functions::{apply_pbr_lighting, main_pass_post_lighting_processing},
    pbr_types::STANDARD_MATERIAL_FLAGS_UNLIT_BIT,
};

struct BaizeParams {
    // xyz: velvet sheen tint (linear), w: sheen radiance strength (cd/m^2)
    sheen_tint_and_strength: vec4<f32>,
    // x: bed height (m), y: half length (m), z: half width (m), w: chalk wear strength
    table_metrics: vec4<f32>,
    // x: nap direction X (+1 = toward foot), y: macro variation strength, z: cushion factor, w: luminaire height
    nap_and_lamp: vec4<f32>,
}

@group(constants::MATERIAL_BIND_GROUP) @binding(100)
var<uniform> baize: BaizeParams;

fn hash21(p: vec2<f32>) -> f32 {
    let q = fract(p * vec2<f32>(123.34, 456.21));
    let r = q + dot(q, q + 45.32);
    return fract(r.x * r.y);
}

fn value_noise(p: vec2<f32>) -> f32 {
    let i = floor(p);
    let f = fract(p);
    let u = f * f * (3.0 - 2.0 * f);
    let a = hash21(i + vec2<f32>(0.0, 0.0));
    let b = hash21(i + vec2<f32>(1.0, 0.0));
    let c = hash21(i + vec2<f32>(0.0, 1.0));
    let d = hash21(i + vec2<f32>(1.0, 1.0));
    return mix(mix(a, b, u.x), mix(c, d, u.x), u.y);
}

fn fbm2(p: vec2<f32>) -> f32 {
    let n0 = value_noise(p);
    let n1 = value_noise(p * 2.13 + vec2<f32>(17.4, 9.2));
    return n0 * 0.65 + n1 * 0.35;
}

// Jimenez et al. (2016) multi-bounce colored AO approximation:
// preserves rich luminous Liber Win 8848 wool inter-reflection inside micro-fibers.
fn multi_bounce_ao(ao: f32, albedo: vec3<f32>) -> vec3<f32> {
    let a = 2.0404 * albedo - 0.3324;
    let b = -4.7951 * albedo + 0.6417;
    let c = 2.7552 * albedo + 0.6903;
    return max(vec3<f32>(ao), ao * (ao * (ao * a + b) + c));
}

// Analytic irradiance approximation from the twin overhead luminaire bars
// (x in [-0.96, 0.96], z = +/-0.17, y = luminaire_height).
fn overhead_lamp_irradiance(world_pos: vec3<f32>, normal: vec3<f32>, lamp_y: f32) -> f32 {
    let closest_x = clamp(world_pos.x, -0.96, 0.96);
    var irr = 0.0;
    for (var i = 0; i < 2; i = i + 1) {
        let lz = select(0.17, -0.17, i == 0);
        let to_lamp = vec3<f32>(closest_x, lamp_y, lz) - world_pos;
        let dist2 = max(dot(to_lamp, to_lamp), 0.25);
        let l_dir = to_lamp * inverseSqrt(dist2);
        let ndotl = max(dot(normal, l_dir), 0.0);
        let down_cos = saturate(-l_dir.y);
        irr += ndotl * pow(down_cos, 0.65) / dist2;
    }
    return irr;
}

// Charlie-inspired grazing micro-fiber sheen (Estevez & Kulla 2017) for sheared Merino wool.
fn wool_sheen_lobe(ndotv: f32, roughness: f32) -> f32 {
    let inv_r = 1.0 / max(roughness, 0.18);
    let sin2h = max(1.0 - ndotv * ndotv, 0.0);
    let graz = pow(sin2h, 0.5 * inv_r);
    return (2.0 + inv_r) * graz / 6.2831853;
}

@fragment
fn fragment(
    vertex_output: VertexOutput,
    @builtin(front_facing) is_front: bool,
) -> FragmentOutput {
    var in = vertex_output;
    var pbr_input = pbr_input_from_standard_material(in, is_front);

    pbr_input.material.base_color = alpha_discard(
        pbr_input.material.flags,
        pbr_input.material.alpha_cutoff,
        pbr_input.material.base_color,
    );

    let wp = in.world_position.xyz;
    let N = normalize(pbr_input.N);
    let V = normalize(pbr_input.V);
    let ndotv = saturate(dot(N, V));

    let half_len = max(baize.table_metrics.y, 0.5);
    let half_wid = max(baize.table_metrics.z, 0.3);
    let nap_dir_x = baize.nap_and_lamp.x;
    let macro_amp = baize.nap_and_lamp.y;
    let is_cushion = baize.nap_and_lamp.z;
    let lamp_y = baize.nap_and_lamp.w;

    // 1. World-space non-repeating ironed & brushed Merino wool nap variation
    //    (Liber Win 8848 顺毛台呢: gentle elongated brushing flow along X)
    let macro_n = fbm2(wp.xz * 1.85 + vec2<f32>(3.1, 7.7)) - 0.5;
    let brush_lane = fbm2(vec2<f32>(wp.x * 0.55, wp.z * 4.2) + vec2<f32>(5.2, 2.8)) - 0.5;
    let fine_n = value_noise(vec2<f32>(wp.x * 3.8, wp.z * 14.0) + vec2<f32>(9.3, 1.7)) - 0.5;

    // Directional napped Merino wool optical anisotropy (顺毛亮泽、逆毛深沉):
    // Subtle, photorealistic directional luster without crushing dark angles into neon saturation.
    let v_horiz = normalize(vec2<f32>(V.x, V.z) + vec2<f32>(1e-5, 0.0));
    let nap_align = v_horiz.x * nap_dir_x;
    let grazing_weight = 1.0 - ndotv * 0.45;
    let nap_shade = 1.0 + nap_align * 0.048 * grazing_weight;
    let nap_chroma = vec3<f32>(
        1.0 + nap_align * 0.016 * grazing_weight,
        1.0 + nap_align * 0.006 * grazing_weight,
        1.0 - nap_align * 0.008 * grazing_weight,
    );
    let macro_shade = 1.0 + (macro_n * 0.036 + brush_lane * 0.024 + fine_n * 0.012) * macro_amp;

    // 2. Subtle championship play-lane, break-spot & foot-spot chalk micro-dusting
    let bed_mask = 1.0 - is_cushion;
    let baulk_x = -half_len * 0.5;
    let foot_x = half_len * 0.5;
    let d_break = length((wp.xz - vec2<f32>(baulk_x, 0.0)) * vec2<f32>(1.0, 1.35));
    let d_foot = length((wp.xz - vec2<f32>(foot_x, 0.0)) * vec2<f32>(1.0, 1.25));
    let d_lane = abs(wp.z) / max(half_wid * 0.50, 0.2);
    let wear_noise = fbm2(wp.xz * 4.6 + vec2<f32>(11.3, 4.1));
    let speck_noise = smoothstep(0.86, 0.99, value_noise(wp.xz * 44.0 + vec2<f32>(4.7, 19.3)));
    let chalk_zone = (
        exp(-d_break * d_break * 9.5) * 0.52
        + exp(-d_foot * d_foot * 12.0) * 0.38
        + exp(-d_lane * d_lane * 1.9) * 0.18
    ) * (smoothstep(0.32, 0.86, wear_noise) + speck_noise * 0.28) * baize.table_metrics.w * bed_mask;

    // Subtle powdery light-chalk micro-dusting (restrained so fresh 8848 green stays clean)
    let chalk_tint = vec3<f32>(0.095, 0.175, 0.145);
    var albedo = pbr_input.material.base_color.rgb * (nap_shade * macro_shade) * nap_chroma;
    albedo = mix(albedo, chalk_tint, clamp(chalk_zone * 0.064, 0.0, 0.034));

    // Gentle chromatic multi-bounce AO shift (preserves natural wool tone inside micro-fibers)
    let scalar_ao = clamp(pbr_input.diffuse_occlusion.r, 0.08, 1.0);
    let mb_ao = multi_bounce_ao(scalar_ao, albedo);
    let chroma_lift = clamp(mb_ao / vec3<f32>(scalar_ao), vec3<f32>(0.97), vec3<f32>(1.16));
    albedo *= chroma_lift;

    pbr_input.material.base_color = vec4<f32>(albedo, pbr_input.material.base_color.a);
    // Keep Merino wool baize authentically matte velvet (0.86..0.97) — zero waxy plastic sheen.
    pbr_input.material.perceptual_roughness = clamp(
        pbr_input.material.perceptual_roughness + macro_n * 0.018 + chalk_zone * 0.030,
        0.86,
        0.97,
    );

    // 3. Sheared Merino wool grazing velvet halo (soft velvety microfiber scatter)
    let lamp_irr = overhead_lamp_irradiance(wp, N, lamp_y);
    let grazing = min(wool_sheen_lobe(ndotv, 0.72), 0.65);
    let cushion_boost = mix(1.0, 1.12, is_cushion);
    let nap_sheen_mod = 1.0 + nap_align * 0.16;
    let sheen_color = mix(albedo * 1.22, baize.sheen_tint_and_strength.rgb, 0.42);
    let sheen_radiance = sheen_color
        * (grazing * lamp_irr * baize.sheen_tint_and_strength.w * cushion_boost * nap_sheen_mod * scalar_ao);

    @if(PREPASS_PIPELINE) {
        pbr_input.material.emissive = vec4<f32>(
            pbr_input.material.emissive.rgb + sheen_radiance * view.exposure,
            0.0,
        );
    } @else {
        pbr_input.material.emissive = vec4<f32>(
            pbr_input.material.emissive.rgb + sheen_radiance,
            1.0,
        );
    }

    @if(PREPASS_PIPELINE) {
        return deferred_output(in, pbr_input);
    } @else {
        var out: FragmentOutput;
        if (pbr_input.material.flags & STANDARD_MATERIAL_FLAGS_UNLIT_BIT) == 0u {
            out.color = apply_pbr_lighting(pbr_input);
        } else {
            out.color = pbr_input.material.base_color;
        }
        out.color = main_pass_post_lighting_processing(pbr_input, out.color);
        return out;
    }
}
