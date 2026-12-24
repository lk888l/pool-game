@if(PREPASS_PIPELINE)
import bevy_pbr::prepass::io::{Vertex, VertexOutput, decompress_vertex};
@else
import bevy_pbr::render::forward_io::{Vertex, VertexOutput, decompress_vertex};
import bevy_pbr::render::{mesh_functions, view_transformations::position_world_to_clip};

// First row is (bed, neck height relative to bed, ball radius, count).
// Subsequent rows are the same interpolated centres used for the ball meshes.
@group(constants::MATERIAL_BIND_GROUP) @binding(100)
var<storage, read> contact: array<vec4<f32>>;

fn direction(v: vec3<f32>) -> vec3<f32> {
    let d = length(v);
    if d == 0. { return vec3<f32>(0.); }
    return v * (1. / d);
}

@vertex
fn vertex(raw: Vertex) -> VertexOutput {
    let v = decompress_vertex(raw, raw.instance_index);
    let p = v.position;
    var at = p;
    @if(VERTEX_COLORS)
    var color = v.color;
    let net = contact[0];
    let r = net.z;
    let t = saturate((p.y-net.x)/net.y);
    for (var i = 0u; i < u32(net.w); i++) {
        let centre = contact[1u+i].xyz;
        let delta = p - centre;
        let proximity = max(1. - length(delta)/(r*2.4), 0.);
        let weight = 4.*t*(1.-t)*proximity*proximity;
        let side = direction(vec3<f32>(delta.x, 0., delta.z));
        at += (side*.68 - vec3<f32>(0., .50, 0.))*(r*weight);
        let gap = at - centre;
        if dot(gap,gap) < r*r { at = centre + direction(gap)*(r*1.002); }
        @if(VERTEX_COLORS) {
            // Contact occlusion uses the rest positions, as does the falloff.
            let d = dot(delta,delta)/(r*r);
            let ao = .32 + .68*saturate((d-1.)/2.7);
            color = vec4<f32>(color.rgb*ao, color.a);
        }
    }
    // Depth and colour must use exactly the same deformed position.
    var out: VertexOutput;
    let model = mesh_functions::get_world_from_local(raw.instance_index);
    out.world_position = mesh_functions::mesh_position_local_to_world(model, vec4<f32>(at, 1.));
    out.position = position_world_to_clip(out.world_position.xyz);
    @if(!PREPASS_PIPELINE || NORMAL_PREPASS_OR_DEFERRED_PREPASS)
    out.world_normal = mesh_functions::mesh_normal_local_to_world(v.normal, raw.instance_index);
    @if(VERTEX_COLORS)
    out.color = color;
    @if(VERTEX_OUTPUT_INSTANCE_INDEX)
    out.instance_index = raw.instance_index;
    return out;
}
