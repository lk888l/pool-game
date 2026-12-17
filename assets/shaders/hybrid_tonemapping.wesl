// Inputs are the resolved, exposed HDR scene after bloom and a matching
// single-channel MSAA resolve. Both display transforms work in linear light.
import bevy_render::{view::View, maths::powsafe};
import bevy_core_pipeline::{
    fullscreen_vertex_shader::FullscreenVertexOutput,
    tonemapping::{
        sectional_color_grading, sample_tony_mc_mapface_lut, saturation, screen_space_dither,
    },
};

@group(0) @binding(0) var<uniform> view: View;
@group(0) @binding(1) var hdr_texture: texture_2d<f32>;
@group(0) @binding(2) var coverage: texture_2d<f32>;
// The engine's Tony LUT and filtering sampler occupy slots 3 and 4.
@group(0) @binding(5) var gt7_lut: texture_3d<f32>;
@group(0) @binding(6) var gt7_sampler: sampler;

fn gt7(color: vec3<f32>) -> vec3<f32> {
    // Inverse of the grid in art/bake_gt7.py. Sample exact texel centers.
    let grid = sqrt(sqrt(saturate(color / 128.0)));
    return textureSampleLevel(gt7_lut, gt7_sampler, (grid * 64.0 + 0.5) / 65.0, 0.0).rgb;
}

fn display_transform(color: vec3<f32>, keep: f32) -> vec3<f32> {
    // Only silhouette pixels need two lookups. Explicit LOD is safe in
    // non-uniform control flow and both volumes have one mip.
    if (keep == 1.0) {
        return sample_tony_mc_mapface_lut(color);
    }
    let mapped = gt7(color);
    if (keep == 0.0) {
        return mapped;
    }
    return mix(mapped, sample_tony_mc_mapface_lut(color), keep);
}

@fragment
fn fragment(in: FullscreenVertexOutput) -> @location(0) vec4<f32> {
    let pixel = vec2<i32>(in.position.xy);
    let keep = textureLoad(coverage, pixel, 0).r;
@if(SHOW_COVERAGE) {
    return vec4<f32>(vec3<f32>(keep), 1.0);
} @else {
    let hdr = textureLoad(hdr_texture, pixel, 0);
    var grading = view.color_grading;
    let color = sectional_color_grading(max(hdr.rgb, vec3<f32>(0.0)), &grading);
    var rgb = saturation(display_transform(color, keep), grading.post_saturation);
    // Same dither domain and alpha as Bevy's tonemapping_frag.wesl.
    rgb = powsafe(rgb, 1.0 / 2.2);
    rgb = rgb + screen_space_dither(in.position.xy);
    return vec4<f32>(powsafe(rgb, 2.2), hdr.a);
}
}
