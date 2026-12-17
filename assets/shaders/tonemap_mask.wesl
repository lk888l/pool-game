import bevy_render::view::View;

@group(0) @binding(0) var<uniform> view: View;
@group(0) @binding(1) var<uniform> models: array<mat4x4<f32>, 3>;

@vertex
fn vertex(@location(0) position: vec3<f32>, @builtin(instance_index) instance: u32) -> @builtin(position) vec4<f32> {
    // Match Bevy's mesh and prepass shaders. Combining the matrices first
    // would round differently and break the per-sample Equal depth test.
    let world = models[instance] * vec4(position, 1.0);
    return view.clip_from_world * vec4(world.xyz, 1.0);
}

@fragment
fn fragment() -> @location(0) f32 {
    return 1.0;
}
