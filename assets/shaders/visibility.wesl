import package::shaders::table_light::{scene, CUE_BOUND, strip_axis, strip_delta, cue_radius, cue_bend};

// Fraction of a finite line source hidden by a sphere. In the plane of
// the wedge between the two endpoints, a sphere cuts out a circle. Map
// its two tangencies to a fraction of the strip, filtering across the
// diffuser width and the pixel footprint. This is continuous at contact.
fn hidden(d: vec3<f32>, side: vec3<f32>, ends: mat2x3<f32>, blur: f32) -> f32 {
    let offset = abs(dot(d,side));
    if offset >= 1.+blur { return 0.; }
    let a = dot(d,ends[0]);
    let b = dot(d,ends[1]);
    let mid = 0.5*(a+b);
    let span = max(0.5*abs(b-a), blur);
    let half_chord = sqrt(max(1. - offset*offset, 0.)) + blur*0.38;
    let overlap = min(mid+span, half_chord) - max(mid-span, -half_chord);
    return saturate(overlap/(2.*span)) * (1.-smoothstep(1.-blur,1.+blur,offset));
}

// On the receiver plane, project the tapered shaft away from the centre of
// this strip, then convolve the projected width with its angular extent.
fn cue_shadow(p: vec3<f32>, light: vec3<f32>, rect: vec4<f32>) -> f32 {
    var start = scene.tip.xyz-p;
    var axis = scene.axis.xyz;
    let ray_slope = light.xz / light.y;
    var projected = axis.xz - ray_slope*axis.y;
    var front = start.xz - ray_slope*start.y;
    var t = -dot(projected,front)/max(dot(projected,projected),0.01);
    if (scene.bend.x != 0. && t > scene.bend.y && t < scene.bend.w) ||
       (scene.side_bend.x != 0. && t < scene.bend.y) {
        // Reproject the local tangent at the straight-line estimate.
        let b = cue_bend(t);
        start += b[0] - t*b[1];
        axis += b[1];
        projected = axis.xz - ray_slope*axis.y;
        front = start.xz - ray_slope*start.y;
        t = -dot(projected,front)/max(dot(projected,projected),0.01);
    }
    let h = start.y + axis.y*t;
    let side = normalize(vec2<f32>(-projected.y,projected.x));
    let gap = abs(dot(front,side));
    let scale = sqrt(1.+pow(abs(dot(ray_slope,side)),2.));
    // Combine emitter width with a small diffuse spread at the fibre tips.
    let penumbra = length(vec2<f32>(dot(abs(side),rect.zw)*h/light.y,0.0025));
    // Only search the taper where its widest possible projection can overlap.
    if t <= -penumbra || t >= scene.axis.w+penumbra || gap-penumbra >= CUE_BOUND*scale { return 0.; }
    let radius = cue_radius(t);
    let half_width = radius * scale;
    let overlap = min(gap+penumbra,half_width) - max(gap-penumbra,-half_width);
    let tip = smoothstep(-penumbra,penumbra,t);
    let end = 1.-smoothstep(scene.axis.w-penumbra,scene.axis.w+penumbra,t);
    return saturate(overlap/(2.*penumbra)) * tip * end * smoothstep(-radius,radius,h);
}

// All seven strips share a plane. Reuse the same distance and caster
// bounds for their shadows and for the indirect, near-contact lobe.
fn sphere_shadow(d: vec3<f32>, dist: f32, p: vec3<f32>, rect: vec4<f32>, pixel: f32) -> f32 {
    let light = strip_delta(p,rect);
    if dot(d,light) <= 0. { return 0.; }
    let axis = strip_axis(rect);
    let half_axis = axis*max(rect.z,rect.w);
    let side = normalize(cross(light,axis));
    let ends = mat2x3<f32>(cross(side,normalize(light-half_axis)),cross(side,normalize(light+half_axis)));
    let blur = clamp(pixel + min(rect.z,rect.w)*dist/light.y, 0.093,0.33);
    return hidden(d,side,ends,blur);
}
