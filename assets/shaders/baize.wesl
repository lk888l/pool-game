import bevy_pbr::render::{
    clustered_forward as clusters,
    forward_io::{VertexOutput, FragmentOutput},
    mesh_view_bindings as bindings,
    mesh_view_types::RectLight,
    pbr_fragment::pbr_input_from_standard_material,
    pbr_functions::{apply_pbr_lighting, main_pass_post_lighting_processing},
    pbr_lighting as lighting,
    pbr_types::PbrInput,
};

struct BaizeParams {
    pile: vec4<f32>,
}

@group(constants::MATERIAL_BIND_GROUP) @binding(100)
var<uniform> baize: BaizeParams;

fn hash(p: vec2<f32>) -> f32 {
    let q = fract(p * vec2<f32>(123.34, 456.21));
    let r = q + dot(q, q + 45.32);
    return fract(r.x * r.y);
}

fn brushed_patch(p: vec2<f32>) -> f32 {
    let i = floor(p);
    let f = fract(p);
    let u = f * f * (3.0 - 2.0 * f);
    return mix(mix(hash(i), hash(i + vec2<f32>(1.0, 0.0)), u.x),
               mix(hash(i + vec2<f32>(0.0, 1.0)), hash(i + vec2<f32>(1.0, 1.0)), u.x), u.y) - 0.5;
}

// Charlie microfibre distribution and Neubelt visibility integrated over the
// long axis of each overhead rectangular emitter with 2-point Gauss quadrature
// (zero expensive screen-space raymarch per light).
// https://google.github.io/filament/main/filament.html#materialsystem/clothmodel
fn reflected_pile(light: RectLight, pbr: PbrInput, fibre_normal: vec3<f32>) -> vec3<f32> {
    let to_centre = light.position - pbr.world_position.xyz;
    let emission_normal = cross(light.up, light.right);
    let cos_area = dot(emission_normal, -to_centre);
    if cos_area <= 0.0 { return vec3<f32>(0.0); }
    let nv = max(dot(pbr.N, pbr.V), 0.001);
    let inv_alpha = 1.0 / (baize.pile.w * baize.pile.w);
    let dx = light.right * (light.width * 0.28867513);
    var integral = 0.0;
    for (var i = 0u; i < 2u; i++) {
        let offset = select(-dx, dx, i == 1u);
        let ray = to_centre + offset;
        let r2 = max(dot(ray, ray), 0.0001);
        let inv_r = inverseSqrt(r2);
        let l = ray * inv_r;
        let nl = saturate(dot(pbr.N, l));
        let h = (l + pbr.V) / max(length(l + pbr.V), 0.0001);
        let nh = saturate(dot(fibre_normal, h));
        let distribution = (2.0 + inv_alpha) * pow(max(1.0 - nh * nh, 0.0), 0.5 * inv_alpha) / 6.2831853;
        let visibility = 0.25 / max(nl + nv - nl * nv, 0.001);
        integral += distribution * visibility * nl * cos_area * inv_r / r2;
    }
    let falloff = lighting::getRangeFalloff(dot(to_centre, to_centre), 1.0 / (light.range * light.range));
    return light.color.rgb * (light.width * light.height * 0.5 * integral * falloff);
}

@fragment
fn fragment(in: VertexOutput, @builtin(front_facing) is_front: bool) -> FragmentOutput {
    var pbr = pbr_input_from_standard_material(in, is_front);
    // +U follows the brush on the bed and the length of each strip of cushion cloth.
    let t = normalize(in.world_tangent.xyz);
    let brush = brushed_patch(in.uv * vec2<f32>(1.8, 11.5));
    let lay = baize.pile.x + brush * 0.065;
    let fibre_normal = normalize(pbr.N + t * lay);
    let along = dot(pbr.V, t);
    let dye = pbr.material.base_color.rgb * vec3<f32>(0.62, 1.10, 0.53);
    let sheen_tint = mix(dye, sqrt(dye), 0.22) * baize.pile.z;
    let diffuse = dye * (1.0 + baize.pile.y * along + brush * 0.030);
    pbr.material.base_color = vec4<f32>(diffuse * (1.0 - max(sheen_tint.g, sheen_tint.r)), 1.0);

    var radiance = vec3<f32>(0.0);
    @if(AREA_LIGHT_LUTS) {
        @if(AVAILABLE_STORAGE_BUFFER_BINDINGS__GE_3) {
            let view_z = (bindings::view.view_from_world * pbr.world_position).z;
            let cluster = clusters::view_fragment_cluster_index(pbr.frag_coord.xy, view_z, pbr.is_orthographic);
            let ranges = clusters::unpack_clusterable_object_index_ranges(cluster);
            for (var i = ranges.first_rect_light_index_offset; i < ranges.first_reflection_probe_index_offset; i++) {
                let light = lighting::unpack_clustered_rect_light(clusters::get_clusterable_object_id(i));
                radiance += reflected_pile(light, pbr, fibre_normal);
            }
        } @else {
            for (var i = 0u; i < bindings::lights.n_rect_lights; i++) {
                radiance += reflected_pile(bindings::lights.rect_lights[i], pbr, fibre_normal);
            }
        }
    }

    var out: FragmentOutput;
    let base = apply_pbr_lighting(pbr);
    out.color = vec4<f32>(base.rgb + bindings::view.exposure * radiance * sheen_tint * pbr.diffuse_occlusion, base.a);
    out.color = main_pass_post_lighting_processing(pbr, out.color);
    return out;
}
