    // The quad is already transformed to LTC coordinates. Most receivers
    // see all four corners, in exactly the walking order below.
    let side = vec4<f32>(L[0].z, L[1].z, L[2].z, L[3].z) >= vec4<f32>(0.);
    if all(side) {
        let a = normalize(L[0]);
        let b = normalize(L[1]);
        let c = normalize(L[2]);
        let d = normalize(L[3]);
        return ltc_integrate_edge(a, b) + ltc_integrate_edge(b, c)
             + ltc_integrate_edge(c, d) + ltc_integrate_edge(d, a);
    }
    if !any(side) { return 0.; }

    // Stream the partially clipped polygon. Preserve the z >= 0 boundary,
    // intersection formula, normalization and addition order while avoiding
    // a dynamically indexed scratch array and two more loops over the edges.
    var sum = 0.;
    var first: vec3<f32>;
    var prev: vec3<f32>;
    var have = false;
    for (var i = 0i; i < 4i; i++) {
        let a = L[i];
        let b = L[(i + 1) % 4];
        if a.z >= 0. {
            let v = normalize(a);
            if have { sum += ltc_integrate_edge(prev, v); } else { first = v; }
            have = true;
            prev = v;
        }
        if (a.z >= 0.) != (b.z >= 0.) {
            let v = normalize(mix(a, b, a.z / (a.z - b.z)));
            if have { sum += ltc_integrate_edge(prev, v); } else { first = v; }
            have = true;
            prev = v;
        }
    }
    return sum + ltc_integrate_edge(prev, first);
