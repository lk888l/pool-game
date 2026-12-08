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

struct ResinBallParams {
    // xyz: emerald cloth bounce color (linear), w: bounce radiance strength (cd/m^2)
    cloth_bounce_and_strength: vec4<f32>,
    // x: bed height (m), y: ball radius (m), z: subsurface rim strength (cd/m^2), w: luminaire height (m)
    ball_metrics: vec4<f32>,
}

@group(constants::MATERIAL_BIND_GROUP) @binding(100)
var<uniform> resin: ResinBallParams;

fn overhead_lamp_factor(world_pos: vec3<f32>, lamp_y: f32) -> f32 {
    let closest_x = clamp(world_pos.x, -0.96, 0.96);
    var irr = 0.0;
    for (var i = 0; i < 2; i = i + 1) {
        let lz = select(0.17, -0.17, i == 0);
        let d = vec3<f32>(closest_x, lamp_y, lz) - world_pos;
        let dist2 = max(dot(d, d), 0.35);
        irr += 1.0 / dist2;
    }
    return irr;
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

    let bed_y = resin.ball_metrics.x;
    let radius = max(resin.ball_metrics.y, 0.02);
    let sss_strength = resin.ball_metrics.z;
    let lamp_y = resin.ball_metrics.w;

    // 1. Ultra-smooth cast phenolic resin polish variation (preserves razor-sharp
    // ShootersPool reflections of the twin overhead tournament luminaire).
    let polish_wave = sin(in.uv.x * 37.7 + in.uv.y * 25.1) * cos(in.uv.x * 18.8 - in.uv.y * 44.0);
    pbr_input.material.perceptual_roughness = clamp(
        pbr_input.material.perceptual_roughness + polish_wave * 0.0020,
        0.018,
        0.055,
    );

    // 2. Near-field emerald baize bounce on the lower hemisphere of the ball,
    // darkening cleanly into the contact cavity directly beneath the ball so it
    // sits solidly grounded on the worsted cloth.
    let height_above_bed = wp.y - bed_y;
    let above_bed_mask = smoothstep(-0.016, 0.005, height_above_bed);
    let proximity = exp(-max(height_above_bed, 0.0) / (radius * 2.15));
    let cloth_hemi = saturate(-N.y * 0.92 + 0.18);
    let contact_cavity = smoothstep(0.0, radius * 0.36, height_above_bed);
    let lamp_irr = overhead_lamp_factor(wp, lamp_y);

    // Deepen base occlusion slightly right inside the bottom contact crevice
    let bed_ao = mix(0.55, 1.0, smoothstep(0.0, radius * 0.42, height_above_bed) * above_bed_mask + (1.0 - above_bed_mask));
    pbr_input.diffuse_occlusion *= bed_ao;

    let albedo = pbr_input.material.base_color.rgb;
    let bounce_color = resin.cloth_bounce_and_strength.rgb * mix(albedo, vec3<f32>(0.50), 0.14);
    let bounce_radiance = bounce_color
        * (cloth_hemi * proximity * contact_cavity * above_bed_mask * lamp_irr * resin.cloth_bounce_and_strength.w);

    // 3. Subtle phenolic resin subsurface warmth around the grazing terminator
    let to_lamp = normalize(vec3<f32>(clamp(wp.x, -0.96, 0.96), lamp_y, 0.0) - wp);
    let wrap_lit = saturate((dot(N, to_lamp) + 0.30) / 1.30);
    let rim = pow(1.0 - ndotv, 3.2);
    let sss_tint = albedo * vec3<f32>(1.12, 0.95, 0.78);
    let sss_radiance = sss_tint * (wrap_lit * rim * lamp_irr * sss_strength * above_bed_mask);

    let extra_radiance = bounce_radiance + sss_radiance;

    // Bevy attenuates emissive by (1.0 - clearcoat * clearcoat_fresnel),
    // keeping cloth bounce and subsurface scatter physically beneath the glossy lacquer.
    @if(PREPASS_PIPELINE) {
        pbr_input.material.emissive = vec4<f32>(
            pbr_input.material.emissive.rgb + extra_radiance * view.exposure,
            0.0,
        );
    } @else {
        pbr_input.material.emissive = vec4<f32>(
            pbr_input.material.emissive.rgb + extra_radiance,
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
