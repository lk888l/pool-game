//! Fast paths for Bevy 0.20's embedded rectangular area light shader.
//! The room, rails and cue all use StandardMaterial. Specialize the shared
//! library once while loading, before Bevy extracts the shaders for rendering.
use bevy::{prelude::*, shader::Source};

const LIBRARY: &str = "embedded://bevy_pbr/render/pbr_lighting.wesl";
const INTEGRATE: &str = include_str!("ltc.wesl");

// A rectangle lies below the shading horizon iff its highest corner does.
// Outward-facing apron and pocket panels can reject the entire canopy before
// the lookup and the polygon walk. Handle a separate clearcoat normal too.
const HORIZON: &str = r"
    let base_top = dot(N,light_to_frag) + abs(dot(N,hw)) + abs(dot(N,hh));
    @if(STANDARD_MATERIAL_CLEARCOAT) {
        let coat = (*input).layers[LAYER_CLEARCOAT].N;
        let coat_top = dot(coat,light_to_frag) + abs(dot(coat,hw)) + abs(dot(coat,hh));
        if max(base_top,coat_top) < -0.00001 { return vec3<f32>(0.); }
    } @else {
        if base_top < -0.00001 { return vec3<f32>(0.); }
    }
";

fn specialize(source: &str) -> Option<String> {
    // Check both insertion sites before changing either. On an engine
    // upgrade, an unfamiliar shader should continue to work unchanged.
    let quad = "L[3] = Minv_local * (points[3] - P);";
    let range = "let range_falloff = getRangeFalloff(distance_square, inverse_range_squared);";
    let (before, after) = source.split_once(quad)?;
    let (clip, post) = after.split_once("return sum;")?;
    let (middle, rect) = post.split_once("fn rect_light(")?;
    let (setup, light) = rect.split_once(range)?;
    if !before.contains("fn ltc_integrate_quad(")
        || !clip.contains("var clipped: array<vec3<f32>, 5>;")
        || clip.contains("fn ")
        || setup.contains("fn ")
        || !light.contains("(*light).color.rgb * range_falloff;")
    {
        return None;
    }
    let skip = "if range_falloff == 0.0 { return vec3<f32>(0.0); }";
    let (edges, rest) = light.split_once("var corners: array<vec3<f32>, 4>;")?;
    if !setup.contains("let light_to_frag = (*light).position - P;")
        || !setup.contains("let N = (*input).layers[LAYER_BASE].N;")
        || !edges.contains("let hw =")
        || !edges.contains("let hh =")
        || edges.contains("fn ")
    {
        return None;
    }
    Some(format!(
        "{before}{quad}\n{INTEGRATE}{middle}fn rect_light({setup}{range}\n    {skip}{edges}{HORIZON}    var corners: array<vec3<f32>, 4>;{rest}"
    ))
}

pub(super) fn prepare(
    server: Res<AssetServer>,
    mut shaders: ResMut<Assets<Shader>>,
    mut finished: Local<bool>,
) {
    if *finished {
        return;
    }
    let Some(handle) = server.get_handle::<Shader>(LIBRARY) else {
        return;
    };
    let Some(shader) = shaders.get(&handle) else {
        return;
    };
    *finished = true;
    let Source::Wesl(source) = &shader.source else {
        return;
    };
    if let Some(code) = specialize(source) {
        shaders.get_mut(&handle).unwrap().source = Source::Wesl(code.into());
        info!("Rectangular area light fast paths enabled");
    } else {
        warn!("Unrecognized rectangular area light shader. Using original Bevy lighting.");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TEMPLATE: &str = r"
        fn ltc_integrate_quad() {
            L[3] = Minv_local * (points[3] - P);
            var clipped: array<vec3<f32>, 5>;
            return sum;
        }
        fn unpack_clustered_rect_light() {}
        fn rect_light() {
            let N = (*input).layers[LAYER_BASE].N;
            let light_to_frag = (*light).position - P;
            let range_falloff = getRangeFalloff(distance_square, inverse_range_squared);
            let hw = half_width;
            let hh = half_height;
            var corners: array<vec3<f32>, 4>;
            return result * (*light).color.rgb * range_falloff;
        }
    ";

    #[test]
    fn checks_range_and_both_horizons_before_shading() {
        let code = specialize(TEMPLATE).unwrap();
        assert!(code.contains(INTEGRATE));
        assert!(code.contains(HORIZON));
        assert!(!code.contains("var clipped"));
        assert!(code.contains("fn unpack_clustered_rect_light() {}"));
        let skip = code.find("if range_falloff == 0.0").unwrap();
        assert!(skip > code.find("getRangeFalloff").unwrap());
        assert!(skip < code.find("let base_top").unwrap());
        assert!(code.find("let coat_top").unwrap() < code.find("var corners").unwrap());
        assert!(skip < code.find("return result").unwrap());
        assert!(specialize(&code).is_none());
    }

    #[test]
    fn unknown_layout_leaves_the_whole_library_untouched() {
        for token in [
            "ltc_integrate_quad",
            "Minv_local",
            "clipped",
            "rect_light(",
            "getRangeFalloff",
            "LAYER_BASE",
            "let hw =",
            "var corners:",
        ] {
            assert!(specialize(&TEMPLATE.replace(token, "changed")).is_none());
        }
    }
}
