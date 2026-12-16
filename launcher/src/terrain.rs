/*
    written by: @corescripts
*/

//! Smooth Terrain: decodes `Terrain.SmoothGrid` and meshes it the way the 2018 client does.
//!
//! SmoothGrid layout: u8 version, u8 log2(chunk size) (5 -> 32^3 voxels, 4 studs each), then
//! per chunk a 12-byte header holding the chunk coordinate delta as three byte-interleaved
//! big-endian i32s, followed by run-length voxels: byte = material (low 6 bits) | 0x40 if an
//! occupancy byte follows | 0x80 if a run-count byte (count-1) follows.
//! Voxel index within a chunk = x + z*32 + y*1024.
//!
//! The mesher is Surface Nets over a three-state label grid (air, water, solid) read from
//! XboxClient 1.338: one vertex per cell at the mean of its label-change edge crossings, the
//! dominant material by a pairwise tournament, per-material displacement, one quad per
//! label-changing grid edge. Every triangle then gets three unwelded vertices that carry the
//! tile layer, projection and detile seed of each of its three cells, and a corner id that the
//! vertex shader turns into barycentric blend weights (see shaders/terrain.wgsl).

// >> imports
use crate::mesh::{MeshData, Vertex};
use anyhow::{bail, Result};
use bytemuck::{Pod, Zeroable};
use glam::Vec3;
use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};

pub const VOXEL: f32 = 4.0;
pub const WATER: u8 = 1;

pub struct Grid {
    pub size: i32,
    /// chunk -> (material, occupancy) per voxel
    pub chunks: HashMap<(i32, i32, i32), Vec<(u8, u8)>>,
}

pub fn decode(d: &[u8]) -> Result<Grid> {
    if d.len() < 2 {
        bail!("empty SmoothGrid");
    }
    let size = 1i32 << d[1];
    let n = (size * size * size) as usize;
    let mut p = 2usize;
    let mut c = (0i32, 0i32, 0i32);
    let mut chunks = HashMap::new();
    while p + 12 <= d.len() {
        let raw = &d[p..p + 12];
        p += 12;
        let v = |i: usize| i32::from_be_bytes([raw[i], raw[3 + i], raw[6 + i], raw[9 + i]]);
        c = (c.0 + v(0), c.1 + v(1), c.2 + v(2));
        let mut vox = Vec::with_capacity(n);
        while vox.len() < n {
            let Some(&b) = d.get(p) else { bail!("truncated SmoothGrid") };
            p += 1;
            let mat = b & 63;
            let mut occ = 255u8;
            if b & 64 != 0 {
                occ = d[p];
                p += 1;
            }
            let mut cnt = 1usize;
            if b & 128 != 0 {
                cnt = d[p] as usize + 1;
                p += 1;
            }
            if mat == 0 {
                occ = 0;
            }
            for _ in 0..cnt.min(n - vox.len()) {
                vox.push((mat, occ));
            }
        }
        chunks.insert(c, vox);
    }
    Ok(Grid { size, chunks })
}

impl Grid {
    fn voxel(&self, x: i32, y: i32, z: i32) -> (u8, u8) {
        let s = self.size;
        let key = (x.div_euclid(s), y.div_euclid(s), z.div_euclid(s));
        match self.chunks.get(&key) {
            Some(v) => {
                let (lx, ly, lz) = (x.rem_euclid(s), y.rem_euclid(s), z.rem_euclid(s));
                v[(lx + lz * s + ly * s * s) as usize]
            }
            None => (0, 0),
        }
    }
}

// >> material records
// terrain/materials.json of Xbox 1.338, reduced to what the mesher and the tables need.

/// One terrain vertex of one triangle corner (28 bytes). `w` is the corner id 1..3, `nrm.w`,
/// `lay.w` and `prj.w` are the detile seeds of the three slots.
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable, Debug)]
pub struct TVert {
    pub pos: [f32; 3],
    pub w: i32,
    pub nrm: [u8; 4],
    pub lay: [u8; 4],
    pub prj: [u8; 4],
}

#[derive(Clone, Copy)]
struct Rec {
    top: u8,
    side: u8,
    bottom: u8,
    /// 0 soft, 1 hard, 2 hardsoft
    kind: u8,
    cube: bool,
    /// 0 none, 1 shift, 2 cubify, 3 quantize, 4 barrel, 5 water
    mode: u8,
    amp: f32,
}

const fn rec(top: u8, side: u8, bottom: u8, kind: u8, cube: bool, mode: u8, amp: f32) -> Rec {
    Rec { top, side, bottom, kind, cube, mode, amp }
}

const NO_REC: Rec = rec(0, 0, 0, 0, false, 0, 0.0);

/// Indexed by the SmoothGrid material id (Enum.Material order of terrain: 1 Water ... 22 Pavement).
const RECS: [Rec; 23] = [
    NO_REC,
    rec(255, 255, 255, 0, false, 5, 0.5),   // Water
    rec(0, 1, 2, 0, false, 0, 0.0),         // Grass
    rec(3, 3, 3, 0, false, 1, 0.1),         // Slate
    rec(4, 5, 4, 1, false, 3, 0.5),         // Concrete
    rec(6, 6, 6, 1, true, 2, 1.0),          // Brick
    rec(7, 8, 7, 0, false, 0, 0.0),         // Sand
    rec(9, 9, 9, 1, true, 2, 1.0),          // WoodPlanks
    rec(10, 10, 10, 2, false, 1, 0.3),      // Rock
    rec(11, 12, 13, 0, false, 0, 0.0),      // Glacier
    rec(14, 14, 14, 0, false, 0, 0.0),      // Snow
    rec(15, 16, 17, 0, false, 0, 0.0),      // Sandstone
    rec(18, 18, 18, 0, false, 0, 0.0),      // Mud
    rec(19, 19, 19, 2, false, 1, 0.2),      // Basalt
    rec(20, 20, 20, 0, false, 0, 0.0),      // Ground
    rec(21, 21, 21, 0, false, 1, 0.1),      // CrackedLava
    rec(22, 23, 22, 0, false, 0, 0.0),      // Asphalt
    rec(24, 25, 24, 2, false, 3, 0.15),     // Cobblestone
    rec(26, 27, 26, 0, false, 1, 0.15),     // Ice
    rec(28, 29, 28, 0, false, 0, 0.0),      // LeafyGrass
    rec(30, 31, 30, 0, false, 0, 0.0),      // Salt
    rec(32, 33, 32, 0, false, 0, 0.0),      // Limestone
    rec(34, 35, 34, 2, false, 3, 0.25),     // Pavement
];

/// (tiling, detiling, rotation) per tile layer, the CB2[36 + layer] table.
pub const LAYER_PARAMS: [[f32; 3]; 36] = [
    [0.25, 0.25, 1.0], [0.20, 0.2, 0.0], [0.45, 0.45, 0.0], [0.55, 0.55, 0.0], [0.50, 0.8, 0.0], [0.40, 0.4, 0.0],
    [0.80, 0.2, 0.0], [0.25, 0.25, 0.0], [0.25, 0.55, 0.0], [0.80, 0.5, 0.0], [0.55, 0.55, 0.5], [0.23, 0.55, 0.0],
    [0.20, 0.9, 0.0], [0.23, 0.6, 0.0], [0.30, 0.3, 0.0], [0.50, 0.7, 0.5], [0.30, 0.5003, 0.0], [0.45, 0.45, 0.0],
    [0.30, 0.1, 0.0], [0.55, 0.55, 0.0], [0.30, 0.3, 0.5], [0.28, 0.3, 0.5], [0.25, 0.23, 0.0], [0.20, 0.9, 0.0],
    [0.23, 0.25, 0.0], [0.20, 0.9, 0.0], [0.25, 0.25, 0.1], [0.25, 0.25, 0.0], [0.25, 0.33, 1.0], [0.25, 0.25, 0.0],
    [0.23, 0.55, 0.0], [0.20, 0.9, 0.0], [0.25, 0.55, 0.1], [0.25, 0.5, 0.0], [0.46, 0.25, 0.0], [0.46, 0.25, 0.0],
];

/// materials.json base_color: the colour each material's textures were authored at.
pub const BASE_COLORS: [[u8; 3]; 23] = [
    [0, 0, 0], [0, 0, 0], [106, 127, 63], [63, 127, 107], [127, 102, 63], [138, 86, 62], [143, 126, 95], [139, 109, 79],
    [102, 108, 111], [101, 176, 234], [195, 199, 218], [137, 90, 71], [58, 46, 36], [30, 30, 37], [102, 92, 59], [232, 156, 74],
    [115, 123, 107], [132, 123, 90], [129, 194, 224], [115, 132, 74], [198, 189, 181], [206, 173, 148], [148, 148, 140],
];

/// Terrain material id owning a tile layer (for tints and the web export).
pub fn layer_material(layer: u8) -> u8 {
    (2..RECS.len()).find(|&m| [RECS[m].top, RECS[m].side, RECS[m].bottom].contains(&layer)).unwrap_or(2) as u8
}

// >> projection axes
// The engine fills CB2[0..35] on the CPU and no shader shows the values, so these follow the
// tangent frames of the SuperHQ normal map: side ids use T = (Nz, 0, -Nx) with V pointing down,
// top ids use T = (Ny, -Nx, 0) and B = (0, -Nz, Ny) for a representative normal of the id.
pub fn projection_axes() -> ([[f32; 4]; 18], [[f32; 4]; 18]) {
    let mut u = [[0.0f32; 4]; 18];
    let mut v = [[0.0f32; 4]; 18];
    let h = std::f32::consts::FRAC_1_SQRT_2;
    let (sa, ca) = (0.714f32, 0.7f32);
    // representative normals per id
    let normals: [Vec3; 18] = [
        Vec3::X, -Vec3::X, Vec3::Z, -Vec3::Z,
        Vec3::new(h, 0.0, h), Vec3::new(h, 0.0, -h), Vec3::new(-h, 0.0, h), Vec3::new(-h, 0.0, -h),
        Vec3::Y,
        Vec3::new(sa, ca, 0.0), Vec3::new(-sa, ca, 0.0), Vec3::new(0.0, ca, sa), Vec3::new(0.0, ca, -sa),
        -Vec3::Y,
        Vec3::new(sa, -ca, 0.0), Vec3::new(-sa, -ca, 0.0), Vec3::new(0.0, -ca, sa), Vec3::new(0.0, -ca, -sa),
    ];
    for i in 0..18 {
        let n = normals[i];
        let (t, b) = if i < 8 { (Vec3::new(n.z, 0.0, -n.x), -Vec3::Y) } else { (Vec3::new(n.y, -n.x, 0.0), Vec3::new(0.0, -n.z, n.y)) };
        let (t, b) = (t.normalize(), b.normalize());
        u[i] = [t.x, t.y, t.z, 0.0];
        v[i] = [b.x, b.y, b.z, 0.0];
    }
    (u, v)
}

// >> mesher

pub struct ChunkMesh {
    pub key: (i32, i32, i32),
    pub center: Vec3,
    /// solid surface, three unwelded vertices per triangle, positions in world studs
    pub solid: Vec<TVert>,
    /// water surface, positions relative to `center`
    pub water: MeshData,
}

impl ChunkMesh {
    /// The solid surface as an ordinary mesh with per-vertex material colours, positions
    /// relative to the chunk centre (the web export path).
    pub fn solid_flat(&self, colors: &[u8]) -> MeshData {
        let color = |layer: u8| -> [u8; 4] {
            let m = layer_material(layer) as usize;
            let stored = if m * 3 + 2 < colors.len() { [colors[m * 3], colors[m * 3 + 1], colors[m * 3 + 2]] } else { [0; 3] };
            let c = if stored != [0, 0, 0] { stored } else { BASE_COLORS[m] };
            [c[0], c[1], c[2], 255]
        };
        let mut out = MeshData::default();
        for t in self.solid.chunks_exact(3) {
            for v in t {
                let slot = (v.w.unsigned_abs() as usize).clamp(1, 3) - 1;
                let n = Vec3::new(v.nrm[0] as f32 / 127.0 - 1.0, v.nrm[1] as f32 / 127.0 - 1.0, v.nrm[2] as f32 / 127.0 - 1.0);
                out.indices.push(out.vertices.len() as u32);
                out.vertices.push(Vertex { pos: (Vec3::from(v.pos) - self.center).into(), normal: n.into(), uv: [0.0; 2], color: color(v.lay[slot]) });
            }
        }
        out
    }
}

/// Meshes every chunk of the grid on all cores.
pub fn build(grid: &Grid) -> Vec<ChunkMesh> {
    let mut keys: Vec<_> = grid.chunks.keys().copied().collect();
    keys.sort();
    let next = AtomicUsize::new(0);
    let threads = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(2).min(8);
    let mut out: Vec<ChunkMesh> = std::thread::scope(|sc| {
        let hs: Vec<_> = (0..threads)
            .map(|_| {
                sc.spawn(|| {
                    let mut v = Vec::new();
                    loop {
                        let i = next.fetch_add(1, Ordering::Relaxed);
                        let Some(&k) = keys.get(i) else { break };
                        v.push(mesh_chunk(grid, k));
                    }
                    v
                })
            })
            .collect();
        hs.into_iter().flat_map(|h| h.join().unwrap_or_default()).collect()
    });
    out.sort_by_key(|m| m.key);
    out
}

#[inline]
fn state(m: u8) -> u8 {
    match m {
        0 => 0,
        1 => 1,
        _ => 2,
    }
}

/// Per-cell hash of the global cell coordinate: detile seeds and the shift displacement.
fn cell_hash(gx: i32, gy: i32, gz: i32) -> u32 {
    let mut a = (gx as i64 as u64).wrapping_add(0x9e37_79b9);
    a ^= (gy as i64 as u64).wrapping_add(a >> 2).wrapping_add(a << 6).wrapping_add(0x9e37_79b9);
    let lo = a as u32;
    let mut h = (((a >> 2) as u32).wrapping_add(0x9e37_79b9).wrapping_add(lo << 6).wrapping_add(gz as u32)) ^ lo;
    h = h.wrapping_add(!(h << 15));
    h = (h ^ (h >> 10)).wrapping_mul(9);
    h ^= h >> 6;
    h = h.wrapping_add(!(h << 11));
    h ^ (h >> 16)
}

const CORNERS: [[usize; 3]; 8] = [[0, 0, 0], [1, 0, 0], [1, 1, 0], [0, 1, 0], [0, 0, 1], [1, 0, 1], [1, 1, 1], [0, 1, 1]];
const EDGES: [[usize; 6]; 12] = [
    [0, 0, 0, 1, 0, 0], [1, 0, 0, 1, 1, 0], [0, 1, 0, 1, 1, 0], [0, 0, 0, 0, 1, 0], [0, 0, 1, 1, 0, 1], [1, 0, 1, 1, 1, 1],
    [0, 1, 1, 1, 1, 1], [0, 0, 1, 0, 1, 1], [0, 0, 0, 0, 0, 1], [1, 0, 0, 1, 0, 1], [1, 1, 0, 1, 1, 1], [0, 1, 0, 0, 1, 1],
];
/// triangle index rows for (flip + diagonal) of a quad's four cells
const QUAD: [[usize; 6]; 4] = [[1, 0, 2, 2, 0, 3], [1, 2, 0, 0, 2, 3], [0, 3, 1, 1, 3, 2], [0, 1, 3, 3, 1, 2]];

struct CellV {
    pos: Vec3,
    mat: u8,
    seed: u8,
    nrm: Vec3,
}

/// Pairwise tournament over the solid corners: heavier wins, equal weights pick the lower id.
fn dominant(e: &[(u32, u8); 8]) -> u8 {
    let merge = |a: (u32, u8), b: (u32, u8)| -> (u32, u8) {
        if a.1 == b.1 {
            (a.0 + b.0, a.1)
        } else if a.0 != b.0 {
            if a.0 > b.0 { a } else { b }
        } else if a.1 < b.1 {
            a
        } else {
            b
        }
    };
    let l = merge(merge(e[0], e[1]), merge(e[2], e[3]));
    let r = merge(merge(e[4], e[5]), merge(e[6], e[7]));
    merge(l, r).1
}

fn displace(mut p: [f32; 3], r: &Rec, hash: u32) -> [f32; 3] {
    let half = 0.5;
    match r.mode {
        1 => {
            for k in 0..3 {
                p[k] += (((hash >> (8 * k)) & 255) as f32 / 255.0 * 2.0 - 1.0) * r.amp;
            }
        }
        2 => {
            for k in 0..3 {
                p[k] += (half - p[k]) * r.amp;
            }
        }
        3 => {
            for k in 0..3 {
                let t = (p[k] - half) / r.amp;
                let bias = if t > 0.0 { 0.5 } else if t < 0.0 { -0.5 } else { 0.0 };
                p[k] = (t + bias).trunc() * r.amp + half;
            }
        }
        4 => p[1] += (half - p[1]) * r.amp,
        5 => p[1] -= r.amp,
        _ => {}
    }
    [p[0].clamp(0.0, 1.0), p[1].clamp(0.0, 1.0), p[2].clamp(0.0, 1.0)]
}

/// Projection id of a triangle corner: 0..7 sides, 8..12 top and slopes, 13..17 bottom and overhangs.
fn projection_class(n: Vec3, cube: bool) -> u8 {
    let (ax, az, ny) = (n.x.abs(), n.z.abs(), n.y);
    let side4 = || -> u8 { if ax <= az { (n.z < 0.0) as u8 + 2 } else { (n.x < 0.0) as u8 } };
    if cube {
        if ny > ax && ny > az {
            8
        } else if -ax <= ny || -az <= ny {
            side4()
        } else {
            13
        }
    } else if ny > 0.9 {
        8
    } else if ny > 0.4 {
        9 + side4()
    } else if ny >= -0.6 {
        if ax <= 2.0 * az {
            if 2.0 * ax < az { (n.z < 0.0) as u8 + 2 } else { (if n.x < 0.0 { 6 } else { 4 }) + (n.z < 0.0) as u8 }
        } else {
            (n.x < 0.0) as u8
        }
    } else if ny >= -0.8 {
        14 + side4()
    } else {
        13
    }
}

fn mesh_chunk(grid: &Grid, chunk: (i32, i32, i32)) -> ChunkMesh {
    let s = grid.size;
    let center = chunk_center(grid, chunk);
    let mut out = ChunkMesh { key: chunk, center, solid: Vec::new(), water: MeshData::default() };
    let base = (chunk.0 * s, chunk.1 * s, chunk.2 * s);
    // samples cover voxels base-2 ..= base+s+1: owned quads start at base..base+s-1 and need their
    // cells' neighbours too, so a cell vertex normal is the same in two adjacent chunks
    let n = (s + 4) as usize;
    let idx = |x: usize, y: usize, z: usize| x + z * n + y * n * n;
    let mut vox = vec![(0u8, 0u8); n * n * n];
    let mut changes = false;
    let mut first = None;
    for y in 0..n {
        for z in 0..n {
            for x in 0..n {
                let v = grid.voxel(base.0 + x as i32 - 2, base.1 + y as i32 - 2, base.2 + z as i32 - 2);
                vox[idx(x, y, z)] = v;
                let st = state(v.0);
                match first {
                    None => first = Some(st),
                    Some(f) => changes |= f != st,
                }
            }
        }
    }
    if !changes {
        return out;
    }
    let c = n - 1;
    let cidx = |x: usize, y: usize, z: usize| x + z * c + y * c * c;
    let mut cell_of = vec![u32::MAX; c * c * c];
    let mut cells: Vec<CellV> = Vec::new();
    for y in 0..c {
        for z in 0..c {
            for x in 0..c {
                let mut sc = [0u8; 8];
                for (i, o) in CORNERS.iter().enumerate() {
                    sc[i] = state(vox[idx(x + o[0], y + o[1], z + o[2])].0);
                }
                if sc.iter().all(|&v| v == sc[0]) {
                    continue;
                }
                let mut acc = [0.0f32; 3];
                let mut cnt = 0.0f32;
                for e in &EDGES {
                    let a = vox[idx(x + e[0], y + e[1], z + e[2])];
                    let b = vox[idx(x + e[3], y + e[4], z + e[5])];
                    let (sa, sb) = (state(a.0), state(b.0));
                    if sa == sb {
                        continue;
                    }
                    let f = if sb < sa { (a.1 as f32 + 1.0) / 256.0 } else { 1.0 - (b.1 as f32 + 1.0) / 256.0 };
                    for k in 0..3 {
                        acc[k] += e[k] as f32 + (e[3 + k] as f32 - e[k] as f32) * f;
                    }
                    cnt += 1.0;
                }
                if cnt == 0.0 {
                    continue;
                }
                let p = [acc[0] / cnt, acc[1] / cnt, acc[2] / cnt];
                let mut ent = [(0u32, 0u8); 8];
                let mut k = 0;
                for o in &CORNERS {
                    let (m, occ) = vox[idx(x + o[0], y + o[1], z + o[2])];
                    if m > 1 {
                        ent[k] = (occ as u32 + 1, m);
                        k += 1;
                    }
                }
                let mat = if k == 0 { 1 } else { dominant(&ent) };
                let (gx, gy, gz) = (base.0 + x as i32 - 2, base.1 + y as i32 - 2, base.2 + z as i32 - 2);
                let hash = cell_hash(gx, gy, gz);
                let p = displace(p, &RECS[(mat as usize).min(22)], hash);
                let pos = Vec3::new(gx as f32 + 0.5 + p[0], gy as f32 + 0.5 + p[1], gz as f32 + 0.5 + p[2]) * VOXEL;
                cell_of[cidx(x, y, z)] = cells.len() as u32;
                cells.push(CellV { pos, mat, seed: (hash & 255) as u8, nrm: Vec3::ZERO });
            }
        }
    }
    if cells.is_empty() {
        return out;
    }

    // quads across label-changing edges. Every quad adds its area-weighted normal to its four cells;
    // only the ones starting inside this chunk are emitted.
    struct Quad {
        c: [u32; 4],
        flip: usize,
        owned: bool,
    }
    let mut quads: Vec<Quad> = Vec::new();
    let (lo, hi) = (2usize, (s + 1) as usize);
    for y in 1..n - 1 {
        for z in 1..n - 1 {
            for x in 1..n - 1 {
                let s0 = state(vox[idx(x, y, z)].0);
                let owned = (lo..=hi).contains(&x) && (lo..=hi).contains(&y) && (lo..=hi).contains(&z);
                for axis in 0..3 {
                    let s1 = match axis {
                        0 => state(vox[idx(x + 1, y, z)].0),
                        1 => state(vox[idx(x, y + 1, z)].0),
                        _ => state(vox[idx(x, y, z + 1)].0),
                    };
                    if s0 == s1 {
                        continue;
                    }
                    let (cs, flip) = match axis {
                        0 => ([(x, y, z), (x, y - 1, z), (x, y - 1, z - 1), (x, y, z - 1)], s1 < s0),
                        1 => ([(x, y, z), (x - 1, y, z), (x - 1, y, z - 1), (x, y, z - 1)], s0 < s1),
                        _ => ([(x, y, z), (x - 1, y, z), (x - 1, y - 1, z), (x, y - 1, z)], s1 < s0),
                    };
                    let ids = cs.map(|(a, b, d)| cell_of[cidx(a, b, d)]);
                    if ids.contains(&u32::MAX) {
                        continue;
                    }
                    quads.push(Quad { c: ids, flip: flip as usize, owned });
                }
            }
        }
    }
    // triangles as (cell ids, quad index, is water, partner is water)
    struct Tri {
        c: [u32; 3],
        water: bool,
        partner_water: bool,
    }
    let mut tris: Vec<Tri> = Vec::new();
    for q in &quads {
        let m = |i: usize| cells[q.c[i] as usize].mat;
        let d = if m(1) == m(3) && (m(1) == m(2) || m(1) == m(0)) { 2 } else { 0 };
        let r = QUAD[q.flip + d];
        let t = [[q.c[r[0]], q.c[r[1]], q.c[r[2]]], [q.c[r[3]], q.c[r[4]], q.c[r[5]]]];
        let w = [0, 1].map(|i| t[i].iter().any(|&c| cells[c as usize].mat == WATER));
        for i in 0..2 {
            let [a, b, cc] = t[i].map(|c| cells[c as usize].pos);
            let nn = (b - a).cross(cc - a);
            for &c in &t[i] {
                cells[c as usize].nrm += nn;
            }
            if q.owned {
                tris.push(Tri { c: t[i], water: w[i], partner_water: w[1 - i] });
            }
        }
    }
    for c in cells.iter_mut() {
        c.nrm = c.nrm.normalize_or_zero();
    }

    let emit_solid = |out: &mut ChunkMesh, c: [u32; 3], reversed: bool| {
        let [p0, p1, p2] = c.map(|i| cells[i as usize].pos);
        let tn = (p1 - p0).cross(p2 - p0).normalize_or_zero();
        if tn == Vec3::ZERO {
            return;
        }
        let (mut lay, mut prj, mut seeds) = ([0u8; 3], [0u8; 3], [0u8; 3]);
        let mut ns = [Vec3::ZERO; 3];
        for k in 0..3 {
            let cell = &cells[c[k] as usize];
            let r = &RECS[(cell.mat as usize).min(22)];
            let vn = if cell.nrm == Vec3::ZERO { tn } else { cell.nrm };
            let nk = match r.kind {
                1 => tn,
                2 if tn.dot(vn) > 0.75 => vn,
                2 => tn,
                _ => vn,
            };
            let pc = projection_class(nk, r.cube);
            lay[k] = if pc < 8 { r.side } else if pc <= 12 { r.top } else { r.bottom };
            prj[k] = pc;
            seeds[k] = cell.seed;
            ns[k] = nk;
        }
        let order: [usize; 3] = if reversed { [0, 2, 1] } else { [0, 1, 2] };
        for &k in &order {
            let nk = ns[k];
            out.solid.push(TVert {
                pos: cells[c[k] as usize].pos.into(),
                w: k as i32 + 1,
                nrm: [(127.0 * nk.x + 127.5) as u8, (127.0 * nk.y + 127.5) as u8, (127.0 * nk.z + 127.5) as u8, seeds[0]],
                lay: [lay[0], lay[1], lay[2], seeds[1]],
                prj: [prj[0], prj[1], prj[2], seeds[2]],
            });
        }
    };
    for t in &tris {
        if t.water {
            let [p0, p1, p2] = t.c.map(|i| cells[i as usize].pos);
            let tn = (p1 - p0).cross(p2 - p0).normalize_or_zero();
            let i0 = out.water.vertices.len() as u32;
            for &ci in &t.c {
                let cell = &cells[ci as usize];
                let nrm = if cell.nrm == Vec3::ZERO { tn } else { cell.nrm };
                out.water.vertices.push(Vertex { pos: (cell.pos - center).into(), normal: nrm.into(), uv: [0.0; 2], color: [255; 4] });
            }
            out.water.indices.extend_from_slice(&[i0, i0 + 1, i0 + 2]);
        } else {
            emit_solid(&mut out, t.c, false);
            if t.partner_water {
                // shoreline wall: the solid half of a quad whose other half is water shows from both sides
                emit_solid(&mut out, t.c, true);
            }
        }
    }
    out
}

pub fn chunk_center(grid: &Grid, c: (i32, i32, i32)) -> Vec3 {
    let s = grid.size as f32 * VOXEL;
    Vec3::new((c.0 as f32 + 0.5) * s, (c.1 as f32 + 0.5) * s, (c.2 as f32 + 0.5) * s)
}

// >> tests
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hash_matches_engine_reference() {
        assert_eq!(cell_hash(0, 0, 0), 0xbbd5_f441);
        assert_eq!(cell_hash(1, 2, 3), 0xa364_a2ef);
    }

    #[test]
    fn sphere_is_closed_and_outward() {
        // a 20 voxel ball inside one chunk: every edge shared by exactly two triangles
        let mut vox = vec![(0u8, 0u8); 32 * 32 * 32];
        for y in 0..32i32 {
            for z in 0..32i32 {
                for x in 0..32i32 {
                    let d = ((x as f32 - 15.5).powi(2) + (y as f32 - 15.5).powi(2) + (z as f32 - 15.5).powi(2)).sqrt();
                    if d < 7.5 {
                        vox[(x + z * 32 + y * 1024) as usize] = (2, 255);
                    } else if d < 8.5 {
                        vox[(x + z * 32 + y * 1024) as usize] = (2, (255.0 * (8.5 - d)) as u8);
                    }
                }
            }
        }
        let mut chunks = HashMap::new();
        chunks.insert((0, 0, 0), vox);
        let m = mesh_chunk(&Grid { size: 32, chunks }, (0, 0, 0));
        assert!(m.solid.len() > 300);
        let c = Vec3::splat(16.0 * VOXEL);
        let mut edges: HashMap<([i32; 3], [i32; 3]), u32> = HashMap::new();
        for t in m.solid.chunks_exact(3) {
            let p = |i: usize| Vec3::from(t[i].pos);
            let n = (p(1) - p(0)).cross(p(2) - p(0));
            assert!(n.dot((p(0) + p(1) + p(2)) / 3.0 - c) > 0.0, "inward triangle");
            let q = |i: usize| [(p(i).x * 100.0) as i32, (p(i).y * 100.0) as i32, (p(i).z * 100.0) as i32];
            for i in 0..3 {
                let (a, b) = (q(i), q((i + 1) % 3));
                *edges.entry(if a < b { (a, b) } else { (b, a) }).or_default() += 1;
            }
        }
        assert!(edges.values().all(|&n| n == 2), "open or non-manifold edges");
    }
}

// >> end << //
