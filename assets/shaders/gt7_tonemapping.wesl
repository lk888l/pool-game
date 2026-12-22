// Exposed HDR scene after bloom and the matching MSAA table coverage.
import bevy_render::{view::View, maths::powsafe};
import bevy_core_pipeline::{
    fullscreen_vertex_shader::FullscreenVertexOutput,
    tonemapping::{sectional_color_grading, saturation, screen_space_dither},
};

@group(0) @binding(0) var<uniform> view: View;
@group(0) @binding(1) var hdr_texture: texture_2d<f32>;
@group(0) @binding(2) var coverage: texture_2d<f32>;
@group(0) @binding(3) var gt7_lut: texture_3d<f32>;
@group(0) @binding(4) var gt7_sampler: sampler;

// Calibrate in linear HDR while the cloth's weak red and blue channels
// still carry detail. Fit the table swatches from tools/visual_qa/gt7.py.
// Channel differences vanish on neutral light and preserve the GT7 grey ramp.
fn table_grade(color: vec3<f32>) -> vec3<f32> {
    let green = max(color.g - color.r, 0.0);
    let red = max(color.r - color.g, 0.0);

    // The cushion face is several stops darker than the brushed playing bed.
    let shade = saturate(1.0 - 3.8 * color.g);
    let cloth = vec3<f32>(0.0921, -0.057, 0.0487)
        + vec3<f32>(-0.015, -0.289, -0.022) * clamp(color.g, 0.08, 0.50)
        + vec3<f32>(-0.15, 0.10, 0.074) * min(color.r, 0.22)
        + vec3<f32>(0.003, -0.010, 0.017) * shade * shade;

    // Keep the deep mahogany and its much less saturated clearcoat distinct.
    let dark = saturate(1.0 - 14.0 * color.r);
    let gloss = smoothstep(0.16, 0.41, min(color.r, 2.0 * min(color.g, color.b)));
    let chroma = red / max(color.r, 0.001);
    let timber = vec3<f32>(-0.147, 0.010, 0.003)
        + vec3<f32>(-0.093, 0.021, 0.017) * chroma
        + vec3<f32>(-0.205, 0.018, 0.010) * dark * dark
        - vec3<f32>(0.17, 0.070, 0.055) * gloss;

    // Bound the correction for warm bounce and cool window reflections by
    // the weaker channel, including where the MSAA resolve mixes in a ball.
    let base = min(color.r, color.g);
    let warm = max(base - color.b, 0.0);
    let cool = clamp(color.b - color.g, 0.0, 0.5 * base);
    let reflection = vec3<f32>(0.0, 0.0, 0.11) * warm - vec3<f32>(0.08, 0.09, 0.37) * cool;
    return color + green * cloth + red * timber + reflection;
}

fn gt7(color: vec3<f32>) -> vec3<f32> {
    // Inverse of the grid in art/bake_gt7.py. Sample exact texel centers.
    let grid = sqrt(sqrt(saturate(color / 128.0)));
    return textureSampleLevel(gt7_lut, gt7_sampler, (grid * 64.0 + 0.5) / 65.0, 0.0).rgb;
}

fn map_scene(color: vec3<f32>, table: f32) -> vec3<f32> {
    if (table == 0.0) {
        return gt7(color);
    }
    let calibrated = gt7(table_grade(color));
    if (table == 1.0) {
        return calibrated;
    }
    // Only MSAA silhouettes sample the same GT7 volume twice. Mix in linear
    // display light so the nonlinear transform doesn't change edge coverage.
    return mix(gt7(color), calibrated, table);
}

@fragment
fn fragment(in: FullscreenVertexOutput) -> @location(0) vec4<f32> {
    let pixel = vec2<i32>(in.position.xy);
    let table = textureLoad(coverage, pixel, 0).r;
@if(SHOW_COVERAGE) {
    return vec4<f32>(vec3<f32>(table), 1.0);
} @else {
    let hdr = textureLoad(hdr_texture, pixel, 0);
    var grading = view.color_grading;
    let color = sectional_color_grading(max(hdr.rgb, vec3<f32>(0.0)), &grading);
    let mapped = map_scene(color, table);
    var rgb = saturation(mapped, grading.post_saturation);
    // Same dither domain and alpha as Bevy's tonemapping_frag.wesl.
    rgb = powsafe(rgb, 1.0 / 2.2);
    rgb = rgb + screen_space_dither(in.position.xy);
    return vec4<f32>(powsafe(rgb, 2.2), hdr.a);
}
}
