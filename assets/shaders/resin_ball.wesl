import bevy_pbr::render::{
    forward_io::{VertexOutput, FragmentOutput},
    mesh_view_bindings as bindings,
    pbr_fragment::pbr_input_from_standard_material,
    pbr_functions::{calculate_F0_dielectric, main_pass_post_lighting_processing},
    pbr_lighting as lighting,
};
import package::shaders::table_light::{scene, Ball, CLOTH, CUE_BOUND, cue_bend, canopy, room_sampler, room_light, opening_gap, distance_to_cushion};
import package::shaders::radiance::{bed_radiance, sphere_light, lamp_color, incident_at, resin_flux};
import package::shaders::rail_trace::rail_hit;

struct ResinBallParams {
    markings: vec4<f32>,
}

@group(constants::MATERIAL_BIND_GROUP) @binding(100)
var<uniform> resin: ResinBallParams;
@group(constants::MATERIAL_BIND_GROUP) @binding(101)
var room_specular: texture_cube<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(104)
var numerals: texture_2d<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(105)
var numeral_sampler: sampler;


const UP = vec3<f32>(0.,1.,0.);
const IVORY = vec3<f32>(0.939,0.922,0.847);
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


// The black housing covers the room probe but emits only the reflected
// light of its painted face. Antialias the actual seven apertures separately.
fn fixture(offset: vec3<f32>, ray: ReflectionRay, room: vec3<f32>) -> vec3<f32> {
    if ray.dir.y<0.28 { return room; }
    let point = offset.xz - offset.y * ray.dir.xz / ray.dir.y;
    let margin = 0.09 + length(ray.dx+ray.dy)*2.;
    if any(abs(point)>vec2<f32>(1.17,0.68)+margin) { return room; }
    let x = vec3<f32>(1,0,0);
    let z = vec3<f32>(0,0,-1);
    var face = 0.;
    var shell = 0.;
    for (var i=0u; i<7u; i++) {
        let rect = scene.strip[i];
        let housing = select(vec2<f32>(0.0305,0.19), vec2<f32>(0.03,0.0285), rect.z>rect.w);
        let p = offset-vec3<f32>(rect.x,0.,rect.y);
        face += rect_coverage(p,x,z,rect.zw,ray);
        shell += rect_coverage(p,x,z,rect.zw+housing,ray);
    }
    return mix(room,vec3<f32>(4.),saturate(shell)) + saturate(face)*scene.lamp.rgb;
}

fn ink(local: vec3<f32>, base: vec3<f32>, number: f32, aa: f32) -> vec3<f32> {
    // The number, stripe and medallion all move with the material frame.
    let disk = vec2<f32>(-local.z * sign(local.x), local.y);
    let dist = length(disk);
    let band = 1. - smoothstep(.56-aa,.56+aa,abs(local.y));
    let body = mix(IVORY,base,select(1.,band,number>8.));
    if dist >= .418+aa { return body; }
    let tile = vec2<f32>(number % 4., floor(number * .25));
    let coord = clamp(.5+disk/.69,vec2<f32>(.01),vec2<f32>(.99));
    let sdf = (textureSampleLevel(numerals,numeral_sampler,(tile+coord)*.25,0.).r-.5)*.5;
    let width = max(aa/.69,.007);
    let letter = (1.-smoothstep(-width,width,sdf)) * (1.-smoothstep(.301,.34,dist));
    let rim = smoothstep(.337-aa,.337+aa,dist)-smoothstep(.372-aa,.372+aa,dist);
    let inlay = mix(IVORY,vec3<f32>(.004,.003,.003),saturate(max(letter,rim)));
    return mix(inlay,body,smoothstep(.418-aa,.418+aa,dist));
}

fn reflected_pigment(ball: Ball, normal: vec3<f32>, aa: f32) -> vec3<f32> {
    let q = ball.inverse;
    let local = normal + 2.*cross(q.xyz,cross(q.xyz,normal)+q.w*normal);
    let num = ball.pigment.w;
    if num<.5 {
        let axis = max(max(abs(local.x),abs(local.y)),abs(local.z));
        let angle = sqrt(saturate(1.-axis*axis));
        return mix(vec3<f32>(.604,.005,.007),IVORY,smoothstep(.136-aa,.136+aa,angle));
    }
    let coarse = mix(ball.pigment.rgb,IVORY,select(.069,.51,num>8.));
    if aa >= .27 { return coarse; }
    return mix(ink(local,ball.pigment.rgb,num,aa),coarse,smoothstep(.065,.27,aa));
}

// The shared Cycles probe has no baked table or ceiling lamps. Project onto the
// room walls so window frames move with a ball instead of sticking to its skin.
// These bounds/origin match art/bake_gallery.py, independently of table size.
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


// A returning ball sees the room on either side of the table. Only rays
// clearing the apron or looking through a pocket can reach the light strips.
fn below_table(p: vec3<f32>, ray: ReflectionRay, lod: f32) -> vec4<f32> {
    let r = ray.dir;
    let room = scene.counts.y*textureSampleLevel(room_specular,room_sampler,room_direction(p,r),lod).rgb;
    if r.y <= 0. { return vec4<f32>(room,12.); }
    let depth = scene.bed.z - p.y;
    let t = depth/max(r.y,.0001);
    let at = p.xz + r.xz*t;
    let rim = abs(at) - scene.frame.xy;
    let spread = max(.0015,t*max(.4*(length(ray.dx)+length(ray.dy)),ray.alpha));
    let outside = smoothstep(-spread,spread,max(rim.x,rim.y));
    let hole = 1.-smoothstep(-spread,spread,opening_gap(at));
    let visibility = max(outside,hole);
    let backing = room_light(-UP) * vec3<f32>(.14,.082,.044);
    let offset = p - vec3<f32>(0.,scene.lamp.w,0.);
    let sky = fixture(offset,ray,room);
    return vec4<f32>(mix(backing,sky,visibility), select(t,12.,visibility>.5));
}

// Intersect the finite bed and cushion before the room probe. Long flat
// sections have a closed-form intersection. Only rays near a jaw or starting
// outside the rectangle need to walk the table's static BVH.
fn surroundings(p: vec3<f32>, ray: ReflectionRay, lod: f32, fallback: vec3<f32>) -> vec4<f32> {
    let r = ray.dir;
    if p.y < scene.bed.z { return below_table(p,ray,lod); }
    let side = select(-scene.bed.xy, scene.bed.xy, r.xz>=vec2<f32>(0.));
    let travel = abs(side-p.xz)/max(abs(r.xz),vec2<f32>(1e-6));
    var rail = min(travel.x,travel.y);
    let bed = (p.y-scene.bed.z)/max(-r.y,1e-6);
    let edge = p + r*rail;
    let crown = scene.counts.z;
    let dxz = scene.bed.xy-abs(edge.xz);
    let pocket = min(length(dxz),length(vec2<f32>(edge.x,dxz.y)));
    let outside = distance_to_cushion(p.xz)<0.;
    var leather = 0.;
    var face = select(vec3<f32>(0.,0.,-sign(side.y)),vec3<f32>(-sign(side.x),0.,0.),travel.x<travel.y);
    if outside || (rail<=bed && pocket<scene.transport.w && edge.y-scene.bed.z<crown) {
        let hit = rail_hit(p,r,min(bed,4.));
        rail = select(12.,hit.x,hit.y>0.);
        leather = select(0.,1.,hit.y>1.);
        face = vec3<f32>(hit.z,0.,hit.w);
    }
    if bed<rail && r.y<0. {
        let xz = p.xz + r.xz*bed;
        // The slate extends 1.25 radii under each cushion in TableSpec.
        // A ray escaping through a jaw can also miss the entire cabinet.
        // Do not smear a clamped green texel across the room in that case.
        if distance_to_cushion(xz)>=-1.25*scene.bed.w {
            let spread = bed*max(0.5*(length(ray.dx)+length(ray.dy)),ray.alpha);
            let well = room_light(-UP)*.34;
            return vec4<f32>(bed_radiance(xz,spread,fallback,well),bed);
        }
        if all(abs(xz)<scene.frame.xy) { return vec4<f32>(room_light(-UP)*.34,bed); }
    }
    let point = p + r*rail;
    let h = point.y-scene.bed.z;
    if h>=-.006 && h<crown && rail<4. {
        let shade = smoothstep(-.028,crown+.009,h);
        let hide = vec3<f32>(283.,205.,144.)*shade;
        let reflected = room_light(face)*.4 + .54*fallback;
        let cloth = CLOTH*reflected*mix(.22,1.,smoothstep(.012,crown+.003,h));
        return vec4<f32>(mix(cloth,hide,leather),rail);
    }
    let room = scene.counts.y*textureSampleLevel(room_specular,room_sampler,room_direction(p,r),lod).rgb;
    let offset = p-vec3<f32>(0.,scene.lamp.w,0.);
    let light = fixture(offset,ray,room);
    return vec4<f32>(light,select(12.,-offset.y/max(r.y,.01),r.y>.001));
}

// Reject the entire cue against one capsule. For the few surviving rays solve
// |radial + t*dr|² = (radius + t*slope*dz)², clipping each hit to its own
// axial interval. This includes the chalk crown, ferrule, shaft and joint.
fn cue_hit(p: vec3<f32>, r: vec3<f32>, limit: f32, footprint: f32) -> vec4<f32> {
    let a = scene.axis.xyz;
    let z = dot(r,a);
    let rel = p-scene.tip.xyz;
    let h = dot(rel,a);
    let s = clamp((h-z*dot(rel,r))/max(1.-z*z,1e-7),0.,scene.axis.w);
    let offset = s*a-rel;
    let depth = dot(offset,r);
    let miss = offset-r*depth;
    let bound = CUE_BOUND + max(abs(scene.bend.x),abs(scene.side_bend.x));
    if depth < -bound || dot(miss,miss) > bound*bound { return vec4<f32>(0.,0.,0.,1.); }
    let straight = rel-h*a;
    let ray = r-z*a;
    var nearest = limit;
    var hit = -1;
    var n = a;
    var radius = 0.;
    for (var i=0u; i<u32(scene.counts.x); i++) {
        let shape = scene.pieces[i].shape;
        var radial = straight;
        var dr = ray;
        let bent = (scene.bend.x != 0. && shape.y > scene.bend.y && shape.x < scene.bend.w) ||
                   (scene.side_bend.x != 0. && shape.x < scene.bend.y);
        if bent {
            let d0 = cue_bend(shape.x)[0];
            let d1 = cue_bend(shape.y)[0];
            let shear = (d1-d0)/(shape.y-shape.x);
            radial -= d0 + (h-shape.x)*shear;
            dr -= z*shear;
        }
        let slope = (shape.w-shape.z)/(shape.y-shape.x);
        let intercept = shape.z + (h-shape.x)*slope;
        let rate = slope*z;
        let qa = dot(dr,dr) - rate*rate;
        let qb = dot(dr,radial) - rate*intercept;
        let qc = dot(radial,radial) - intercept*intercept;
        let disc = qb*qb - qa*qc;
        if disc<0. || abs(qa)<1e-9 { continue; }
        let t = (-qb-sqrt(disc))/qa;
        let height = h+t*z;
        if t>0. && t<nearest && height>=shape.x && height<=shape.y {
            nearest = t;
            hit = i32(i);
            radius = intercept + rate*t;
            let local = radial+t*dr;
            // Shade with the continuous tangent across chord boundaries.
            var gradient = slope*radius;
            if bent {
                gradient += dot(cue_bend(height)[1],local);
            }
            n = normalize(local-a*gradient);
        }
    }
    if hit<0 { return vec4<f32>(0.,0.,0.,1.); }
    let material = scene.pieces[u32(hit)].tint;
    let at = p+r*nearest;
    let reflected = textureSampleLevel(room_specular,room_sampler,room_direction(at,reflect(r,n)),2.).rgb;
    let diffuse = canopy(at,n) + room_light(n);
    let tint = material.rgb * mix(diffuse,reflected,material.a);
    let cover = min(1.,radius/max(nearest*footprint,0.0001));
    return vec4<f32>(tint*cover,1.-cover);
}

// All hits use the same undyed lighting cache, including reflected balls.
// The analytic fallback also handles user-created layouts exceeding the atlas.
fn ball_light(index: u32, at: vec3<f32>, n: vec3<f32>, overhead: vec3<f32>) -> vec4<f32> {
    if index < 32u {
        let cached = sphere_light(index,n);
        if any(cached>vec4<f32>(0.)) { return cached; }
    }
    let direct = canopy(at,n);
    let sky = room_light(n);
    return vec4<f32>(sky + CLOTH*overhead*(.35-.35*n.y), direct.g);
}

struct SphereHit {
    index: u32,
    self_index: u32,
    depth: f32,
    cover: f32,
}

// Exact dynamic geometry, including off-screen balls. Once a projected disk
// is well below a pixel its integrated energy falls with its area.
fn closest_ball(p: vec3<f32>, centre: vec3<f32>, r: vec3<f32>, limit: f32, footprint: f32) -> SphereHit {
    let radius = scene.bed.w;
    let radius2 = radius*radius;
    let max_range = radius*6./footprint;
    var best = SphereHit(0xffffffffu,0xffffffffu,limit,0.);
    for (var i=0u; i<u32(scene.counts.w); i++) {
        let ball = scene.balls[i].sphere;
        let separation = centre-ball.xyz;
        if dot(separation,separation)<.2*radius2 {
            best.self_index = i;
            continue;
        }
        let delta = ball.xyz-p;
        let t = dot(delta,r);
        if t<=0. || t-radius>=best.depth || t>=max_range { continue; }
        let offset = delta-r*t;
        let miss2 = dot(offset,offset);
        let blur = clamp(t*footprint,.003*radius,.58*radius);
        if miss2 >= (radius+blur)*(radius+blur) { continue; }
        let depth = t-sqrt(max(radius2-miss2,0.));
        if depth>.00001 && depth<best.depth {
            let area = min(1.,radius2/max(footprint*footprint*t*t,1e-8));
            best.depth=depth;
            best.index=i;
            best.cover=(1.-smoothstep(radius-blur,radius+blur,sqrt(miss2))) * area
                * (1.-smoothstep(.5,1.,t/max_range));
        }
    }
    return best;
}

// Propagate a ray differential through a sphere's tangent plane, then
// differentiate reflect(r,n) using the curvature 1/R. Bound the grazing
// singularity to avoid enormous footprints at filtered silhouettes.
fn reflected_delta(r: vec3<f32>, n: vec3<f32>, dist: f32, dp: vec3<f32>, dr: vec3<f32>) -> mat2x3<f32> {
    let delta = dp+dr*dist;
    let shift = delta - r*(dot(n,delta)/min(dot(n,r),-.12));
    let dn = (shift-n*dot(n,shift))/scene.bed.w;
    let bend = reflect(dr,n)-2.*(n*dot(dn,r)+dn*dot(n,r));
    return mat2x3<f32>(shift,bend);
}

struct Reflection {
    light: vec3<f32>,
    primary: u32,
}

// Energy splitting at each dielectric hit. A narrow path can reach the
// canopy, another ball, the cue or the shaded table after the first bounce.
// Distant and rough hits terminate on the filtered diffuse solution.
fn reflections(start: vec3<f32>, origin: vec3<f32>, primary_ray: ReflectionRay,
               primary_lod: f32, overhead: vec3<f32>, detail: f32) -> Reflection {
    var ray = primary_ray;
    var p = start;
    var centre = origin;
    var lod = primary_lod;
    var throughput = 1.;
    var result = vec3<f32>(0.);
    var primary = 0xffffffffu;
    let max_depth = u32(scene.transport.x);
    for (var depth=0u; depth<max_depth; depth++) {
        let bg = surroundings(p,ray,lod,overhead);
        let footprint = max(.28*(length(ray.dx)+length(ray.dy)),max(.001,ray.alpha));
        let hit = closest_ball(p,centre,ray.dir,bg.w,footprint);
        if depth==0u { primary = hit.self_index; }
        if scene.tip.w>0. {
            let cue = cue_hit(p,ray.dir,hit.depth,footprint);
            result += throughput*cue.rgb;
            throughput *= cue.a;
        }
        result += throughput*(1.-hit.cover)*bg.rgb;
        if hit.cover<=0. || throughput<.0005 { break; }
        let other = scene.balls[hit.index];
        let at = p+ray.dir*hit.depth;
        let n = normalize(at-other.sphere.xyz);
        let aa = clamp(footprint*hit.depth/scene.bed.w,.008,.33);
        let pigment = reflected_pigment(other,n,aa);
        let irradiance = ball_light(hit.index,at,n,overhead);
        let incoming = irradiance.rgb + resin_flux(irradiance,overhead);
        let cosine = saturate(-dot(ray.dir,n));
        let fresnel = .053824 + .946176*pow(1.-cosine,5.);
        let share = select(0.,detail*(1.-smoothstep(.055,.24,aa)),depth+1u<max_depth);
        let weight = throughput*hit.cover;
        result += weight * pigment * incoming * (.946176*(1.-mix(.054,fresnel,share)));
        throughput = weight*share*fresnel;
        if throughput<.0005 { break; }
        let x = reflected_delta(ray.dir,n,hit.depth,ray.origin_dx,ray.dx);
        let y = reflected_delta(ray.dir,n,hit.depth,ray.origin_dy,ray.dy);
        let cone = min(.25, max(ray.alpha,.0042)+.35*aa);
        ray = ReflectionRay(reflect(ray.dir,n),x[1],y[1],x[0],y[0],cone);
        lod = sqrt(cone)*f32(textureNumLevels(room_specular)-1u);
        centre = other.sphere.xyz;
        p = centre + n*(other.sphere.w+.00002);
    }
    return Reflection(result,primary);
}

@fragment
fn fragment(in: VertexOutput, @builtin(front_facing) is_front: bool) -> FragmentOutput {
    let pbr = pbr_input_from_standard_material(in,is_front);
    let p = pbr.world_position.xyz;
    let normal = normalize(pbr.world_normal);
    let v = pbr.V;
    let r = reflect(-v,pbr.N);
    let nv = clamp(dot(pbr.N,v),.0001,1.);
    let pr = pbr.material.perceptual_roughness;
    let ray = ReflectionRay(r, dpdx(r), dpdy(r), dpdx(p), dpdy(p), pr*pr);
    let variance = (dot(ray.dx,ray.dx)+dot(ray.dy,ray.dy))/96.;
    let roughness = sqrt(sqrt(min(1.,ray.alpha*ray.alpha+min(variance,.0036))));
    let radius = scene.bed.w;
    let centre = p-normal*radius;
    let height = (p.y-scene.bed.z)/radius;
    let f0 = calculate_F0_dielectric(pbr.material.reflectance);
    let fresnel = lighting::EnvBRDFApprox(f0,lighting::F_AB(roughness,nv));
    let lon = in.uv.x*6.2831853;
    let lat = (.5-in.uv.y)*3.14159265;
    let local = vec3<f32>(cos(lon)*cos(lat),sin(lon)*cos(lat),sin(lat));
    let aa = clamp(.36*length(fwidth(local)),.002,.14);
    let dye = pbr.material.base_color.rgb;
    let pigment = select(dye,ink(local,dye,resin.markings.x,aa),resin.markings.x>.5);

    let lod = roughness*f32(textureNumLevels(room_specular)-1u);
    let cached = incident_at(centre.xz);
    let level = vec3<f32>(centre.x,scene.bed.z,centre.z);
    var overhead = cached.a*lamp_color();
    if cached.a<=0. { overhead=canopy(level,UP); }
    let pixels = radius*.5*bindings::view.viewport.w*abs(bindings::view.clip_from_view[1][1])*in.position.w;
    let detail = smoothstep(12.,46.,pixels);
    let hit = reflections(p,centre,ray,lod,overhead,detail);
    let field = ball_light(hit.primary,p,normal,overhead);
    // Keep the sharp specular interface out of the temporal diffuse filter.
    let centre_height = (centre.y-scene.bed.z)/radius;
    let on_cloth = smoothstep(.15,.98,centre_height) *
        smoothstep(-.20,.65,opening_gap(centre.xz)/radius);
    let contact = mix(1.,mix(.23,1.,smoothstep(.0,.23,height)),on_cloth);
    let scattered = resin_flux(field,overhead);
    let incoming = scattered + field.rgb*pbr.diffuse_occlusion;
    let diffuse = pigment*(1.-f0)*(1.-fresnel)*incoming;
    let specular = fresnel*hit.light*pbr.specular_occlusion;
    let through_net = mix(.67,.40,smoothstep(-6.2,-2.5,centre_height));
    let pocket = mix(through_net,1.,smoothstep(-1.4,.95,centre_height));
    var out: FragmentOutput;
    out.color = main_pass_post_lighting_processing(pbr,vec4<f32>(
        bindings::view.exposure * contact * pocket * (diffuse+specular),1.));
    return out;
}
