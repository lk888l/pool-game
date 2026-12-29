import bevy_pbr::render::{
    forward_io::{VertexOutput, FragmentOutput},
    pbr_fragment::pbr_input_from_standard_material,
    pbr_functions::{apply_pbr_lighting, main_pass_post_lighting_processing},
};

struct CueFinish {
    roughness_floor: f32,
    grazing_reflection: f32,
}

@group(constants::MATERIAL_BIND_GROUP) @binding(100)
var<uniform> finish: CueFinish;

@fragment
fn fragment(in: VertexOutput, @builtin(front_facing) is_front: bool) -> FragmentOutput {
    var pbr = pbr_input_from_standard_material(in, is_front);

    // Remap in GGX alpha space. A hard minimum would flatten the grain in
    // the ORM map, whose material multiplier is already 1 on both shafts.
    let r = pbr.material.perceptual_roughness;
    let floor_alpha = finish.roughness_floor * finish.roughness_floor;
    pbr.material.perceptual_roughness = sqrt(mix(floor_alpha, 1., r * r));

    // Use the geometric normal for the fade so the fine weave cannot make
    // adjacent pixels switch between strong and weak window reflections.
    let nv = saturate(dot(normalize(pbr.world_normal), pbr.V));
    let facing = smoothstep(.05, .65, nv);
    let room = mix(finish.grazing_reflection, 1., facing);

    // The LTC lights also spread across a satin shaft at grazing incidence.
    // For opaque dielectrics the PBR result is linear in diffuse pigment:
    // k * light(pigment / k) preserves diffuse and scales specular by k.
    // Compensate the room term separately, and leave coloured metal F0 alone.
    let k = select(mix(.40, 1., facing), 1., pbr.material.metallic > 0.);
    var surface = pbr;
    let pigment = pbr.material.base_color;
    surface.material.base_color = vec4<f32>(pigment.rgb / k, pigment.a);
    surface.specular_occlusion *= room / k;
    let lit = apply_pbr_lighting(surface);

    var out: FragmentOutput;
    out.color = main_pass_post_lighting_processing(pbr, vec4<f32>(lit.rgb * k, lit.a));
    return out;
}
