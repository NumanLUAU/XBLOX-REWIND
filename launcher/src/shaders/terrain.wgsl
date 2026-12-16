/*
    written by: @corescripts
*/

// Smooth terrain, the 2018 SmoothCluster program (SuperHQ + Colored tier) ported from the
// shipped GLSL / Durango DXBC. Every triangle carries three tile slots; the corner id in
// `w` makes the interpolated one-hot weights the barycentric blend of the three slots, and each
// slot has its own projection, tile layer and detile seed. Albedo is YCoCg in a BC1 array,
// the normal map is DXT5nm, the specular map holds (intensity, gloss, glow).

struct Light {
    pos_range: vec4<f32>,
    color_kind: vec4<f32>,
    dir_angle: vec4<f32>,
};

struct Globals {
    view_proj: mat4x4<f32>,
    shadow_mat: mat4x4<f32>,
    cam_pos: vec4<f32>,
    sun_dir: vec4<f32>,
    ambient: vec4<f32>,
    outdoor: vec4<f32>,
    shift_top: vec4<f32>,
    shift_bottom: vec4<f32>,
    fog_color: vec4<f32>,
    fog: vec4<f32>,
    era: vec4<f32>,
    lamp0: vec4<f32>,
    lamp1: vec4<f32>,
    view_dir: vec4<f32>,
    grid_scale: vec4<f32>,
    grid_offset: vec4<f32>,
    grid_border: vec4<f32>,
    lights: array<Light, 48>,
};

struct Tables {
    proj_u: array<vec4<f32>, 18>,
    proj_v: array<vec4<f32>, 18>,
    layer: array<vec4<f32>, 36>,   // tiling, detiling, rotation
    tint: array<vec4<f32>, 36>,    // CB4: Y multiplier, complex multiplier (cos, sin) on (Co, Cg)
};

@group(0) @binding(0) var<uniform> g: Globals;
@group(0) @binding(1) var shadow_tex: texture_depth_2d;
@group(0) @binding(2) var shadow_smp: sampler_comparison;
@group(0) @binding(3) var grid_tex: texture_3d<f32>;
@group(0) @binding(4) var grid_smp: sampler;
@group(1) @binding(0) var<uniform> tb: Tables;
@group(1) @binding(1) var albedo_map: texture_2d_array<f32>;
@group(1) @binding(2) var normal_map: texture_2d_array<f32>;
@group(1) @binding(3) var spec_map: texture_2d_array<f32>;
@group(1) @binding(4) var tsmp: sampler;

// view-depth reciprocal of CB0[19].y; the real FadeDistance is a CPU constant that is not in any shader
const FADE_RECIP: f32 = 0.001;

struct VIn {
    @location(0) pos: vec3<f32>,
    @location(1) w: i32,
    @location(2) nrm: vec4<u32>,
    @location(3) lay: vec4<u32>,
    @location(4) prj: vec4<u32>,
};

struct VOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) world: vec3<f32>,
    @location(1) weights: vec3<f32>,
    @location(2) uv0: vec2<f32>,
    @location(3) uv1: vec2<f32>,
    @location(4) uv2: vec2<f32>,
    @location(5) @interpolate(flat) layers: vec3<u32>,
    @location(6) @interpolate(flat) top: vec3<f32>,
    @location(7) normal: vec3<f32>,
};

// planar projection of the slot, Durango rotation by (seed / 128 - 1) * rotation, detile offset
fn slot_uv(world: vec3<f32>, layer: u32, proj: u32, seed: u32) -> vec2<f32> {
    let t = tb.layer[layer];
    let p = vec2<f32>(dot(world, tb.proj_u[proj].xyz), dot(world, tb.proj_v[proj].xyz)) * t.x;
    let sn = (f32(seed) / 128.0 - 1.0) * t.z;
    let cs = sqrt(max(1.0 - sn * sn, 0.0));
    let r = vec2<f32>(p.x * cs + p.y * sn, p.y * cs - p.x * sn);
    let s = f32(seed);
    return r + t.y * vec2<f32>(s, floor(s * 2.665144));
}

@vertex
fn vs_terrain(v: VIn) -> VOut {
    var o: VOut;
    o.clip = g.view_proj * vec4<f32>(v.pos, 1.0);
    // corner id 1..3 -> one-hot; a negative id is the border slab bias (the mesher never emits one)
    let a = abs(v.w);
    o.weights = vec3<f32>(f32(a == 1), f32(a == 2), f32(a == 3));
    if (v.w < 0) { o.clip.z = o.clip.z + 0.002 * o.clip.w; }
    o.world = v.pos;
    o.normal = vec3<f32>(v.nrm.xyz) / 127.0 - 1.0;
    let l = min(v.lay.xyz, vec3<u32>(35u));
    let p = min(v.prj.xyz, vec3<u32>(17u));
    o.uv0 = slot_uv(v.pos, l.x, p.x, v.nrm.w);
    o.uv1 = slot_uv(v.pos, l.y, p.y, v.lay.w);
    o.uv2 = slot_uv(v.pos, l.z, p.z, v.prj.w);
    o.layers = l;
    o.top = vec3<f32>(vec3<u32>(p) > vec3<u32>(7u));
    return o;
}

// albedo texel of one slot in YCoCg with its own tint applied
fn slot_albedo(uv: vec2<f32>, layer: u32) -> vec3<f32> {
    let t = textureSample(albedo_map, tsmp, uv, layer);
    let k = tb.tint[layer];
    let co = t.r - 0.5;
    let cg = t.b - 0.5;
    return vec3<f32>(k.x * t.g, k.y * co - k.z * cg, k.z * co + k.y * cg);
}

fn shadow_occlusion(world: vec3<f32>, n: vec3<f32>) -> f32 {
    if (g.ambient.w < 0.5) { return 0.0; }
    let p = g.shadow_mat * vec4<f32>(world + n * 0.35, 1.0);
    let uv = vec2<f32>(p.x * 0.5 + 0.5, 0.5 - p.y * 0.5);
    if (uv.x < 0.0 || uv.x > 1.0 || uv.y < 0.0 || uv.y > 1.0 || p.z > 1.0) { return 0.0; }
    var s = 0.0;
    for (var x = -1; x <= 1; x = x + 1) {
        for (var y = -1; y <= 1; y = y + 1) {
            s = s + textureSampleCompareLevel(shadow_tex, shadow_smp, uv + vec2<f32>(f32(x), f32(y)) * g.fog.w * 1.5, p.z - 0.0015);
        }
    }
    return (1.0 - s / 9.0) * g.era.y;
}

fn grid_cell(world: vec3<f32>, n: vec3<f32>) -> vec4<f32> {
    let gp = (world + n * 6.0) * g.grid_scale.xyz + g.grid_offset.xyz;
    let outside = any(gp < vec3<f32>(0.0)) || any(gp > vec3<f32>(1.0));
    let cell = textureSampleLevel(grid_tex, grid_smp, vec3<f32>(gp.x, gp.z, gp.y), 0.0);
    return select(cell, g.grid_border, outside);
}

@fragment
fn fs_terrain(v: VOut) -> @location(0) vec4<f32> {
    let w = v.weights;
    let c = slot_albedo(v.uv0, v.layers.x) * w.x + slot_albedo(v.uv1, v.layers.y) * w.y + slot_albedo(v.uv2, v.layers.z) * w.z;
    let tmp = c.x - c.z;
    let albedo = vec3<f32>(tmp + c.y, c.x + c.z, tmp - c.y);

    let nt = textureSample(normal_map, tsmp, v.uv0, v.layers.x) * w.x
        + textureSample(normal_map, tsmp, v.uv1, v.layers.y) * w.y
        + textureSample(normal_map, tsmp, v.uv2, v.layers.z) * w.z;
    let m = nt.wy * 2.0 - 1.0;
    let mz = sqrt(clamp(1.0 - dot(m, m), 0.0, 1.0));
    let k = dot(v.top, w);
    let nv = v.normal;
    let tang = mix(vec3<f32>(nv.z, 0.0, -nv.x), vec3<f32>(nv.y, -nv.x, 0.0), k);
    let bitan = mix(vec3<f32>(0.0, -1.0, 0.0), vec3<f32>(0.0, -nv.z, nv.y), k);
    let n = normalize(tang * m.x + bitan * m.y + nv * mz);

    let sp = textureSample(spec_map, tsmp, v.uv0, v.layers.x) * w.x
        + textureSample(spec_map, tsmp, v.uv1, v.layers.y) * w.y
        + textureSample(spec_map, tsmp, v.uv2, v.layers.z) * w.z;

    let depth = v.clip.w;
    let eye = g.cam_pos.xyz - v.world;
    let view = normalize(eye);
    let L = g.sun_dir.xyz;
    let ndl = dot(n, L);
    let fade = clamp(1.0 - depth * FADE_RECIP, 0.0, 1.0);
    let power = clamp(sp.y, 0.0, 1.0) * 128.0 + 0.01;
    let ngeo = normalize(nv);
    let hv = normalize(L + view);
    let spec_term = step(0.0, ndl) * sp.x * fade * pow(clamp(dot(n, hv), 0.0, 1.0), power);
    let glow = sp.z * 2.0 * fade;

    var rgb: vec3<f32>;
    if (g.era.x > 0.5) {
        // 2018: ambient + sun * visibility + light grid, sun visibility from the grid alpha and the shadow map
        let cell = grid_cell(v.world, ngeo);
        var occl = 0.0;
        if (ndl > 0.0) { occl = shadow_occlusion(v.world, ngeo); }
        let vis = (1.0 - occl) * cell.a * g.fog.z;
        let diffuse = max(ndl, 0.0) * g.lamp0.rgb + max(-ndl, 0.0) * g.lamp1.rgb;
        rgb = (g.ambient.rgb + diffuse * vis + cell.rgb + vec3<f32>(glow)) * albedo + g.lamp0.rgb * (spec_term * vis);
        let fog = clamp((g.fog.y - depth) / max(g.fog.y - g.fog.x, 1.0), 0.0, 1.0);
        rgb = mix(g.fog_color.rgb, rgb, fog);
        return vec4<f32>(clamp(rgb, vec3<f32>(0.0), vec3<f32>(1.0)), 1.0);
    }
    // after 2020: the same terms as parts get (ambient + outdoor ambient, per-pixel lights, radial fog)
    var sh = 1.0;
    if (ndl > 0.0) { sh = 1.0 - shadow_occlusion(v.world, ngeo); }
    sh = sh * g.fog.z;
    let sky_vis = 0.35 + 0.3 * clamp(n.y * 0.5 + 0.5, 0.0, 1.0);
    var light = g.ambient.rgb + g.outdoor.rgb * sky_vis;
    light = light + g.lamp0.rgb * max(ndl, 0.0) * sh + g.shift_bottom.rgb * max(-ndl, 0.0) + vec3<f32>(glow);
    var spec = g.lamp0.rgb * spec_term * sh;
    let nl = u32(g.outdoor.w);
    for (var i = 0u; i < nl; i = i + 1u) {
        let li = g.lights[i];
        let d = li.pos_range.xyz - v.world;
        let dist = length(d);
        let rng = li.pos_range.w;
        if (dist > rng) { continue; }
        let ld = d / max(dist, 1e-4);
        var att = clamp(1.0 - dist / rng, 0.0, 1.0);
        att = att * att;
        if (li.color_kind.w > 0.5) {
            let cone = dot(-ld, li.dir_angle.xyz);
            let cos_a = cos(radians(li.dir_angle.w) * 0.5);
            if (cone < cos_a) { continue; }
            att = att * smoothstep(cos_a, min(cos_a + 0.15, 1.0), cone);
        }
        light = light + li.color_kind.rgb * max(dot(n, ld), 0.0) * att;
    }
    rgb = albedo * light + spec;
    let dist = length(eye);
    let fogf = clamp((dist - g.fog.x) / max(g.fog.y - g.fog.x, 1.0), 0.0, 1.0);
    rgb = mix(rgb, g.fog_color.rgb, fogf);
    return vec4<f32>(rgb, 1.0);
}

// >> end << //
