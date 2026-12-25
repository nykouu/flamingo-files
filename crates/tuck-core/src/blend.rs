// SPDX-License-Identifier: GPL-3.0-or-later
//! Blender's .blend files, read without Blender: the meshes of the objects
//! in them (for the 3D model viewer) and the preview image Blender saves
//! in them (for thumbnails).
//!
//! A .blend file is Blender's memory written out as blocks: each block has
//! a code, the address it had in memory (pointers in other blocks name it
//! by that address), and the index of its struct in the file's own "SDNA",
//! a description of every struct's fields that Blender writes in the file.
//! So the fields are found by name in that description, which is how this
//! keeps working across Blender versions:
//!
//! - the file header and block headers: Blender's
//!   `blenloader_core/BLO_core_blend_header.hh` and `BLO_core_bhead.hh`
//!   (12-byte header with 20/24-byte blocks; since Blender 5.0 a 17-byte
//!   header with 32-byte blocks); gzip (older) or zstd (3.0 and later)
//!   compressed files;
//! - meshes (`DNA_mesh_types.h`): vertex positions from Blender 5's
//!   attribute storage, the "position" layer (3.5 to 4.x) or `mvert`
//!   (older); faces from `face_offset_indices` and ".corner_vert" (3.6 and
//!   later), `mpoly`/`mloop` (2.63 to 3.5) or `mface` (older);
//! - objects (`DNA_object_types.h`): location, rotation (quaternion, axis
//!   and angle, or Euler in any order), scale and parent, as Blender
//!   composes them. Modifiers, curves, instances and the like are not
//!   evaluated (that needs Blender);
//! - the preview: the `TEST` block (width, height, RGBA rows bottom-up), as
//!   Blender's own thumbnailer reads it (`blendthumb_extract.cc`).

use crate::i18n::t;
use crate::tr;
use std::collections::HashMap;
use std::io::Read;
use std::path::Path;

use crate::model3d::{Material, Mesh, Texture, to_srgb};

/// A .blend file, decompressed and split into blocks.
pub struct Blend {
    data: Vec<u8>,
    ptr: usize,
    blocks: Vec<Block>,
    /// The blocks written at each address. Since Blender 4 the addresses
    /// are made up per ID (an object, a mesh…), so the same one can name a
    /// block in each of several IDs: the one in the same ID is meant.
    by_addr: HashMap<u64, Vec<usize>>,
    /// Per block, the ID block it belongs to (the last one before it).
    owner: Vec<usize>,
    dna: Dna,
    /// The file's folder: where "//"-relative texture paths start.
    dir: Option<std::path::PathBuf>,
}

#[derive(Clone, Copy)]
struct Block {
    code: [u8; 4],
    sdna: usize,
    old: u64,
    start: usize,
    len: usize,
}

#[derive(Default)]
struct Dna {
    types: Vec<String>,
    tlen: Vec<usize>,
    /// Per struct: its type index and its fields.
    structs: Vec<(usize, Vec<Field>)>,
    by_type: HashMap<String, usize>,
}

#[derive(Clone)]
struct Field {
    name: String,
    ty: usize,
    ptr: bool,
    count: usize,
    offset: usize,
}

/// A mesh's vertex positions and triangles.
/// A mesh's vertex positions, triangles, and for each triangle the
/// corners it was cut from and the face's material slot.
struct Geometry {
    pos: Vec<[f32; 3]>,
    tris: Vec<[u32; 3]>,
    tri_corners: Vec<[u32; 3]>,
    tri_slots: Vec<u32>,
}

/// Decompressed .blend files bigger than this aren't read.
const MAX_BYTES: u64 = 1024 * 1024 * 1024;

pub fn is_blend(data: &[u8]) -> bool {
    data.starts_with(b"BLENDER")
}

/// The file's bytes, decompressed (gzip or zstd) if it is compressed.
pub fn read_file(path: &Path) -> Result<Vec<u8>, String> {
    let raw = std::fs::read(path).map_err(|e| e.to_string())?;
    if raw.starts_with(&[0x28, 0xb5, 0x2f, 0xfd]) {
        let mut out = Vec::new();
        zstd::stream::read::Decoder::new(&raw[..])
            .map_err(|e| e.to_string())?
            .take(MAX_BYTES)
            .read_to_end(&mut out)
            .map_err(|e| tr!("Couldn't decompress the file: {}", e))?;
        return Ok(out);
    }
    if raw.starts_with(&[0x1f, 0x8b]) {
        let mut out = Vec::new();
        flate2::read::MultiGzDecoder::new(&raw[..]).take(MAX_BYTES).read_to_end(&mut out).map_err(|e| tr!("Couldn't decompress the file: {}", e))?;
        return Ok(out);
    }
    Ok(raw)
}

fn le_i32(d: &[u8], at: usize) -> Option<i32> {
    d.get(at..at + 4).map(|b| i32::from_le_bytes(b.try_into().expect("4")))
}
fn le_u32(d: &[u8], at: usize) -> Option<u32> {
    d.get(at..at + 4).map(|b| u32::from_le_bytes(b.try_into().expect("4")))
}
fn le_u64(d: &[u8], at: usize) -> Option<u64> {
    d.get(at..at + 8).map(|b| u64::from_le_bytes(b.try_into().expect("8")))
}
fn le_i64(d: &[u8], at: usize) -> Option<i64> {
    d.get(at..at + 8).map(|b| i64::from_le_bytes(b.try_into().expect("8")))
}
fn le_u16(d: &[u8], at: usize) -> Option<u16> {
    d.get(at..at + 2).map(|b| u16::from_le_bytes(b.try_into().expect("2")))
}
fn le_f32(d: &[u8], at: usize) -> Option<f32> {
    d.get(at..at + 4).map(|b| f32::from_le_bytes(b.try_into().expect("4")))
}

impl Blend {
    pub fn open(path: &Path) -> Result<Blend, String> {
        let mut b = Blend::parse(read_file(path)?)?;
        b.dir = path.parent().map(Path::to_path_buf);
        Ok(b)
    }

    pub fn parse(data: Vec<u8>) -> Result<Blend, String> {
        if !is_blend(&data) || data.len() < 12 {
            return Err(t("Not a Blender file.").into());
        }
        // (header: see the module's notes)
        let (ptr, large, header) = match data[7] {
            b'_' => (4, false, 12),
            b'-' => (8, false, 12),
            _ => {
                let size: usize = std::str::from_utf8(&data[7..9]).ok().and_then(|s| s.parse().ok()).ok_or(t("An unknown kind of Blender file."))?;
                if data.get(9) != Some(&b'-') || &data[10..12] != b"01" {
                    return Err(t("This Blender file is from a newer Blender than this preview knows.").into());
                }
                (8, true, size)
            }
        };
        let endian = if large { data[12] } else { data[8] };
        if endian != b'v' {
            return Err(t("Big-endian Blender files can't be previewed.").into());
        }
        let mut blocks = Vec::new();
        let mut pos = header;
        loop {
            let (code, len, old, sdna, nr, head) = if large {
                (
                    data.get(pos..pos + 4).ok_or(t("The file is cut short."))?,
                    le_i64(&data, pos + 16).ok_or(t("The file is cut short."))?,
                    le_u64(&data, pos + 8).unwrap_or(0),
                    le_i32(&data, pos + 4).unwrap_or(0),
                    le_i64(&data, pos + 24).unwrap_or(0),
                    32,
                )
            } else if ptr == 8 {
                (
                    data.get(pos..pos + 4).ok_or(t("The file is cut short."))?,
                    i64::from(le_i32(&data, pos + 4).ok_or(t("The file is cut short."))?),
                    le_u64(&data, pos + 8).unwrap_or(0),
                    le_i32(&data, pos + 16).unwrap_or(0),
                    i64::from(le_i32(&data, pos + 20).unwrap_or(0)),
                    24,
                )
            } else {
                (
                    data.get(pos..pos + 4).ok_or(t("The file is cut short."))?,
                    i64::from(le_i32(&data, pos + 4).ok_or(t("The file is cut short."))?),
                    u64::from(le_u32(&data, pos + 8).unwrap_or(0)),
                    le_i32(&data, pos + 12).unwrap_or(0),
                    i64::from(le_i32(&data, pos + 16).unwrap_or(0)),
                    20,
                )
            };
            let code: [u8; 4] = code.try_into().expect("4");
            if &code == b"ENDB" {
                break;
            }
            let start = pos + head;
            let len = usize::try_from(len).map_err(|_| t("A damaged Blender file."))?;
            if start + len > data.len() {
                break;
            }
            let _ = nr;
            blocks.push(Block { code, sdna: sdna.max(0) as usize, old, start, len });
            pos = start + len;
        }
        let dna = blocks.iter().find(|b| &b.code == b"DNA1").map(|b| Dna::parse(&data[b.start..b.start + b.len], ptr)).transpose()?.ok_or("This Blender file has no description of its data.")?;
        let mut by_addr: HashMap<u64, Vec<usize>> = HashMap::new();
        for (i, b) in blocks.iter().enumerate().filter(|(_, b)| b.old != 0) {
            by_addr.entry(b.old).or_default().push(i);
        }
        // (an ID block's code is two letters: "OB", "ME"…)
        let mut owner = Vec::with_capacity(blocks.len());
        let mut cur = 0;
        for (i, b) in blocks.iter().enumerate() {
            if b.code[2] == 0 && b.code[3] == 0 && b.code[0] != 0 {
                cur = i;
            }
            owner.push(cur);
        }
        Ok(Blend { data, ptr, blocks, by_addr, owner, dna, dir: None })
    }

    /// The preview Blender saved in the file: (width, height, RGBA rows
    /// top-down).
    pub fn preview(&self) -> Option<(u32, u32, Vec<u8>)> {
        let b = self.blocks.iter().find(|b| &b.code == b"TEST")?;
        let d = &self.data[b.start..b.start + b.len];
        let (w, h) = (le_i32(d, 0)?, le_i32(d, 4)?);
        if w <= 0 || h <= 0 || w > 2048 || h > 2048 {
            return None;
        }
        let (w, h) = (w as usize, h as usize);
        let px = d.get(8..8 + w * h * 4)?;
        let mut out = Vec::with_capacity(px.len());
        for row in px.chunks_exact(w * 4).rev() {
            out.extend_from_slice(row);
        }
        Some((w as u32, h as u32, out))
    }

    /// Every mesh object's triangles, in world space, Y up (as the viewer
    /// draws; Blender's Z is up). Meshes no object uses are drawn as they
    /// are, so a file of meshes alone still shows something.
    pub fn mesh(&self) -> Result<Mesh, String> {
        let mut out = Mesh::default();
        // material blocks already turned into the mesh's materials
        let mut materials: HashMap<usize, u32> = HashMap::new();
        let mut used = Vec::new();
        for (i, b) in self.blocks.iter().enumerate() {
            if &b.code[..2] != b"OB" || self.struct_name(b.sdna) != Some("Object") {
                continue;
            }
            let Some(data) = self.ptr_at(i, 0, t("Object"), "data") else { continue };
            let Some(mi) = self.resolve(data, i) else { continue };
            if self.struct_name(self.blocks[mi].sdna) != Some(t("Mesh")) {
                continue;
            }
            let Some(world) = self.world_matrix(i, 0) else { continue };
            if let Ok(g) = self.mesh_data(mi) {
                self.append_surface(&mut out, mi, &g, &mut materials);
                append(&mut out, &g.pos, &g.tris, &world);
                used.push(mi);
            }
        }
        if out.triangles.is_empty() {
            for (i, b) in self.blocks.iter().enumerate() {
                if &b.code[..2] == b"ME" && !used.contains(&i) && self.struct_name(b.sdna) == Some("Mesh")
                    && let Ok(g) = self.mesh_data(i) {
                        self.append_surface(&mut out, i, &g, &mut materials);
                        append(&mut out, &g.pos, &g.tris, &IDENTITY);
                    }
            }
        }
        if out.triangles.is_empty() {
            return Err(t("This Blender file has no meshes to show.").into());
        }
        // (no texture coordinates anywhere: the list goes, as for others)
        if out.tri_uvs.iter().all(|t| *t == [[0.0; 2]; 3]) {
            out.tri_uvs.clear();
        }
        Ok(out)
    }

    // ---------------------------------------------------------- surfaces

    /// A mesh's texture coordinates and materials, for the triangles
    /// `append` is about to add.
    fn append_surface(&self, out: &mut Mesh, mi: usize, g: &Geometry, materials: &mut HashMap<usize, u32>) {
        let uvs = self.corner_uvs(mi, g);
        let slots = self.material_slots(mi);
        for (corners, face) in g.tri_corners.iter().zip(&g.tri_slots) {
            out.tri_uvs.push(match &uvs {
                Some(uv) => corners.map(|c| uv.get(c as usize).copied().unwrap_or([0.0, 0.0])),
                None => [[0.0; 2]; 3],
            });
            let slot = *face as usize;
            let material = slots.get(slot).copied().flatten().map(|ma| {
                *materials.entry(ma).or_insert_with(|| {
                    out.materials.push(self.material(ma));
                    out.materials.len() as u32 - 1
                })
            });
            let index = material.unwrap_or_else(|| {
                *materials.entry(usize::MAX).or_insert_with(|| {
                    out.materials.push(Material { color: crate::model3d::CLAY, texture: None });
                    out.materials.len() as u32 - 1
                })
            });
            out.tri_materials.push(index);
        }
    }

    /// The mesh's active UV map, per corner (rows down, as pictures).
    fn corner_uvs(&self, mi: usize, g: &Geometry) -> Option<Vec<[f32; 2]>> {
        let corners = self.first_int(mi, t("Mesh"), &["corners_num", "totloop"]).unwrap_or(0).max(0) as usize;
        let max = g.tri_corners.iter().flatten().copied().max().map_or(0, |m| m as usize + 1);
        if corners == 0 || max == 0 {
            return None;
        }
        let active = ["active_uv_map_attribute", "default_uv_map_attribute"].iter().find_map(|f| self.string_at(mi, 0, t("Mesh"), f)).filter(|n| !n.is_empty());
        let names: Vec<String> = active.into_iter().chain(["UVMap".to_string()]).collect();
        let raw = names.iter().find_map(|n| self.attribute(mi, n, &["corner_data", "ldata"], corners * 8))?;
        Some(raw.as_chunks::<8>().0.iter().map(|c| {
            let u = f32::from_le_bytes(c[..4].try_into().expect("4"));
            let v = f32::from_le_bytes(c[4..].try_into().expect("4"));
            [u, 1.0 - v]
        }).collect())
    }

    /// Per material slot, the Material block (None: an empty slot).
    fn material_slots(&self, mi: usize) -> Vec<Option<usize>> {
        let n = self.int_at(mi, 0, t("Mesh"), "totcol").unwrap_or(0).max(0) as usize;
        let Some((bi, bytes)) = self.ptr_at(mi, 0, t("Mesh"), "mat").and_then(|p| self.block_of(p, mi)) else { return Vec::new() };
        (0..n)
            .map(|k| {
                let p = if self.ptr == 8 { le_u64(bytes, k * 8) } else { le_u32(bytes, k * 4).map(u64::from) };
                p.filter(|p| *p != 0).and_then(|p| self.resolve(p, bi)).filter(|&b| self.struct_name(self.blocks[b].sdna) == Some(t("Material")))
            })
            .collect()
    }

    /// A material's base colour: what feeds its Principled BSDF's Base
    /// Color (an Image Texture node's picture, else the colour set there),
    /// else its viewport colour.
    fn material(&self, ma: usize) -> Material {
        let rgb = |c: &[f32]| [to_srgb(c[0]), to_srgb(c[1]), to_srgb(c[2])];
        let viewport = ["r", "g", "b"].iter().map(|f| self.floats_at(ma, 0, "Material", f).and_then(|v| v.first().copied())).collect::<Option<Vec<f32>>>();
        let mut m = Material { color: viewport.as_deref().map_or(crate::model3d::CLAY, rgb), texture: None };
        let Some(nt) = self.ptr_at(ma, 0, t("Material"), "nodetree").and_then(|p| self.resolve(p, ma)) else { return m };
        // the Principled BSDF and its Base Color socket
        let nodes = self.list(nt, "bNodeTree", "nodes.first", "bNode");
        let Some(bsdf) = nodes.iter().copied().find(|&n| self.string_at(n, 0, "bNode", "idname").as_deref() == Some("ShaderNodeBsdfPrincipled")) else { return m };
        let base = self.list(bsdf, "bNode", "inputs.first", "bNodeSocket").into_iter().find(|&s| self.string_at(s, 0, "bNodeSocket", "identifier").as_deref() == Some(t("Base Color")));
        if let Some(v) = base.and_then(|s| self.ptr_at(s, 0, "bNodeSocket", "default_value")).and_then(|p| self.resolve(p, nt)).and_then(|b| self.floats_at(b, 0, "bNodeSocketValueRGBA", "value")).filter(|v| v.len() >= 3) {
            m.color = rgb(&v);
        }
        // what is linked into it: an Image Texture node's picture
        let base_addr = base.map(|s| self.blocks[s].old);
        for link in self.list(nt, "bNodeTree", "links.first", "bNodeLink") {
            let to = self.ptr_at(link, 0, "bNodeLink", "tosock");
            if to.is_none() || to != base_addr {
                continue;
            }
            let from = self.ptr_at(link, 0, "bNodeLink", "fromnode").and_then(|p| self.resolve(p, nt));
            let image = from
                .filter(|&n| self.string_at(n, 0, "bNode", "idname").as_deref() == Some("ShaderNodeTexImage"))
                .and_then(|n| self.ptr_at(n, 0, "bNode", "id"))
                .and_then(|p| self.resolve(p, nt));
            if let Some(t) = image.and_then(|im| self.image(im)) {
                m.texture = Some(std::sync::Arc::new(t));
                // (Blender multiplies nothing in: the picture as it is)
                m.color = [1.0; 3];
            }
        }
        m
    }

    /// An Image's picture: packed in the file, else the file it names
    /// ("//" is the .blend's folder).
    fn image(&self, im: usize) -> Option<Texture> {
        let packed = self.ptr_at(im, 0, t("Image"), "packedfile").or_else(|| {
            let ipf = self.ptr_at(im, 0, t("Image"), "packedfiles.first").and_then(|p| self.resolve(p, im))?;
            self.ptr_at(ipf, 0, "ImagePackedFile", "packedfile")
        });
        if let Some(pf) = packed.and_then(|p| self.resolve(p, im)) {
            let size = self.int_at(pf, 0, "PackedFile", "size").unwrap_or(0).max(0) as usize;
            if let Some((_, data)) = self.ptr_at(pf, 0, "PackedFile", "data").and_then(|p| self.block_of(p, pf)) {
                let data = if size > 0 && size <= data.len() { &data[..size] } else { data };
                if let Some(t) = Texture::decode(data) {
                    return Some(t);
                }
            }
        }
        let name = ["filepath", "name"].iter().find_map(|f| self.string_at(im, 0, t("Image"), f)).filter(|n| !n.is_empty())?;
        let path = match name.strip_prefix("//") {
            Some(rel) => self.dir.as_ref()?.join(rel.replace('\\', "/")),
            None => std::path::PathBuf::from(&name),
        };
        Texture::decode(&std::fs::read(path).ok()?)
    }

    /// The blocks of a linked list (ListBase `first` at `path` in `st`,
    /// each item's `next`), at most a few thousand.
    fn list(&self, bi: usize, st: &str, path: &str, item: &str) -> Vec<usize> {
        let mut out = Vec::new();
        let mut cur = self.ptr_at(bi, 0, st, path).and_then(|p| self.resolve(p, bi));
        while let Some(b) = cur {
            if out.len() > 4096 || out.contains(&b) {
                break;
            }
            out.push(b);
            cur = self.ptr_at(b, 0, item, "next").and_then(|p| self.resolve(p, b));
        }
        out
    }

    // ------------------------------------------------------------- DNA

    fn struct_name(&self, sdna: usize) -> Option<&str> {
        self.dna.structs.get(sdna).map(|(t, _)| self.dna.types[*t].as_str())
    }

    fn struct_size(&self, sdna: usize) -> usize {
        self.dna.structs.get(sdna).map(|(t, _)| self.dna.tlen[*t]).unwrap_or(0)
    }

    /// A field of the struct named `st` (or of a struct nested in it,
    /// "vert_data.layers" style).
    fn field(&self, st: &str, path: &str) -> Option<Field> {
        let mut sdna = *self.dna.by_type.get(st)?;
        let mut offset = 0;
        let mut parts = path.split('.').peekable();
        while let Some(name) = parts.next() {
            let f = self.dna.structs[sdna].1.iter().find(|f| f.name == name)?.clone();
            offset += f.offset;
            if parts.peek().is_none() {
                return Some(Field { offset, ..f });
            }
            sdna = *self.dna.by_type.get(&self.dna.types[f.ty])?;
        }
        None
    }

    /// Where a field of the `index`-th struct in block `bi` is in the file.
    fn at(&self, bi: usize, index: usize, st: &str, path: &str) -> Option<(usize, Field)> {
        let b = &self.blocks[bi];
        let f = self.field(st, path)?;
        let size = self.dna.by_type.get(st).map(|s| self.struct_size(*s))?;
        let at = b.start + index * size + f.offset;
        (at < b.start + b.len).then_some((at, f))
    }

    fn is_id(&self, i: usize) -> bool {
        self.owner[i] == i
    }

    /// The block a pointer read in block `from` names: the one in the same
    /// ID, else an ID itself (a pointer to another ID), else any.
    fn resolve(&self, ptr: u64, from: usize) -> Option<usize> {
        let c = self.by_addr.get(&ptr)?;
        let own = self.owner[from];
        c.iter().find(|&&i| self.owner[i] == own).or_else(|| c.iter().find(|&&i| self.is_id(i))).or(c.first()).copied()
    }

    fn ptr_at(&self, bi: usize, index: usize, st: &str, path: &str) -> Option<u64> {
        let (at, f) = self.at(bi, index, st, path)?;
        if !f.ptr {
            return None;
        }
        let p = if self.ptr == 8 { le_u64(&self.data, at)? } else { u64::from(le_u32(&self.data, at)?) };
        (p != 0).then_some(p)
    }

    fn int_at(&self, bi: usize, index: usize, st: &str, path: &str) -> Option<i64> {
        let (at, f) = self.at(bi, index, st, path)?;
        match self.dna.tlen[f.ty] {
            1 => self.data.get(at).map(|v| i64::from(*v as i8)),
            2 => le_u16(&self.data, at).map(|v| i64::from(v as i16)),
            4 => le_i32(&self.data, at).map(i64::from),
            8 => le_i64(&self.data, at),
            _ => None,
        }
    }

    fn floats_at(&self, bi: usize, index: usize, st: &str, path: &str) -> Option<Vec<f32>> {
        let (at, f) = self.at(bi, index, st, path)?;
        if self.dna.types[f.ty] != "float" {
            return None;
        }
        (0..f.count).map(|i| le_f32(&self.data, at + i * 4)).collect()
    }

    fn string_at(&self, bi: usize, index: usize, st: &str, path: &str) -> Option<String> {
        let (at, f) = self.at(bi, index, st, path)?;
        let bytes = if f.ptr {
            let p = if self.ptr == 8 { le_u64(&self.data, at)? } else { u64::from(le_u32(&self.data, at)?) };
            let b = self.blocks[self.resolve(p, bi)?];
            &self.data[b.start..b.start + b.len]
        } else {
            self.data.get(at..at + f.count)?
        };
        let end = bytes.iter().position(|c| *c == 0).unwrap_or(bytes.len());
        Some(String::from_utf8_lossy(&bytes[..end]).into_owned())
    }

    /// The first of several names a field has had over Blender's versions.
    fn first_int(&self, bi: usize, st: &str, names: &[&str]) -> Option<i64> {
        names.iter().find_map(|n| self.int_at(bi, 0, st, n))
    }

    /// The block a pointer read in block `from` names, and its bytes.
    fn block_of(&self, ptr: u64, from: usize) -> Option<(usize, &[u8])> {
        let i = self.resolve(ptr, from)?;
        let b = &self.blocks[i];
        Some((i, &self.data[b.start..b.start + b.len]))
    }

    // ------------------------------------------------------------ meshes

    /// A mesh's vertex positions and triangles (faces as fans).
    fn mesh_data(&self, mi: usize) -> Result<Geometry, String> {
        let verts = self.first_int(mi, t("Mesh"), &["verts_num", "totvert"]).unwrap_or(0).max(0) as usize;
        let faces = self.first_int(mi, t("Mesh"), &["faces_num", "totpoly"]).unwrap_or(0).max(0) as usize;
        let corners = self.first_int(mi, t("Mesh"), &["corners_num", "totloop"]).unwrap_or(0).max(0) as usize;
        let positions: Vec<[f32; 3]> = {
            let raw = self
                .attribute(mi, "position", &["vert_data", "vdata"], verts * 12)
                .or_else(|| self.ptr_at(mi, 0, t("Mesh"), "mvert").and_then(|p| self.struct_array_floats(p, mi, "MVert", "co", verts)))
                .ok_or(t("A mesh without vertex positions."))?;
            raw.as_chunks::<12>()
                .0
                .iter()
                .take(verts)
                .map(|c| [0, 4, 8].map(|o| f32::from_le_bytes(c[o..o + 4].try_into().expect("4"))))
                .collect()
        };
        let n = positions.len() as u32;
        let (mut tris, mut tri_corners, mut tri_slots) = (Vec::new(), Vec::new(), Vec::new());
        // a face: its vertices, its first corner, its material slot
        let mut fan = |poly: &[u32], first: u32, slot: u32| {
            if poly.len() >= 3 && poly.iter().all(|v| *v < n) {
                for k in 1..poly.len() - 1 {
                    tris.push([poly[0], poly[k], poly[k + 1]]);
                    tri_corners.push([first, first + k as u32, first + k as u32 + 1]);
                    tri_slots.push(slot);
                }
            }
        };
        // each face's material slot (the "material_index" attribute)
        let slots: Vec<u32> = self
            .attribute(mi, "material_index", &["face_data", "pdata"], faces * 4)
            .map(|b| b.as_chunks::<4>().0.iter().map(|c| i32::from_le_bytes(*c).max(0) as u32).collect())
            .or_else(|| self.ptr_at(mi, 0, t("Mesh"), "mpoly").and_then(|p| self.struct_array_ints(p, mi, "MPoly", "mat_nr", faces)).map(|v| v.into_iter().map(|x| x.max(0) as u32).collect()))
            .unwrap_or_default();
        let slot = |f: usize| slots.get(f).copied().unwrap_or(0);
        // corner → vertex
        let corner_verts: Option<Vec<u32>> = self
            .attribute(mi, ".corner_vert", &["corner_data", "ldata"], corners * 4)
            .map(|b| b.as_chunks::<4>().0.iter().take(corners).map(|c| u32::from_le_bytes(*c)).collect())
            .or_else(|| self.ptr_at(mi, 0, t("Mesh"), "mloop").and_then(|p| self.struct_array_ints(p, mi, "MLoop", "v", corners)).map(|v| v.into_iter().map(|x| x as u32).collect()));
        if let (Some(cv), Some(offs)) = (&corner_verts, ["face_offset_indices", "poly_offset_indices"].iter().find_map(|f| self.ptr_at(mi, 0, t("Mesh"), f)).and_then(|p| self.block_of(p, mi))) {
            // 3.6 and later: face i is corners offsets[i]..offsets[i+1]
            let offs: Vec<usize> = offs.1.as_chunks::<4>().0.iter().take(faces + 1).map(|c| i32::from_le_bytes(*c).max(0) as usize).collect();
            for (f, w) in offs.windows(2).enumerate() {
                if let Some(poly) = cv.get(w[0]..w[1]) {
                    fan(poly, w[0] as u32, slot(f));
                }
            }
        } else if let (Some(cv), Some(p)) = (&corner_verts, self.ptr_at(mi, 0, t("Mesh"), "mpoly")) {
            // 2.63 to 3.5: MPoly's loopstart and totloop
            let starts = self.struct_array_ints(p, mi, "MPoly", "loopstart", faces).unwrap_or_default();
            let lens = self.struct_array_ints(p, mi, "MPoly", "totloop", faces).unwrap_or_default();
            for (f, (s, l)) in starts.iter().zip(&lens).enumerate() {
                if let Some(poly) = cv.get((*s).max(0) as usize..(*s + *l).max(0) as usize) {
                    fan(poly, (*s).max(0) as u32, slot(f));
                }
            }
        } else if let Some(p) = self.ptr_at(mi, 0, t("Mesh"), "mface") {
            // older: MFace's v1..v4 (v4 0 for a triangle); no corners
            let tot = self.first_int(mi, t("Mesh"), &["totface", "totface_legacy"]).unwrap_or(0).max(0) as usize;
            let vs: Vec<Vec<i64>> = ["v1", "v2", "v3", "v4"].iter().map(|f| self.struct_array_ints(p, mi, "MFace", f, tot).unwrap_or_default()).collect();
            for i in 0..vs[0].len().min(vs[1].len()).min(vs[2].len()) {
                let mut poly = vec![vs[0][i] as u32, vs[1][i] as u32, vs[2][i] as u32];
                if vs[3].get(i).is_some_and(|v| *v != 0) {
                    poly.push(vs[3][i] as u32);
                }
                fan(&poly, 0, 0);
            }
        }
        Ok(Geometry { pos: positions, tris, tri_corners, tri_slots })
    }

    /// A named attribute's values, `bytes` of them: from Blender 5's
    /// attribute storage, else from a CustomData layer of that name.
    fn attribute(&self, mi: usize, name: &str, custom_data: &[&str], bytes: usize) -> Option<Vec<u8>> {
        if bytes == 0 {
            return None;
        }
        // AttributeStorage (DNA_attribute_types.h): Attribute { name,
        // data_type, domain, storage_type (0 array, 1 single), data }
        if let (Some(arr), Some(num)) = (
            self.ptr_at(mi, 0, t("Mesh"), "attribute_storage.dna_attributes"),
            self.int_at(mi, 0, t("Mesh"), "attribute_storage.dna_attributes_num"),
        ) && let Some((ai, _)) = self.block_of(arr, mi)
        {
            for k in 0..num.max(0) as usize {
                if self.string_at(ai, k, t("Attribute"), "name").as_deref() != Some(name) {
                    continue;
                }
                let storage = self.int_at(ai, k, t("Attribute"), "storage_type").unwrap_or(0);
                let holder = self.ptr_at(ai, k, t("Attribute"), "data")?;
                let (hi, _) = self.block_of(holder, mi)?;
                let st = if storage == 1 { "AttributeSingle" } else { "AttributeArray" };
                let (_, values) = self.block_of(self.ptr_at(hi, 0, st, "data")?, mi)?;
                let single = storage == 1 || self.int_at(hi, 0, "AttributeArray", "is_single").unwrap_or(0) != 0;
                return Some(if single {
                    // one value for every element
                    let one = &values[..values.len().min(bytes)];
                    let n = bytes / one.len().max(1);
                    one.repeat(n)
                } else {
                    values.get(..bytes)?.to_vec()
                });
            }
        }
        // CustomData { CustomDataLayer *layers; … int totlayer; } and
        // CustomDataLayer { type, …, char name[], void *data }
        for cd in custom_data {
            let (Some(layers), Some(tot)) =
                (self.ptr_at(mi, 0, t("Mesh"), &format!("{cd}.layers")), self.int_at(mi, 0, t("Mesh"), &format!("{cd}.totlayer")))
            else {
                continue;
            };
            let Some((li, _)) = self.block_of(layers, mi) else { continue };
            for k in 0..tot.max(0) as usize {
                if self.string_at(li, k, "CustomDataLayer", "name").as_deref() == Some(name)
                    && let Some(d) = self.ptr_at(li, k, "CustomDataLayer", "data")
                    && let Some((_, values)) = self.block_of(d, mi)
                {
                    return values.get(..bytes).map(<[u8]>::to_vec);
                }
            }
        }
        None
    }

    /// `count` structs `st` at `ptr`: a float array field of each, packed.
    fn struct_array_floats(&self, ptr: u64, from: usize, st: &str, field: &str, count: usize) -> Option<Vec<u8>> {
        let (bi, _) = self.block_of(ptr, from)?;
        let mut out = Vec::with_capacity(count * 12);
        for i in 0..count {
            for v in self.floats_at(bi, i, st, field)? {
                out.extend(v.to_le_bytes());
            }
        }
        Some(out)
    }

    fn struct_array_ints(&self, ptr: u64, from: usize, st: &str, field: &str, count: usize) -> Option<Vec<i64>> {
        let (bi, _) = self.block_of(ptr, from)?;
        (0..count).map(|i| self.int_at(bi, i, st, field)).collect()
    }

    // ----------------------------------------------------------- objects

    /// An object's matrix in the world: its parent's, times its parent
    /// inverse, times its own location, rotation and scale.
    fn world_matrix(&self, oi: usize, depth: u32) -> Option<M4> {
        let f3 = |name: &str, alt: &str, def: [f32; 3]| -> [f32; 3] {
            self.floats_at(oi, 0, t("Object"), name).or_else(|| self.floats_at(oi, 0, t("Object"), alt)).and_then(|v| v.try_into().ok()).unwrap_or(def)
        };
        let loc = f3("loc", "loc", [0.0; 3]);
        let dloc = f3("dloc", "dloc", [0.0; 3]);
        let scale = f3("scale", "size", [1.0; 3]);
        let dscale = f3("dscale", "dsize", [1.0; 3]);
        let mode = self.int_at(oi, 0, t("Object"), "rotmode").unwrap_or(1);
        let rot = match mode {
            0 => {
                let q = self.floats_at(oi, 0, t("Object"), "quat").unwrap_or(vec![1.0, 0.0, 0.0, 0.0]);
                quat_matrix([q[0], q[1], q[2], q[3]])
            }
            -1 => {
                let axis = f3("rotAxis", "rotAxis", [0.0, 1.0, 0.0]);
                let angle = self.floats_at(oi, 0, t("Object"), "rotAngle").and_then(|v| v.first().copied()).unwrap_or(0.0);
                axis_angle_matrix(axis, angle)
            }
            m => euler_matrix(f3("rot", "rot", [0.0; 3]), m),
        };
        let mut local = rot;
        for (c, row) in local.iter_mut().enumerate().take(3) {
            let s = scale[c] * dscale[c];
            for v in row.iter_mut().take(3) {
                *v *= s;
            }
        }
        // (columns are the matrix's axes: local[c] is column c)
        local[3] = [loc[0] + dloc[0], loc[1] + dloc[1], loc[2] + dloc[2], 1.0];
        let parent = self.ptr_at(oi, 0, t("Object"), "parent").and_then(|p| self.resolve(p, oi));
        match parent {
            Some(pi) if depth < 64 && self.struct_name(self.blocks[pi].sdna) == Some(t("Object")) => {
                let pw = self.world_matrix(pi, depth + 1)?;
                let inv = self.floats_at(oi, 0, t("Object"), "parentinv").filter(|v| v.len() == 16).map(|v| {
                    let mut m = [[0.0; 4]; 4];
                    for (c, col) in m.iter_mut().enumerate() {
                        col.copy_from_slice(&v[c * 4..c * 4 + 4]);
                    }
                    m
                }).unwrap_or(IDENTITY);
                Some(mul(&mul(&pw, &inv), &local))
            }
            _ => Some(local),
        }
    }
}

impl Dna {
    /// The "SDNA" block: names, types, type sizes and structs, each list
    /// after a 4-byte tag (and a count, but for the sizes) and aligned to 4
    /// bytes.
    fn parse(d: &[u8], ptr: usize) -> Result<Dna, String> {
        let bad = || t("The file's description of its data is damaged.").to_string();
        if !d.starts_with(b"SDNA") {
            return Err(bad());
        }
        let mut pos = 4;
        let tag = |pos: &mut usize, t: &[u8]| -> Result<usize, String> {
            *pos = (*pos + 3) & !3;
            if d.get(*pos..*pos + 4) != Some(t) {
                return Err(bad());
            }
            let n = le_i32(d, *pos + 4).ok_or_else(bad)?.max(0) as usize;
            *pos += 8;
            Ok(n)
        };
        let strings = |pos: &mut usize, n: usize| -> Result<Vec<String>, String> {
            let mut v = Vec::with_capacity(n);
            for _ in 0..n {
                let end = d.get(*pos..).and_then(|r| r.iter().position(|c| *c == 0)).ok_or_else(bad)?;
                v.push(String::from_utf8_lossy(&d[*pos..*pos + end]).into_owned());
                *pos += end + 1;
            }
            Ok(v)
        };
        let n = tag(&mut pos, b"NAME")?;
        let names = strings(&mut pos, n)?;
        let n = tag(&mut pos, b"TYPE")?;
        let types = strings(&mut pos, n)?;
        // (TLEN has no count of its own: one length per type)
        pos = (pos + 3) & !3;
        if d.get(pos..pos + 4) != Some(b"TLEN") {
            return Err(bad());
        }
        pos += 4;
        let n = types.len();
        let tlen: Vec<usize> = (0..n).map(|i| le_u16(d, pos + i * 2).map(usize::from)).collect::<Option<_>>().ok_or_else(bad)?;
        pos += n * 2;
        let n = tag(&mut pos, b"STRC")?;
        let mut structs = Vec::with_capacity(n);
        for _ in 0..n {
            let ty = usize::from(le_u16(d, pos).ok_or_else(bad)?);
            let nf = usize::from(le_u16(d, pos + 2).ok_or_else(bad)?);
            pos += 4;
            let mut fields = Vec::with_capacity(nf);
            let mut offset = 0;
            for _ in 0..nf {
                let ft = usize::from(le_u16(d, pos).ok_or_else(bad)?);
                let fname = names.get(usize::from(le_u16(d, pos + 2).ok_or_else(bad)?)).ok_or_else(bad)?;
                pos += 4;
                let (name, is_ptr, count) = parse_name(fname);
                let size = if is_ptr { ptr } else { *tlen.get(ft).ok_or_else(bad)? } * count;
                fields.push(Field { name, ty: ft, ptr: is_ptr, count, offset });
                offset += size;
            }
            structs.push((ty, fields));
        }
        let by_type = structs.iter().enumerate().map(|(i, (t, _))| (types[*t].clone(), i)).collect();
        Ok(Dna { types, tlen, structs, by_type })
    }
}

/// A DNA field name: "*mvert", "co[3]", "(*func)()", "name[64]" →
/// (its bare name, whether it is a pointer, how many elements).
fn parse_name(s: &str) -> (String, bool, usize) {
    if let Some(rest) = s.strip_prefix("(*") {
        let name = rest.split(')').next().unwrap_or(rest).to_string();
        return (name, true, 1);
    }
    let ptr = s.starts_with('*');
    let bare = s.trim_start_matches('*');
    let name = bare.split('[').next().unwrap_or(bare).to_string();
    let count = bare
        .split('[')
        .skip(1)
        .filter_map(|p| p.trim_end_matches(']').parse::<usize>().ok())
        .product::<usize>()
        .max(1);
    (name, ptr, count)
}

// ------------------------------------------------------------- matrices
// Column-major 4×4 (m[column][row]), as Blender's.

type M4 = [[f32; 4]; 4];

const IDENTITY: M4 = [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]];

fn mul(a: &M4, b: &M4) -> M4 {
    let mut r = [[0.0; 4]; 4];
    for (c, rc) in r.iter_mut().enumerate() {
        for (row, v) in rc.iter_mut().enumerate() {
            *v = (0..4).map(|k| a[k][row] * b[c][k]).sum();
        }
    }
    r
}

fn rot3(m: [[f32; 3]; 3]) -> M4 {
    let mut r = IDENTITY;
    for c in 0..3 {
        r[c][..3].copy_from_slice(&m[c]);
    }
    r
}

fn quat_matrix(q: [f32; 4]) -> M4 {
    let l = (q.iter().map(|v| v * v).sum::<f32>()).sqrt().max(1e-12);
    let [w, x, y, z] = q.map(|v| v / l);
    rot3([
        [1.0 - 2.0 * (y * y + z * z), 2.0 * (x * y + w * z), 2.0 * (x * z - w * y)],
        [2.0 * (x * y - w * z), 1.0 - 2.0 * (x * x + z * z), 2.0 * (y * z + w * x)],
        [2.0 * (x * z + w * y), 2.0 * (y * z - w * x), 1.0 - 2.0 * (x * x + y * y)],
    ])
}

fn axis_angle_matrix(axis: [f32; 3], angle: f32) -> M4 {
    let l = (axis.iter().map(|v| v * v).sum::<f32>()).sqrt();
    if l < 1e-12 {
        return IDENTITY;
    }
    let (s, c) = (angle / 2.0).sin_cos();
    quat_matrix([c, axis[0] / l * s, axis[1] / l * s, axis[2] / l * s])
}

/// Blender's Euler orders (rotmode 1 XYZ, 2 XZY, 3 YXZ, 4 YZX, 5 ZXY,
/// 6 ZYX): the first axis is applied first.
fn euler_matrix(r: [f32; 3], mode: i64) -> M4 {
    let order: [usize; 3] = match mode {
        2 => [0, 2, 1],
        3 => [1, 0, 2],
        4 => [1, 2, 0],
        5 => [2, 0, 1],
        6 => [2, 1, 0],
        _ => [0, 1, 2],
    };
    let axis = |a: usize| -> M4 {
        let (s, c) = r[a].sin_cos();
        match a {
            0 => rot3([[1.0, 0.0, 0.0], [0.0, c, s], [0.0, -s, c]]),
            1 => rot3([[c, 0.0, -s], [0.0, 1.0, 0.0], [s, 0.0, c]]),
            _ => rot3([[c, s, 0.0], [-s, c, 0.0], [0.0, 0.0, 1.0]]),
        }
    };
    mul(&axis(order[2]), &mul(&axis(order[1]), &axis(order[0])))
}

/// Add a mesh's triangles, moved by `m` and turned from Z-up to Y-up.
fn append(out: &mut Mesh, pos: &[[f32; 3]], tris: &[[u32; 3]], m: &M4) {
    let base = out.positions.len() as u32;
    for p in pos {
        let w: [f32; 3] = std::array::from_fn(|row| m[0][row] * p[0] + m[1][row] * p[1] + m[2][row] * p[2] + m[3][row]);
        out.positions.push([w[0], w[2], -w[1]]);
    }
    out.triangles.extend(tris.iter().map(|t| t.map(|v| v + base)));
}

/// A Blender file's world-space vertices (Z up, as Blender shows them),
/// for the tests against what Blender itself reports.
#[cfg(test)]
pub(crate) fn world_z_up(m: &Mesh) -> Vec<[f32; 3]> {
    m.positions.iter().map(|p| [p[0], -p[2], p[1]]).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names() {
        assert_eq!(parse_name("*mvert"), ("mvert".into(), true, 1));
        assert_eq!(parse_name("obmat[4][4]"), ("obmat".into(), false, 16));
        assert_eq!(parse_name("(*free)()"), ("free".into(), true, 1));
        assert_eq!(parse_name("**mat"), ("mat".into(), true, 1));
    }

    #[test]
    fn rotations_match_blender() {
        // Euler XYZ (0.3, 0.2, 0.1) turns +X to Blender's matrix_world column
        let m = euler_matrix([0.3, 0.2, 0.1], 1);
        let x = [m[0][0], m[0][1], m[0][2]];
        let want = [0.9751703, 0.0978434, -0.1986693];
        for i in 0..3 {
            assert!((x[i] - want[i]).abs() < 1e-5, "{x:?}");
        }
        // 45° about Z as a quaternion
        let q = quat_matrix([0.9238795, 0.0, 0.0, 0.3826834]);
        assert!((q[0][1] - std::f32::consts::FRAC_1_SQRT_2).abs() < 1e-5);
    }

    /// Files saved by Blender, with what Blender reported about them
    /// (`expected.json`: per object its vertex and triangle counts and its
    /// first and last vertex in world space), in the folder named by
    /// FLAMINGO_BLEND_SAMPLES; skipped without it.
    #[test]
    fn reads_files_blender_saved() {
        let Some(dir) = std::env::var_os("FLAMINGO_BLEND_SAMPLES").map(std::path::PathBuf::from) else { return };
        let exp: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(dir.join("expected.json")).unwrap()).unwrap();
        let objs = exp.as_object().unwrap();
        let tris: u64 = objs.values().map(|o| o["tris"].as_u64().unwrap()).sum();
        for name in ["t-zstd.blend", "t-plain.blend"] {
            let m = Blend::open(&dir.join(name)).unwrap().mesh().unwrap();
            assert_eq!(m.triangles.len() as u64, tris, "{name}");
            let world = world_z_up(&m);
            for o in objs.values() {
                for key in ["first", "last"] {
                    let want: Vec<f32> = o[key].as_array().unwrap().iter().map(|v| v.as_f64().unwrap() as f32).collect();
                    assert!(
                        world.iter().any(|p| (0..3).all(|i| (p[i] - want[i]).abs() < 1e-3)),
                        "{name}: no vertex at {want:?}"
                    );
                }
            }
        }
    }

    /// gen-tex.py's cube: material slot 0 a picture (left half blue, right
    /// half orange) through an Image Texture into Base Color, beside an
    /// unlinked normal map; slot 1, on the first face, plain red. Packed
    /// in one file, beside it ("//tex/checker.png") in the other.
    #[test]
    fn reads_textures_blender_saved() {
        let Some(dir) = std::env::var_os("FLAMINGO_BLEND_SAMPLES").map(std::path::PathBuf::from) else { return };
        for name in ["t-tex-packed.blend", "t-tex-file.blend"] {
            let path = dir.join(name);
            if !path.exists() {
                continue;
            }
            let m = Blend::open(&path).unwrap().mesh().unwrap();
            assert_eq!(m.tri_uvs.len(), m.triangles.len(), "{name}");
            assert_eq!(m.tri_materials.len(), m.triangles.len(), "{name}");
            let mat = |t: usize| &m.materials[m.tri_materials[t] as usize];
            // the first face (two triangles) red, the rest the picture
            assert!(mat(0).texture.is_none() && mat(0).color[0] > 0.8 && mat(0).color[1] < 0.4, "{name}: {:?}", mat(0).color);
            let tex = mat(2).texture.as_ref().unwrap_or_else(|| panic!("{name}: no texture"));
            assert_eq!((tex.width, tex.height), (64, 64));
            // Blender's corner 0 is (0.375, 0) up from the bottom
            assert!(m.tri_uvs.iter().flatten().any(|uv| (uv[0] - 0.375).abs() < 1e-4 && (uv[1] - 1.0).abs() < 1e-4), "{name}");
        }
    }

    #[test]
    fn rejects_other_files() {
        assert!(Blend::parse(b"not blender at all".to_vec()).is_err());
        assert!(Blend::parse(b"BLENDER-v305".to_vec()).is_err());
    }
}
