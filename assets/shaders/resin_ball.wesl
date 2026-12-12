import bevy_pbr::render::{
    clustered_forward as clusters,
    forward_io::{VertexOutput, FragmentOutput},
    mesh_types::MESH_FLAGS_SHADOW_RECEIVER_BIT,
    mesh_view_bindings as bindings,
    mesh_view_types::{POINT_LIGHT_FLAGS_SHADOWS_ENABLED_BIT, RectLight},
    pbr_ambient::ambient_light,
    pbr_fragment::pbr_input_from_standard_material,
    pbr_functions::{calculate_F0_dielectric, main_pass_post_lighting_processing},
    pbr_lighting as lighting,
    shadows::fetch_spot_shadow,
};
@if(ENVIRONMENT_MAP) import bevy_pbr::light_probe::environment_map::compute_radiances;

struct ResinBallParams {
    ball_metrics: vec2<f32>, // bed Y, radius (m)
    bed_half_extents: vec2<f32>,
    markings: vec4<f32>,
    nearby: array<vec4<f32>, 4>,
    pigments: array<vec4<f32>, 4>,
}

@group(constants::MATERIAL_BIND_GROUP) @binding(100)
var<uniform> resin: ResinBallParams;
@group(constants::MATERIAL_BIND_GROUP) @binding(101)
var room_specular: texture_cube<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(102)
var room_sampler: sampler;
@group(constants::MATERIAL_BIND_GROUP) @binding(103)
var room_diffuse: texture_cube<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(104)
var numerals: texture_2d<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(105)
var numeral_sampler: sampler;

const LUMA = vec3<f32>(0.2126, 0.7152, 0.0722);
// Dyed cloth mean, matching the tint in baize.wesl.
const CLOTH_ALBEDO = vec3<f32>(0.0043, 0.1782, 0.0123);
const UP = vec3<f32>(0.0, 1.0, 0.0);

struct ReflectionRay {
    dir: vec3<f32>,
    dx: vec3<f32>, dy: vec3<f32>,
    origin_dx: vec3<f32>, origin_dy: vec3<f32>,
    alpha: f32,
}

// In the smooth limit an emitter edge is a half-plane through the ray origin.
// The projected GGX slope CDF is (1 + x/sqrt(x² + a²))/2. Its mean over a
// pixel-wide interval [x-w,x+w] has this cancellation-free closed form.
fn edge_coverage(edge: vec3<f32>, origin_shift: vec2<f32>, ray: ReflectionRay) -> f32 {
    let x = dot(ray.dir, edge);
    let w = 0.5 * dot(abs(vec2(dot(ray.dx, edge), dot(ray.dy, edge)) + origin_shift), vec2<f32>(1.0));
    let a = 2.0 * ray.alpha * length(edge);
    return 0.5 + x / max(length(vec2(x - w, a)) + length(vec2(x + w, a)), 1e-8);
}

fn strip_coverage(axis: vec3<f32>, half_size: f32, front: vec3<f32>, offset: vec3<f32>, ray: ReflectionRay) -> f32 {
    let mid = dot(offset, front) * axis - dot(offset, axis) * front;
    let shift = dot(ray.dir, axis) * front - dot(ray.dir, front) * axis;
    let origin_shift = vec2(dot(ray.origin_dx, shift), dot(ray.origin_dy, shift));
    // Difference, not product: a strip narrower than one pixel keeps its energy.
    return saturate(edge_coverage(mid - half_size * front, origin_shift, ray)
                  - edge_coverage(mid + half_size * front, origin_shift, ray));
}

fn rect_coverage(offset: vec3<f32>, u: vec3<f32>, v: vec3<f32>, half_size: vec2<f32>, ray: ReflectionRay) -> f32 {
    let front = cross(v, u);
    if dot(offset, front) <= 0.0 || dot(ray.dir, front) >= 0.0 { return 0.0; }
    return strip_coverage(u, half_size.x, front, offset, ray) * strip_coverage(v, half_size.y, front, offset, ray);
}

struct FixtureHit {
    diffuser: f32,
    trim: f32,
    silhouette: f32,
}

// The two long opal rails frame five crossbars, just as in the visible lamp.
// Evaluate in world space. The apparent curve and spacing then change with
// position, eye height and ball radius, independently of the rotating pigment.
fn trace_fixture(offset: vec3<f32>, ray: ReflectionRay) -> FixtureHit {
    let x = vec3<f32>(1,0,0);
    let z = vec3<f32>(0,0,-1);
    let rail = vec2<f32>(1.14, 0.014);
    let bar = vec2<f32>(0.020, 0.40);
    var area = 0.0;
    var shell = 0.0;
    for (var i = -1; i <= 1; i += 2) {
        let p = offset + f32(i) * 0.63 * z;
        area += rect_coverage(p, x, z, rail, ray);
        shell += rect_coverage(p, x, z, vec2<f32>(1.17, 0.0425), ray);
    }
    for (var i = -2; i <= 2; i++) {
        let p = offset + f32(i) * 0.50 * x;
        area += rect_coverage(p, x, z, bar, ray);
        shell += rect_coverage(p, x, z, vec2<f32>(0.0505, 0.59), ray);
    }
    return FixtureHit(saturate(area), max(shell - area, 0.0), saturate(shell));
}

fn ink_at(uv: vec2<f32>, base: vec3<f32>) -> vec3<f32> {
    let number = resin.markings.x;
    // Bevy's UV sphere has its poles along local Z. Project each opposing
    // medallion on a tangent disc, reversing the horizontal axis on the back.
    let lon = uv.x * 6.2831853;
    let lat = (0.5 - uv.y) * 3.14159265;
    let local = vec3<f32>(cos(lon)*cos(lat), sin(lon)*cos(lat), sin(lat));
    let disk = vec2<f32>(-local.z * sign(local.x), local.y);
    let dist = length(disk);
    let feather = clamp(0.56 * fwidth(dist), 0.002, 0.15);
    let stripe_aa = clamp(0.56 * fwidth(local.y), 0.002, 0.15);
    let band = 1.0 - smoothstep(0.56 - stripe_aa, 0.56 + stripe_aa, abs(local.y));
    let ivory = vec3<f32>(0.939,0.922,0.847);
    let body = mix(ivory, base, select(1.0, band, number > 8.0));
    let tile = vec2<f32>(number % 4.0, floor(number * 0.25));
    let coord = clamp(0.5 + disk / 0.69, vec2<f32>(0.01), vec2<f32>(0.99));
    let sdf = (textureSampleLevel(numerals, numeral_sampler, (tile + coord) * 0.25, 0.0).r - 0.5) * 0.5;
    let aa = clamp(0.6 * fwidth(sdf), 0.008, 0.23);
    let letter = (1.0 - smoothstep(-aa, aa, sdf)) * (1.0 - smoothstep(0.301, 0.34, dist));
    let rim = smoothstep(0.337 - feather, 0.337 + feather, dist) -
              smoothstep(0.372 - feather, 0.372 + feather, dist);
    let inlay = mix(ivory, vec3<f32>(0.004, 0.003, 0.003), saturate(max(letter, rim)));
    let pigment = mix(inlay, body, smoothstep(0.418 - feather, 0.418 + feather, dist));
    return select(pigment, base, number < 0.5);
}

struct BedHit {
    position: vec3<f32>,
    coverage: f32,
    visibility: f32,
}

fn distance_to_cushion(xz: vec2<f32>) -> f32 {
    let gap = resin.bed_half_extents - abs(xz);
    return min(gap.x, gap.y);
}

fn trace_bed(p: vec3<f32>, centre: vec3<f32>, radius: f32, ray: ReflectionRay) -> BedHit {
    let bed_y = resin.ball_metrics.x;
    if ray.dir.y >= -0.0001 || p.y <= bed_y { return BedHit(p, 0.0, 0.0); }
    let coverage = rect_coverage(p - vec3<f32>(0, bed_y, 0), vec3<f32>(1, 0, 0), vec3<f32>(0, 0, 1), resin.bed_half_extents, ray);
    let t = (p.y - bed_y) / -ray.dir.y;
    let xz = clamp(p.xz + t * ray.dir.xz, -resin.bed_half_extents, resin.bed_half_extents);
    // Keep the bed reflection up to the cushion, with the two main sources of
    // shadowing on the cloth: the ball's footprint and the overhanging nose.
    let ball_shadow = mix(0.16, 1.0, smoothstep(0.32, 1.9, length(xz - centre.xz) / radius));
    let cushion_shadow = mix(0.52, 1.0, smoothstep(0.0, 0.036, distance_to_cushion(xz)));
    return BedHit(vec3<f32>(xz.x, bed_y, xz.y), coverage, ball_shadow * cushion_shadow);
}

fn rect_corners(light: RectLight) -> array<vec3<f32>, 4> {
    let u = light.right * (0.5 * light.width);
    let v = light.up * (0.5 * light.height);
    let c = light.position;
    return array(c + u - v, c - u - v, c - u + v, c + u + v);
}

// Reflected radiance of a unit-white Lambertian patch. Reuse the same polygon
// integral for the pigment and the much closer patch of cloth seen in reflection.
fn diffuse_rect(light: RectLight, corners: array<vec3<f32>, 4>, p: vec3<f32>, n: vec3<f32>) -> vec3<f32> {
    let delta = p - light.position;
    if dot(delta, cross(light.up, light.right)) <= 0.0 { return vec3<f32>(0.0); }
    let identity = mat3x3<f32>(vec3<f32>(1, 0, 0), vec3<f32>(0, 1, 0), vec3<f32>(0, 0, 1));
    // For the identity transform any non-collinear view defines the same integral.
    let axis = select(vec3<f32>(0, 1, 0), vec3<f32>(1, 0, 0), abs(n.y) > 0.9);
    let integral = lighting::ltc_integrate_quad(n, axis, p, identity, corners);
    let falloff = lighting::getRangeFalloff(dot(delta, delta), 1.0 / max(light.range * light.range, 0.0001));
    return light.color.rgb * (max(integral, 0.0) * falloff);
}

// The ball-only probe has no baked table or ceiling lamps. Project onto the
// room walls so window frames move with a ball instead of sticking to its skin.
// These bounds/origin match art/bake_ball_probe.py, independently of table size.
fn room_direction(p: vec3<f32>, r: vec3<f32>) -> vec3<f32> {
    let box_min = vec3<f32>(-4.6, 0.0, -3.8);
    let box_max = vec3<f32>(4.6, 3.55, 3.8);
    let origin = vec3<f32>(0.0, 0.826575, 0.0);
    let safe_r = select(vec3<f32>(-1.0), vec3<f32>(1.0), r >= vec3<f32>(0.0)) * max(abs(r), vec3<f32>(1e-6));
    let plane = select(box_min, box_max, r >= vec3<f32>(0.0));
    let exit = (plane - clamp(p, box_min + 0.001, box_max - 0.001)) / safe_r;
    let hit = p + r * min(exit.x, min(exit.y, exit.z));
    return (hit - origin) * vec3<f32>(1.0, 1.0, -1.0);
}

@fragment
fn fragment(in: VertexOutput, @builtin(front_facing) is_front: bool) -> FragmentOutput {
    let pbr = pbr_input_from_standard_material(in, is_front);
    let mesh_normal = normalize(pbr.world_normal);
    // Linear RGBA16F preserves sub-degree polish slopes without RGBA8 steps.
    // Inlays share this surface; only the pigment varies across a number or dot.
    let n = pbr.N;
    let v = pbr.V;
    let r = reflect(-v, n);
    let nv = clamp(dot(n, v), 0.0001, 1.0);
    let p = pbr.world_position.xyz;
    let pr = pbr.material.perceptual_roughness;
    // Evaluate derivatives before any per-ray branches or clustered light loops.
    let ray = ReflectionRay(r, dpdx(r), dpdy(r), dpdx(p), dpdy(p), pr * pr);
    // Only the probe needs a footprint mip. Rectangles integrate their own edges.
    let variance = (dot(ray.dx, ray.dx) + dot(ray.dy, ray.dy)) / 96.0;
    let roughness = sqrt(sqrt(min(1.0, ray.alpha * ray.alpha + min(variance, 0.06 * 0.06))));
    let layer = lighting::LayerLightingInput(mesh_normal, r, nv, roughness, lighting::perceptualRoughnessToRoughness(roughness));
    let radius = max(resin.ball_metrics.y, 0.0001);
    let centre = p - mesh_normal * radius;
    let bed = trace_bed(p, centre, radius, ray);
    let height_radii = (p.y - resin.ball_metrics.x) / radius;
    // For an infinite plane the diffuse view factor is (1 - N.y)/2. Limit
    // it at the cushions and contact patch so the ball keeps a dark base.
    let bed_fill = 0.29 * (1.0 - mesh_normal.y) * smoothstep(-0.35, 0.40, height_radii)
                 * smoothstep(-0.25, 2.5, distance_to_cushion(centre.xz) / radius);
    let underneath = vec3<f32>(centre.x, resin.ball_metrics.x, centre.z);
    let cloth_patch = mix(underneath, bed.position, bed.coverage * (1.0 - bed_fill));
    let sees_bed = bed.coverage > 0.0 || bed_fill > 0.001;
    let f0 = calculate_F0_dielectric(pbr.material.reflectance);
    var input: lighting::LightingInput;
    input.layers[lighting::LAYER_BASE] = layer;
    @if(STANDARD_MATERIAL_CLEARCOAT) { input.layers[lighting::LAYER_CLEARCOAT] = layer; }
    input.P = p;
    input.V = v;
    input.F_ab = lighting::F_AB(roughness, nv);
    let fresnel = lighting::EnvBRDFApprox(f0, input.F_ab);
    let pigment = ink_at(in.uv, pbr.material.base_color.rgb);
    // Light enters the dielectric, scatters in the pigment, then exits it.
    // Keep this same transmission on direct, room and cloth illumination.
    input.diffuse_color = pigment * (1.0 - f0) * (1.0 - fresnel);

    let view_z = (bindings::view.view_from_world * pbr.world_position).z;
    let cluster = clusters::view_fragment_cluster_index(pbr.frag_coord.xy, view_z, pbr.is_orthographic);
    var ranges = clusters::unpack_clusterable_object_index_ranges(cluster);
    var radiance = vec3<f32>(0.0);
    var proxy_flux_over_pi = 0.0;
    // Punctual F0 is zero: the studio spots light the pigment, but none is an
    // additional visible point source. The shadow spot represents the same fixture.
    for (var i = ranges.first_spot_light_index_offset; i < ranges.first_rect_light_index_offset; i++) {
        let id = clusters::get_clusterable_object_id(i);
        let light = &bindings::clustered_lights.data[id];
        var visibility = 1.0;
        if ((*light).flags & POINT_LIGHT_FLAGS_SHADOWS_ENABLED_BIT) != 0u {
            if (pbr.flags & MESH_FLAGS_SHADOW_RECEIVER_BIT) != 0u {
                visibility = fetch_spot_shadow(id, pbr.world_position, pbr.world_normal,
                    (*light).shadow_map_near_z, pbr.frag_coord.xy);
            }
            // Bevy uploads spot intensity as nominal lumens / (4*pi).
            proxy_flux_over_pi += 4.0 * dot((*light).color_inverse_square_range.rgb, LUMA) * visibility;
        }
        radiance += visibility * lighting::spot_light(id, &input, true);
    }

    input.F0_dielectric = f0;
    var rect_flux_over_pi = 0.0;
    var fixture_flux = vec3<f32>(0.0);
    var fixture_y = 0.0;
    var cloth_radiance = vec3<f32>(0.0);
    @if(AREA_LIGHT_LUTS) {
        @if(AVAILABLE_STORAGE_BUFFER_BINDINGS__GE_3) let start = ranges.first_rect_light_index_offset;
        @else let start = 0u;
        @if(AVAILABLE_STORAGE_BUFFER_BINDINGS__GE_3) let end = ranges.first_reflection_probe_index_offset;
        @else let end = bindings::lights.n_rect_lights;
        for (var i = start; i < end; i++) {
            @if(AVAILABLE_STORAGE_BUFFER_BINDINGS__GE_3)
            var light = lighting::unpack_clustered_rect_light(clusters::get_clusterable_object_id(i));
            @else var light = bindings::lights.rect_lights[i];
            let corners = rect_corners(light);
            radiance += input.diffuse_color * diffuse_rect(light, corners, p, mesh_normal);
            // Bevy uploads rectangle radiance as lumens / (area*pi).
            rect_flux_over_pi += light.width * light.height * dot(light.color.rgb, LUMA);
            let offset = p - light.position;
            let falloff = lighting::getRangeFalloff(dot(offset, offset), 1.0 / (light.range * light.range));
            fixture_flux += light.color.rgb * light.width * light.height * falloff;
            fixture_y = light.position.y;
            if sees_bed {
                cloth_radiance += CLOTH_ALBEDO * diffuse_rect(light, corners, cloth_patch, UP);
            }
        }
    }
    // Redistribute the fixture proxy's share of the rated flux over its actual
    // apertures, not a third glint. No change to pigment illuminance or camera EV.
    let face_luminance_scale = 1.0 + proxy_flux_over_pi / max(rect_flux_over_pi, 0.0001);
    let fixture = trace_fixture(p - vec3<f32>(0.0, fixture_y, 0.0), ray);
    let aperture_area = 2.0*2.28*0.028 + 5.0*0.040*0.80;
    let fixture_reflection = fixture_flux * (fixture.diffuser + 0.002 * fixture.trim) / aperture_area;
    radiance += fresnel * fixture_reflection * face_luminance_scale;
    cloth_radiance *= face_luminance_scale;

    let contact = mix(0.45, 1.0, smoothstep(0.0, 0.5, height_radii));
    let diffuse_visibility = contact * pbr.diffuse_occlusion;
    let pigment_transmitted = input.diffuse_color;
    // Only the actual room and fixture contribute specular radiance.
    radiance += ambient_light(pbr.world_position, mesh_normal, v, nv, pigment_transmitted, vec3<f32>(0.0), roughness, diffuse_visibility);
    let room_lod = roughness * f32(textureNumLevels(room_specular) - 1u);
    let room_radiance = textureSampleLevel(room_specular, room_sampler, room_direction(p, r), room_lod).rgb;
    let reflected_room = fresnel * room_radiance * 0.48 * contact * (1.0 - fixture.silhouette);
    // Both room lobes use the same radiance field. In particular, do not reuse
    // the table's diffuse probe: its baked green band would add cloth bounce twice.
    let room_irradiance = textureSampleLevel(room_diffuse, room_sampler, mesh_normal * vec3<f32>(1.0, 1.0, -1.0), 0.0).rgb;
    radiance += pigment_transmitted * room_irradiance * diffuse_visibility * (1.0 - bed_fill);
    @if(ENVIRONMENT_MAP) {
        if sees_bed {
            let bed_layer = lighting::LayerLightingInput(UP, UP, 1.0, 1.0, 1.0);
            let sky = compute_radiances(bed_layer, &ranges, cloth_patch, false);
            cloth_radiance += CLOTH_ALBEDO * sky.irradiance;
        }
    }
    // Broad indirect return from the canopy, room and light-coloured rail
    // surrounds. This retains the red/blue channels in the shadowed hemisphere
    // where the saturated green cloth reflects very little of either.
    let fill = fixture_flux * vec3<f32>(0.0105, 0.0098, 0.0085) * smoothstep(0.04, 0.74, height_radii);
    radiance += pigment_transmitted * (cloth_radiance * bed_fill + fill) * diffuse_visibility;
    let reflected_bed = fresnel * cloth_radiance * bed.visibility * 1.4;
    var reflection = mix(reflected_room, reflected_bed, bed.coverage);
    // First-bounce proxy for adjacent balls. Fade both the silhouette and
    // occlusion before a neighbour leaves the list, including during a break.
    var visibility = 1.0;
    let footprint = clamp(length(ray.dx) + length(ray.dy), 0.004, 0.48);
    for (var i = 3; i >= 0; i--) {
        let sphere = resin.nearby[i];
        if sphere.w <= 0.0 { continue; }
        let delta = sphere.xyz - p;
        let along = dot(delta, r);
        let fade = 1.0 - smoothstep(3.0, 6.0, length(sphere.xyz - centre) / radius);
        let toward = saturate(dot(n, normalize(delta)));
        let solid = radius * radius / max(dot(delta,delta), radius * radius);
        visibility *= 1.0 - 0.79 * toward * solid * fade;
        let gap = length(delta - r * along) / radius;
        let w = clamp(0.27 * footprint * along / radius, 0.015, 0.55);
        let cover = fade * (1.0 - smoothstep(1.0-w, 1.0+w, gap)) * step(0.0, along);
        let normal = ((along - radius * sqrt(saturate(1.0 - gap * gap))) * r - delta) / radius;
        let tint = resin.pigments[i].rgb * (0.10 + 0.89 * saturate(normal.y));
        let other = fresnel * tint * (fixture_flux * 0.10 + room_irradiance);
        reflection = mix(reflection, other, cover);
    }
    radiance = radiance * visibility + reflection * pbr.specular_occlusion;
    // A soft wrap above the equator and a deeper contact region make the
    // tinted phenolic shell legible even at playing distance.
    radiance *= mix(0.99, 1.59, smoothstep(-0.24, 0.48, mesh_normal.y));
    radiance *= mix(0.46, 1.0, smoothstep(0.0, 0.18, height_radii));

    var out: FragmentOutput;
    out.color = main_pass_post_lighting_processing(pbr, vec4<f32>(radiance * bindings::view.exposure, 1.0));
    return out;
}
