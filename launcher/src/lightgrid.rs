/*
    written by: @corescripts
*/

//! The 2018 engine's voxel light grid. Every light except the sun is baked on the CPU into a
//! 3D RGBA texture around the camera and the pixel shader only samples it: rgb is light added
//! to every surface with no N.L term, alpha is how much sun reaches the cell. The exact baking
//! constants live in the engine's C++ (cell size, flood decay, falloff), so they are estimates.

// >> imports
use crate::scene::{self, LightKind, Lighting, MeshKey, Scene};
use glam::Vec3;

/// cells per axis; the texture is (x, z, y) like the shader's yzx swizzle
pub const DIMS: [u32; 3] = [64, 32, 64];
/// studs per cell
pub const CELL: f32 = 4.0;
/// camera moves this far from the grid centre before it is rebuilt around the camera
pub const RECENTER: f32 = 64.0;
const SNAP: f32 = 32.0;
/// scales a light's colour * Brightness (Brightness 1 adds the full colour at the light)
const LIGHT_GAIN: f32 = 1.0;
/// share of a light that still reaches a cell behind a wall (leaks like the coarse voxels do)
const LIGHT_LEAK: f32 = 0.1;
/// sky light kept per cell travelled away from open sky
const SKY_DECAY: f32 = 0.8;

#[derive(Clone, PartialEq)]
pub struct GridKey {
    pub center: [i32; 3],
    pub zone: String,
    pub parts: usize,
    pub lights: usize,
    pub sun: [i32; 3],
    pub outdoor: [u32; 3],
    pub active: u64,
}

pub struct LightGrid {
    pub key: GridKey,
    pub origin: Vec3,
    pub data: Vec<u8>,
}

/// Where the grid sits for a camera: keeps the previous centre until the camera drifts too far.
pub fn center_for(eye: Vec3, previous: Option<[i32; 3]>) -> [i32; 3] {
    if let Some(c) = previous {
        let c3 = Vec3::new(c[0] as f32, c[1] as f32, c[2] as f32);
        if (eye - c3).abs().max_element() < RECENTER {
            return c;
        }
    }
    let s = (eye / SNAP).round() * SNAP;
    [s.x as i32, s.y as i32, s.z as i32]
}

pub fn key_for(scene: &Scene, center: [i32; 3]) -> GridKey {
    let sun = scene.sun_direction();
    let mut active = 0u64;
    for li in 0..scene.lights.len() {
        if scene.light_active(li) {
            active = active.wrapping_mul(31).wrapping_add(li as u64 + 1);
        }
    }
    GridKey {
        center,
        zone: scene.zone.clone(),
        parts: scene.parts.len(),
        lights: scene.lights.len(),
        sun: [(sun.x * 200.0) as i32, (sun.y * 200.0) as i32, (sun.z * 200.0) as i32],
        outdoor: [scene.lighting.outdoor_ambient.x.to_bits(), scene.lighting.outdoor_ambient.y.to_bits(), scene.lighting.outdoor_ambient.z.to_bits()],
        active,
    }
}

struct Occupancy {
    origin: Vec3,
    solid: Vec<bool>,
}

fn idx(x: i32, y: i32, z: i32) -> usize {
    ((y as usize * DIMS[2] as usize) + z as usize) * DIMS[0] as usize + x as usize
}

fn inside(x: i32, y: i32, z: i32) -> bool {
    x >= 0 && y >= 0 && z >= 0 && x < DIMS[0] as i32 && y < DIMS[1] as i32 && z < DIMS[2] as i32
}

impl Occupancy {
    fn at_world(&self, p: Vec3) -> Option<bool> {
        let c = ((p - self.origin) / CELL).floor();
        let (x, y, z) = (c.x as i32, c.y as i32, c.z as i32);
        if inside(x, y, z) {
            Some(self.solid[idx(x, y, z)])
        } else {
            None
        }
    }
}

fn cell_center(origin: Vec3, x: i32, y: i32, z: i32) -> Vec3 {
    origin + (Vec3::new(x as f32, y as f32, z as f32) + 0.5) * CELL
}

fn voxelize(scene: &Scene, origin: Vec3) -> Vec<bool> {
    let n = (DIMS[0] * DIMS[1] * DIMS[2]) as usize;
    let mut solid = vec![false; n];
    let extent = Vec3::new(DIMS[0] as f32, DIMS[1] as f32, DIMS[2] as f32) * CELL;
    for p in &scene.parts {
        // transparent glass lets light through
        if !p.visible || p.alpha < 0.5 || p.flags & (scene::FLAG_TERRAIN | scene::FLAG_WATER) != 0 {
            continue;
        }
        // primitives are drawn at mesh_scale (Block/SpecialMesh resize the part), imported meshes keep the part box
        let (center, half) = match p.mesh {
            MeshKey::Box | MeshKey::Wedge | MeshKey::CornerWedge | MeshKey::CylX | MeshKey::CylY | MeshKey::Sphere | MeshKey::Head => (p.cf.point(p.mesh_offset), p.mesh_scale * 0.5),
            _ => (p.cf.pos, p.size * 0.5),
        };
        // small props do not block light at this resolution
        if half.max_element() * 2.0 < CELL {
            continue;
        }
        let r = p.cf.rot;
        let world_half = Vec3::new(
            r.x_axis.x.abs() * half.x + r.y_axis.x.abs() * half.y + r.z_axis.x.abs() * half.z,
            r.x_axis.y.abs() * half.x + r.y_axis.y.abs() * half.y + r.z_axis.y.abs() * half.z,
            r.x_axis.z.abs() * half.x + r.y_axis.z.abs() * half.y + r.z_axis.z.abs() * half.z,
        );
        let lo = ((center - world_half - origin) / CELL).floor();
        let hi = ((center + world_half - origin) / CELL).floor();
        if hi.x < 0.0 || hi.y < 0.0 || hi.z < 0.0 || lo.x >= extent.x / CELL || lo.y >= extent.y / CELL || lo.z >= extent.z / CELL {
            continue;
        }
        let inv = r.transpose();
        for y in (lo.y.max(0.0) as i32)..=(hi.y.min(DIMS[1] as f32 - 1.0) as i32) {
            for z in (lo.z.max(0.0) as i32)..=(hi.z.min(DIMS[2] as f32 - 1.0) as i32) {
                for x in (lo.x.max(0.0) as i32)..=(hi.x.min(DIMS[0] as f32 - 1.0) as i32) {
                    let local = inv * (cell_center(origin, x, y, z) - center);
                    let q = local.abs() - half;
                    let dist = q.max(Vec3::ZERO).length() + q.max_element().min(0.0);
                    // a sphere the size of a cell, so thin walls cannot slip between cell centres
                    if dist <= CELL * 0.5 {
                        solid[idx(x, y, z)] = true;
                    }
                }
            }
        }
    }
    solid
}

/// True when something solid blocks the segment between two points (ends are skipped).
fn blocked(occ: &Occupancy, from: Vec3, to: Vec3, skip: f32) -> bool {
    let d = to - from;
    let len = d.length();
    if len <= skip * 2.0 {
        return false;
    }
    let dir = d / len;
    let mut t = skip;
    while t < len - skip {
        if occ.at_world(from + dir * t) == Some(true) {
            return true;
        }
        t += CELL * 0.5;
    }
    false
}

pub fn build(scene: &Scene, lighting: &Lighting, key: GridKey) -> LightGrid {
    let extent = Vec3::new(DIMS[0] as f32, DIMS[1] as f32, DIMS[2] as f32) * CELL;
    let c = Vec3::new(key.center[0] as f32, key.center[1] as f32, key.center[2] as f32);
    let origin = c - extent * 0.5;
    let occ = Occupancy { origin, solid: voxelize(scene, origin) };
    let n = (DIMS[0] * DIMS[1] * DIMS[2]) as usize;
    let sun = scene.sun_direction();

    // sky exposure: open columns see the sky, the rest gets what floods in through openings
    let mut sky = vec![0.0f32; n];
    for z in 0..DIMS[2] as i32 {
        for x in 0..DIMS[0] as i32 {
            let mut open = true;
            for y in (0..DIMS[1] as i32).rev() {
                if occ.solid[idx(x, y, z)] {
                    open = false;
                } else if open {
                    sky[idx(x, y, z)] = 1.0;
                }
            }
        }
    }
    let nbs = [(1, 0, 0), (-1, 0, 0), (0, 1, 0), (0, -1, 0), (0, 0, 1), (0, 0, -1)];
    for _ in 0..16 {
        let mut changed = false;
        for y in 0..DIMS[1] as i32 {
            for z in 0..DIMS[2] as i32 {
                for x in 0..DIMS[0] as i32 {
                    let i = idx(x, y, z);
                    if occ.solid[i] {
                        continue;
                    }
                    let mut best = sky[i];
                    for (dx, dy, dz) in nbs {
                        let (nx, ny, nz) = (x + dx, y + dy, z + dz);
                        if inside(nx, ny, nz) && !occ.solid[idx(nx, ny, nz)] {
                            best = best.max(sky[idx(nx, ny, nz)] * SKY_DECAY);
                        }
                    }
                    if best > sky[i] + 1e-4 {
                        sky[i] = best;
                        changed = true;
                    }
                }
            }
        }
        if !changed {
            break;
        }
    }

    // sun visibility per cell: a ray towards the sun through the solid cells
    let mut sunvis = vec![1.0f32; n];
    if sun.y > -0.05 {
        for y in 0..DIMS[1] as i32 {
            for z in 0..DIMS[2] as i32 {
                for x in 0..DIMS[0] as i32 {
                    let i = idx(x, y, z);
                    if occ.solid[i] {
                        continue;
                    }
                    let start = cell_center(origin, x, y, z);
                    let mut t = CELL;
                    while t < 260.0 {
                        match occ.at_world(start + sun * t) {
                            Some(true) => {
                                sunvis[i] = 0.0;
                                break;
                            }
                            None => break,
                            _ => {}
                        }
                        t += CELL * 0.5;
                    }
                }
            }
        }
    }

    // light colours: outdoor ambient through the sky term plus every baked light
    let mut rgb = vec![Vec3::ZERO; n];
    for i in 0..n {
        rgb[i] = lighting.outdoor_ambient * sky[i];
    }
    for (li, l) in scene.lights.iter().enumerate() {
        if !scene.light_active(li) {
            continue;
        }
        let part = &scene.parts[l.part];
        let mut pos = part.cf.pos;
        let mut dir = Vec3::ZERO;
        if l.kind != LightKind::Point {
            let nrm = scene::face_normal(l.face);
            dir = (part.cf.rot * nrm).normalize();
            if l.kind == LightKind::Surface {
                pos = part.cf.point(nrm * part.size * 0.5);
            }
        }
        let range = l.range.max(1.0);
        let reach = (range / CELL).ceil() as i32 + 1;
        let lc = ((pos - origin) / CELL).floor();
        let (cx, cy, cz) = (lc.x as i32, lc.y as i32, lc.z as i32);
        let cos_a = (l.angle.max(1.0).to_radians() * 0.5).cos();
        let color = l.color * l.brightness.min(10.0) * LIGHT_GAIN;
        for y in (cy - reach).max(0)..=(cy + reach).min(DIMS[1] as i32 - 1) {
            for z in (cz - reach).max(0)..=(cz + reach).min(DIMS[2] as i32 - 1) {
                for x in (cx - reach).max(0)..=(cx + reach).min(DIMS[0] as i32 - 1) {
                    let cc = cell_center(origin, x, y, z);
                    let d = cc - pos;
                    let dist = d.length();
                    if dist >= range {
                        continue;
                    }
                    let mut amount = 1.0 - dist / range;
                    amount *= amount;
                    if l.kind != LightKind::Point {
                        let cone = (d / dist.max(1e-4)).dot(dir);
                        amount *= ((cone - cos_a) / 0.15).clamp(0.0, 1.0);
                    }
                    let i = idx(x, y, z);
                    if !occ.solid[i] && blocked(&occ, pos, cc, CELL * 0.75) {
                        amount *= LIGHT_LEAK;
                    }
                    rgb[i] += color * amount;
                }
            }
        }
    }

    // cells inside walls borrow from the air next to them, so surfaces sampled between the two
    // do not pick up a dark rim
    let mut out_rgb = rgb.clone();
    let mut out_sun = sunvis.clone();
    for y in 0..DIMS[1] as i32 {
        for z in 0..DIMS[2] as i32 {
            for x in 0..DIMS[0] as i32 {
                let i = idx(x, y, z);
                if !occ.solid[i] {
                    continue;
                }
                let (mut c, mut s) = (Vec3::ZERO, 0.0f32);
                for (dx, dy, dz) in nbs {
                    let (nx, ny, nz) = (x + dx, y + dy, z + dz);
                    if inside(nx, ny, nz) && !occ.solid[idx(nx, ny, nz)] {
                        c = c.max(rgb[idx(nx, ny, nz)]);
                        s = s.max(sunvis[idx(nx, ny, nz)]);
                    }
                }
                out_rgb[i] = c;
                out_sun[i] = s;
            }
        }
    }

    // texture order: x fastest, then z, then y (matches the shader's (x, z, y) coordinates)
    let mut data = vec![0u8; n * 4];
    for i in 0..n {
        let c = out_rgb[i].clamp(Vec3::ZERO, Vec3::ONE);
        data[i * 4] = (c.x * 255.0 + 0.5) as u8;
        data[i * 4 + 1] = (c.y * 255.0 + 0.5) as u8;
        data[i * 4 + 2] = (c.z * 255.0 + 0.5) as u8;
        data[i * 4 + 3] = (out_sun[i] * 255.0 + 0.5) as u8;
    }
    if std::env::var("XBOX_GRID_DEBUG").is_ok() {
        let solid = occ.solid.iter().filter(|s| **s).count();
        let sky_avg = sky.iter().sum::<f32>() / n as f32;
        let sun_avg = out_sun.iter().sum::<f32>() / n as f32;
        let rgb_max = out_rgb.iter().fold(Vec3::ZERO, |a, b| a.max(*b));
        eprintln!("light grid origin {origin:?} solid {solid}/{n} sky {sky_avg:.3} sun {sun_avg:.3} rgb max {rgb_max:?} lights {} sun dir {sun:?}", scene.lights.len());
    }
    LightGrid { key, origin, data }
}

// >> end << //
