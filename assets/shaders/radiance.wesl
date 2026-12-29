// Irradiance / pi in scene-linear units. The slate and the octahedral charts
// share a frame of reference with off-screen hits, including during replay.
import package::shaders::table_light::{scene, Ball, room_sampler, CLOTH, PAPER_DYE, chalk_mark, paper_mask, distance_to_cushion, opening_gap};

@group(constants::MATERIAL_BIND_GROUP) @binding(107)
var incident: texture_2d<f32>; // direct + unblocked room, unshadowed lamp green
@group(constants::MATERIAL_BIND_GROUP) @binding(108)
var returned: texture_2d<f32>; // indirect from balls, 1 + remaining room visibility
@group(constants::MATERIAL_BIND_GROUP) @binding(109)
var irradiance: texture_2d<f32>; // indirect RGB and visible lamp green on spheres

fn lamp_color() -> vec3<f32> {
    return scene.lamp.rgb / max(scene.lamp.g, .001);
}

// Use the same broad subsurface lobe on every path. Returning a darker
// ball to the cloth than to the eye would exaggerate contact shadows.
fn resin_flux(field: vec4<f32>, overhead: vec3<f32>) -> vec3<f32> {
    return lamp_color()*(.865*field.a) + overhead*(.135*.32);
}

// Integrate broad inlays in the physical frame. A diffuse patch resolves the
// stripe and the ivory disk but cannot resolve the outlines of a numeral.
fn diffuse_pigment(ball: Ball, n: vec3<f32>) -> vec3<f32> {
    let ivory = vec3<f32>(.939,.922,.847);
    let num = ball.pigment.w;
    if num < .5 { return ivory * vec3<f32>(.99,.974,.974); }
    let q = ball.inverse;
    let local = n + 2.*cross(q.xyz,cross(q.xyz,n)+q.w*n);
    let stripe = select(1., 1.-smoothstep(.22,.90,abs(local.y)), num>8.);
    let disk = smoothstep(.68,1.,abs(local.x)) * .55;
    return mix(ivory, ball.pigment.rgb, stripe*(1.-disk));
}

fn bed_uv(xz: vec2<f32>) -> vec2<f32> {
    return saturate(.5+.5*xz/scene.bed.xy);
}

fn incident_at(xz: vec2<f32>) -> vec4<f32> {
    return textureSampleLevel(incident,room_sampler,bed_uv(xz),0.);
}

fn bed_bounce(xz: vec2<f32>) -> vec4<f32> {
    let sample = textureSampleLevel(returned,room_sampler,bed_uv(xz),0.);
    return vec4<f32>(sample.rgb,select(1.,saturate(sample.w-1.),sample.w>.5));
}

fn slate_dye(xz: vec2<f32>, width: f32) -> vec3<f32> {
    let mark = chalk_mark(xz,vec2<f32>(width));
    let dye = mix(CLOTH,vec3<f32>(.76,.80,.70),mark);
    return mix(dye,PAPER_DYE,paper_mask(xz,width).x);
}

fn bed_radiance(xz: vec2<f32>, spread: f32, fallback: vec3<f32>, well: vec3<f32>) -> vec3<f32> {
    let direct = incident_at(xz);
    let gap = distance_to_cushion(xz);
    let shade = mix(.52,1.,smoothstep(.0,.04,gap));
    let light = select(fallback, direct.rgb + bed_bounce(xz).rgb, direct.a > 0.);
    let color = shade * slate_dye(xz,spread) * light;
    if gap >= .08 { return color; }
    let w = max(.0005,spread);
    return mix(well,color,smoothstep(-w,w,opening_gap(xz)));
}

// Map a world normal to its chart. Local coordinates 0 and 1 lie between
// the interior and mirrored border samples, never on an adjacent chart.
fn oct_encode(n: vec3<f32>) -> vec2<f32> {
    var v = n.xz / dot(abs(n),vec3<f32>(1.));
    if n.y < 0. {
        v = (1.-abs(v.yx)) * select(vec2<f32>(-1.),vec2<f32>(1.),v>=vec2<f32>(0.));
    }
    return v*.5+.5;
}

fn chart_origin(index: u32, tile: u32) -> vec2<u32> {
    return vec2<u32>(index % 8u, index / 8u) * tile;
}

fn sphere_light(index: u32, normal: vec3<f32>) -> vec4<f32> {
    let size = textureDimensions(irradiance);
    let tile = size.x / 8u;
    let texel = vec2<f32>(chart_origin(index,tile)) + 1. + oct_encode(normal)*f32(tile-2u);
    return textureSampleLevel(irradiance,room_sampler,texel/vec2<f32>(size),0.);
}
