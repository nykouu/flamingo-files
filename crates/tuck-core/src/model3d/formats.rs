// SPDX-License-Identifier: GPL-3.0-or-later
//! More 3D formats for the preview: 3MF and AMF (3D printing), PLY and OFF
//! (scans and research), COLLADA, 3DS, ASCII FBX, X3D and VRML, and USD in
//! its text form. Triangles and the colours their surfaces have; models
//! that keep Z as their up are turned to Y-up, as the renderer expects.

use std::collections::HashMap;
use std::io::Read;

use super::{CLAY, Material, Mesh};

/// A file read whole: bytes up to the preview's limit
type R<T> = Result<T, String>;

/// A polygon, as a fan of triangles
fn fan(m: &mut Mesh, idx: &[u32]) {
    for i in 1..idx.len().saturating_sub(1) {
        m.triangles.push([idx[0], idx[i], idx[i + 1]]);
    }
}

fn z_up(m: &mut Mesh) {
    for p in &mut m.positions {
        *p = [p[0], p[2], -p[1]];
    }
}

/// Triangles that name a corner there is not dropped (with their colour)
fn clean(m: &mut Mesh) {
    let n = m.positions.len() as u32;
    if m.tri_materials.len() != m.triangles.len() {
        m.tri_materials.clear();
    }
    let keep: Vec<bool> = m.triangles.iter().map(|t| t.iter().all(|i| *i < n)).collect();
    let mut k = keep.iter();
    m.triangles.retain(|_| *k.next().unwrap_or(&false));
    if !m.tri_materials.is_empty() {
        let mut k = keep.iter();
        m.tri_materials.retain(|_| *k.next().unwrap_or(&false));
    }
}

/// Surfaces' colours, each once
#[derive(Default)]
struct Colours(HashMap<[u8; 3], u32>);

impl Colours {
    fn of(&mut self, m: &mut Mesh, rgb: [u8; 3]) -> u32 {
        *self.0.entry(rgb).or_insert_with(|| {
            m.materials.push(Material { color: rgb.map(|c| f32::from(c) / 255.0), texture: None });
            m.materials.len() as u32 - 1
        })
    }
    fn clay(&mut self, m: &mut Mesh) -> u32 {
        self.of(m, CLAY.map(|c| (c * 255.0).round() as u8))
    }
}

/// "#RRGGBB" or "#RRGGBBAA"
fn hex_colour(s: &str) -> Option<[u8; 3]> {
    let s = s.trim().strip_prefix('#')?;
    let v = |i: usize| u8::from_str_radix(s.get(i..i + 2)?, 16).ok();
    Some([v(0)?, v(2)?, v(4)?])
}

fn unit_colour(r: f32, g: f32, b: f32) -> [u8; 3] {
    [r, g, b].map(|c| (c.clamp(0.0, 1.0) * 255.0).round() as u8)
}

fn floats(s: &str) -> Vec<f32> {
    s.split(|c: char| c.is_whitespace() || c == ',' || c == '(' || c == ')').filter_map(|t| t.parse().ok()).collect()
}

fn ints(s: &str) -> Vec<i64> {
    s.split(|c: char| c.is_whitespace() || c == ',').filter_map(|t| t.parse().ok()).collect()
}

/// 4 × 4, row vectors: p' = p × M
type Mat = [[f32; 4]; 4];
const ID: Mat = [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]];

fn mul(a: &Mat, b: &Mat) -> Mat {
    let mut o = [[0.0; 4]; 4];
    for (i, row) in o.iter_mut().enumerate() {
        for (j, c) in row.iter_mut().enumerate() {
            *c = (0..4).map(|k| a[i][k] * b[k][j]).sum();
        }
    }
    o
}

fn apply(m: &Mat, p: [f32; 3]) -> [f32; 3] {
    let c = |j: usize| p[0] * m[0][j] + p[1] * m[1][j] + p[2] * m[2][j] + m[3][j];
    [c(0), c(1), c(2)]
}

fn translate(t: [f32; 3]) -> Mat {
    let mut m = ID;
    m[3][..3].copy_from_slice(&t);
    m
}

fn scale(s: [f32; 3]) -> Mat {
    let mut m = ID;
    for i in 0..3 {
        m[i][i] = s[i];
    }
    m
}

/// About an axis, by an angle in radians
fn rotate(a: [f32; 3], angle: f32) -> Mat {
    let l = (a[0] * a[0] + a[1] * a[1] + a[2] * a[2]).sqrt();
    if l == 0.0 {
        return ID;
    }
    let (x, y, z) = (a[0] / l, a[1] / l, a[2] / l);
    let (s, c) = angle.sin_cos();
    let t = 1.0 - c;
    // (the column-vector matrix, transposed)
    [
        [t * x * x + c, t * x * y + s * z, t * x * z - s * y, 0.0],
        [t * x * y - s * z, t * y * y + c, t * y * z + s * x, 0.0],
        [t * x * z + s * y, t * y * z - s * x, t * z * z + c, 0.0],
        [0.0, 0.0, 0.0, 1.0],
    ]
}

/// Unzipped when it is a zip, ungzipped when it is gzip
fn unpacked(data: Vec<u8>) -> R<Vec<u8>> {
    if data.starts_with(&[0x1F, 0x8B]) {
        let mut out = Vec::new();
        flate2::read::GzDecoder::new(&data[..]).take(super::MAX_BYTES * 4).read_to_end(&mut out).map_err(|_| "This file is damaged.".to_string())?;
        return Ok(out);
    }
    Ok(data)
}

fn zip_file(z: &mut zip::ZipArchive<std::io::Cursor<Vec<u8>>>, name: &str) -> Option<Vec<u8>> {
    let mut f = z.by_name(name).ok()?;
    let mut b = Vec::new();
    (&mut f).take(super::MAX_BYTES * 4).read_to_end(&mut b).ok()?;
    Some(b)
}

fn zip_names(z: &zip::ZipArchive<std::io::Cursor<Vec<u8>>>) -> Vec<String> {
    z.file_names().filter_map(|n| n.ok().map(|n| n.into_owned())).collect()
}

fn xml(b: &[u8]) -> R<roxmltree::Document<'_>> {
    let s = std::str::from_utf8(b).map_err(|_| "This file is damaged.".to_string())?;
    roxmltree::Document::parse_with_options(s, roxmltree::ParsingOptions { allow_dtd: true, ..Default::default() }).map_err(|e| format!("This file couldn't be read: {e}"))
}

fn kids<'a, 'i>(n: roxmltree::Node<'a, 'i>, tag: &'a str) -> impl Iterator<Item = roxmltree::Node<'a, 'i>> + 'a {
    n.children().filter(move |c| c.tag_name().name() == tag)
}

fn kid<'a, 'i>(n: roxmltree::Node<'a, 'i>, tag: &'a str) -> Option<roxmltree::Node<'a, 'i>> {
    kids(n, tag).next()
}

fn attr<'a>(n: roxmltree::Node<'a, '_>, name: &str) -> Option<&'a str> {
    n.attributes().find(|a| a.name() == name).map(|a| a.value())
}

// ------------------------------------------------------------------- 3MF

/// The model files of a 3MF, their objects by id
struct Tmf {
    docs: HashMap<String, Vec<u8>>,
    main: String,
}

/// A 3MF: a zip of XML, its build's items placed as they say
pub fn tmf(data: Vec<u8>) -> R<Mesh> {
    let mut z = zip::ZipArchive::new(std::io::Cursor::new(data)).map_err(|_| "This 3MF file is damaged.".to_string())?;
    // the model the package points to (3D/3dmodel.model, nearly always)
    let rels = zip_file(&mut z, "_rels/.rels").unwrap_or_default();
    let main = xml(&rels)
        .ok()
        .and_then(|d| d.descendants().find(|n| attr(*n, "Type").is_some_and(|t| t.ends_with("/3dmodel")))
            .and_then(|n| attr(n, "Target")).map(|t| t.trim_start_matches('/').to_string()))
        .unwrap_or_else(|| "3D/3dmodel.model".to_string());
    let mut docs = HashMap::new();
    for name in zip_names(&z) {
        if name.to_ascii_lowercase().ends_with(".model") && let Some(b) = zip_file(&mut z, &name) {
            docs.insert(name, b);
        }
    }
    let t = Tmf { docs, main };
    let mut m = Mesh::default();
    let mut colours = Colours::default();
    let mut coloured = false;
    let parsed: HashMap<&String, roxmltree::Document> = t.docs.iter().filter_map(|(k, v)| Some((k, xml(v).ok()?))).collect();
    let doc = parsed.get(&t.main).ok_or("This 3MF file has no model in it.")?;
    let build = doc.root_element().children().find(|n| n.tag_name().name() == "build").ok_or("This 3MF file has nothing to build.")?;
    for item in kids(build, "item") {
        let at = attr(item, "transform").map_or(ID, tmf_matrix);
        if let Some(id) = attr(item, "objectid") {
            let file = attr(item, "path").map_or(t.main.clone(), |p| p.trim_start_matches('/').to_string());
            tmf_object(&parsed, &file, id, &at, &mut m, &mut colours, &mut coloured, 0);
        }
    }
    if !coloured {
        m.tri_materials.clear();
        m.materials.clear();
    }
    z_up(&mut m);
    clean(&mut m);
    Ok(m)
}

fn tmf_matrix(s: &str) -> Mat {
    let v = floats(s);
    if v.len() != 12 {
        return ID;
    }
    [[v[0], v[1], v[2], 0.0], [v[3], v[4], v[5], 0.0], [v[6], v[7], v[8], 0.0], [v[9], v[10], v[11], 1.0]]
}

/// A material's colour in its file: a base material's or a colour group's
fn tmf_colour(doc: &roxmltree::Document, pid: &str, index: usize) -> Option<[u8; 3]> {
    let res = doc.descendants().find(|n| matches!(n.tag_name().name(), "basematerials" | "colorgroup") && attr(*n, "id") == Some(pid))?;
    let e = res.children().filter(|n| n.is_element()).nth(index)?;
    hex_colour(attr(e, "displaycolor").or_else(|| attr(e, "color"))?)
}

#[allow(clippy::too_many_arguments)]
fn tmf_object(docs: &HashMap<&String, roxmltree::Document>, file: &str, id: &str, at: &Mat, m: &mut Mesh, colours: &mut Colours, coloured: &mut bool, depth: u32) {
    if depth > 16 || m.triangles.len() > 20_000_000 {
        return;
    }
    let Some(doc) = docs.iter().find(|(k, _)| k.as_str() == file).map(|(_, d)| d) else { return };
    let Some(obj) = doc.descendants().find(|n| n.tag_name().name() == "object" && attr(*n, "id") == Some(id)) else { return };
    // (one, by the standard; some writers put more)
    for mesh in kids(obj, "mesh") {
        let base = m.positions.len() as u32;
        if let Some(vs) = kid(mesh, "vertices") {
            for v in kids(vs, "vertex") {
                let c = |k: &str| attr(v, k).and_then(|s| s.parse().ok()).unwrap_or(0.0);
                m.positions.push(apply(at, [c("x"), c("y"), c("z")]));
            }
        }
        let (opid, oindex) = (attr(obj, "pid"), attr(obj, "pindex").and_then(|s| s.parse().ok()).unwrap_or(0));
        let mut cache: HashMap<(String, usize), u32> = HashMap::new();
        if let Some(ts) = kid(mesh, "triangles") {
            for tr in kids(ts, "triangle") {
                let v = |k: &str| attr(tr, k).and_then(|s| s.parse::<u32>().ok()).map(|i| i + base);
                let (Some(a), Some(b), Some(c)) = (v("v1"), v("v2"), v("v3")) else { continue };
                m.triangles.push([a, b, c]);
                let pid = attr(tr, "pid").or(opid);
                let index = attr(tr, "p1").and_then(|s| s.parse().ok()).unwrap_or(oindex);
                let mat = match pid {
                    Some(p) => *cache.entry((p.to_string(), index)).or_insert_with(|| match tmf_colour(doc, p, index) {
                        Some(rgb) => {
                            *coloured = true;
                            colours.of(m, rgb)
                        }
                        None => colours.clay(m),
                    }),
                    None => colours.clay(m),
                };
                m.tri_materials.push(mat);
            }
        }
    }
    if let Some(cs) = kid(obj, "components") {
        for c in kids(cs, "component") {
            let local = attr(c, "transform").map_or(ID, tmf_matrix);
            let file = attr(c, "path").map_or(file.to_string(), |p| p.trim_start_matches('/').to_string());
            if let Some(id) = attr(c, "objectid") {
                tmf_object(docs, &file, id, &mul(&local, at), m, colours, coloured, depth + 1);
            }
        }
    }
}

// ------------------------------------------------------------------- AMF

pub fn amf(data: Vec<u8>) -> R<Mesh> {
    let data = if data.starts_with(b"PK") {
        let mut z = zip::ZipArchive::new(std::io::Cursor::new(data)).map_err(|_| "This AMF file is damaged.".to_string())?;
        let name = zip_names(&z).into_iter().next().ok_or("This AMF file is empty.")?;
        zip_file(&mut z, &name).ok_or("This AMF file is damaged.")?
    } else {
        data
    };
    let doc = xml(&data)?;
    let text = |n: roxmltree::Node, t: &str| kid(n, t).and_then(|c| c.text()).and_then(|s| s.trim().parse::<f32>().ok());
    let colour_of = |n: roxmltree::Node| kid(n, "color").map(|c| unit_colour(text(c, "r").unwrap_or(0.8), text(c, "g").unwrap_or(0.8), text(c, "b").unwrap_or(0.8)));
    let materials: HashMap<&str, [u8; 3]> = doc.descendants().filter(|n| n.tag_name().name() == "material").filter_map(|n| Some((attr(n, "id")?, colour_of(n)?))).collect();
    let (mut m, mut colours, mut coloured) = (Mesh::default(), Colours::default(), false);
    for obj in doc.root_element().children().filter(|n| n.tag_name().name() == "object") {
        let Some(mesh) = kid(obj, "mesh") else { continue };
        let base = m.positions.len() as u32;
        for v in mesh.descendants().filter(|n| n.tag_name().name() == "vertex") {
            if let Some(c) = kid(v, "coordinates") {
                m.positions.push([text(c, "x").unwrap_or(0.0), text(c, "y").unwrap_or(0.0), text(c, "z").unwrap_or(0.0)]);
            }
        }
        for vol in kids(mesh, "volume") {
            let rgb = colour_of(vol).or_else(|| attr(vol, "materialid").and_then(|i| materials.get(i).copied())).or_else(|| colour_of(obj));
            coloured |= rgb.is_some();
            let mat = match rgb {
                Some(c) => colours.of(&mut m, c),
                None => colours.clay(&mut m),
            };
            for t in kids(vol, "triangle") {
                let i = |k: &str| kid(t, k).and_then(|c| c.text()).and_then(|s| s.trim().parse::<u32>().ok()).map(|i| i + base);
                if let (Some(a), Some(b), Some(c)) = (i("v1"), i("v2"), i("v3")) {
                    m.triangles.push([a, b, c]);
                    m.tri_materials.push(mat);
                }
            }
        }
    }
    if !coloured {
        m.tri_materials.clear();
        m.materials.clear();
    }
    z_up(&mut m);
    clean(&mut m);
    Ok(m)
}

// ------------------------------------------------------------------- PLY

#[derive(Clone, Copy, PartialEq)]
enum Ty {
    I8,
    U8,
    I16,
    U16,
    I32,
    U32,
    F32,
    F64,
}

impl Ty {
    fn parse(s: &str) -> Option<Ty> {
        Some(match s {
            "char" | "int8" => Ty::I8,
            "uchar" | "uint8" => Ty::U8,
            "short" | "int16" => Ty::I16,
            "ushort" | "uint16" => Ty::U16,
            "int" | "int32" => Ty::I32,
            "uint" | "uint32" => Ty::U32,
            "float" | "float32" => Ty::F32,
            "double" | "float64" => Ty::F64,
            _ => return None,
        })
    }
    fn size(self) -> usize {
        match self {
            Ty::I8 | Ty::U8 => 1,
            Ty::I16 | Ty::U16 => 2,
            Ty::I32 | Ty::U32 | Ty::F32 => 4,
            Ty::F64 => 8,
        }
    }
}

struct Prop {
    name: String,
    ty: Ty,
    /// a list: the type of its count
    list: Option<Ty>,
}

/// Values one after the other: words, or bytes in either order
enum Values<'a> {
    Words(std::str::SplitAsciiWhitespace<'a>),
    Bytes { d: &'a [u8], at: usize, big: bool },
}

impl Values<'_> {
    fn next(&mut self, ty: Ty) -> Option<f64> {
        match self {
            Values::Words(w) => w.next()?.parse().ok(),
            Values::Bytes { d, at, big } => {
                let n = ty.size();
                let mut b = [0u8; 8];
                b[..n].copy_from_slice(d.get(*at..*at + n)?);
                *at += n;
                if *big {
                    b[..n].reverse();
                }
                Some(match ty {
                    Ty::I8 => f64::from(b[0] as i8),
                    Ty::U8 => f64::from(b[0]),
                    Ty::I16 => f64::from(i16::from_le_bytes([b[0], b[1]])),
                    Ty::U16 => f64::from(u16::from_le_bytes([b[0], b[1]])),
                    Ty::I32 => f64::from(i32::from_le_bytes([b[0], b[1], b[2], b[3]])),
                    Ty::U32 => f64::from(u32::from_le_bytes([b[0], b[1], b[2], b[3]])),
                    Ty::F32 => f64::from(f32::from_le_bytes([b[0], b[1], b[2], b[3]])),
                    Ty::F64 => f64::from_le_bytes(b),
                })
            }
        }
    }
}

pub fn ply(data: &[u8]) -> R<Mesh> {
    let end = memchr::memmem::find(data, b"end_header").ok_or("This PLY file is damaged.")?;
    let head = String::from_utf8_lossy(&data[..end]);
    let mut body = end + 10;
    // (the line's end: \n or \r\n)
    while data.get(body).is_some_and(|c| *c == b'\r' || *c == b' ') {
        body += 1;
    }
    if data.get(body) == Some(&b'\n') {
        body += 1;
    }
    let mut format = "";
    let mut elements: Vec<(String, usize, Vec<Prop>)> = Vec::new();
    for l in head.lines() {
        let w: Vec<&str> = l.split_whitespace().collect();
        match w.as_slice() {
            ["format", f, ..] => format = if *f == "ascii" { "a" } else if f.contains("big") { "b" } else { "l" },
            ["element", name, n] => elements.push((name.to_string(), n.parse().map_err(|_| "This PLY file is damaged.")?, Vec::new())),
            ["property", "list", c, t, name] => {
                if let Some(e) = elements.last_mut() {
                    e.2.push(Prop { name: name.to_string(), ty: Ty::parse(t).ok_or("Unknown PLY type")?, list: Some(Ty::parse(c).ok_or("Unknown PLY type")?) });
                }
            }
            ["property", t, name] => {
                if let Some(e) = elements.last_mut() {
                    e.2.push(Prop { name: name.to_string(), ty: Ty::parse(t).ok_or("Unknown PLY type")?, list: None });
                }
            }
            _ => {}
        }
    }
    let text;
    let mut vals = if format == "a" {
        text = String::from_utf8_lossy(&data[body..]);
        Values::Words(text.split_ascii_whitespace())
    } else {
        Values::Bytes { d: data, at: body, big: format == "b" }
    };
    let (mut m, mut colours) = (Mesh::default(), Colours::default());
    let mut vcol: Vec<[u8; 3]> = Vec::new();
    let mut any_colour = false;
    let to8 = |v: f64, ty: Ty| if matches!(ty, Ty::F32 | Ty::F64) { (v.clamp(0.0, 1.0) * 255.0) as u8 } else { v.clamp(0.0, 255.0) as u8 };
    for (name, n, props) in &elements {
        if *n > 200_000_000 {
            return Err("This PLY file is damaged.".into());
        }
        for _ in 0..*n {
            let (mut p, mut c, mut has_c, mut idx) = ([0f32; 3], [205u8, 210, 222], false, Vec::new());
            for pr in props {
                if let Some(ct) = pr.list {
                    let k = vals.next(ct).ok_or("This PLY file ends too soon.")? as usize;
                    for _ in 0..k.min(4096) {
                        let v = vals.next(pr.ty).ok_or("This PLY file ends too soon.")?;
                        if name == "face" && matches!(pr.name.as_str(), "vertex_indices" | "vertex_index") {
                            idx.push(v as u32);
                        }
                    }
                    continue;
                }
                let v = vals.next(pr.ty).ok_or("This PLY file ends too soon.")?;
                match pr.name.as_str() {
                    "x" => p[0] = v as f32,
                    "y" => p[1] = v as f32,
                    "z" => p[2] = v as f32,
                    "red" | "diffuse_red" | "r" => (c[0], has_c) = (to8(v, pr.ty), true),
                    "green" | "diffuse_green" | "g" => (c[1], has_c) = (to8(v, pr.ty), true),
                    "blue" | "diffuse_blue" | "b" => (c[2], has_c) = (to8(v, pr.ty), true),
                    _ => {}
                }
            }
            match name.as_str() {
                "vertex" => {
                    m.positions.push(p);
                    vcol.push(c);
                    any_colour |= has_c;
                }
                "face" => {
                    let t0 = m.triangles.len();
                    fan(&mut m, &idx);
                    for t in t0..m.triangles.len() {
                        // its own colour, else its corners' (made a little coarser)
                        let rgb = if has_c {
                            any_colour = true;
                            c
                        } else {
                            let tri = m.triangles[t];
                            let get = |i: u32| vcol.get(i as usize).copied().unwrap_or([205, 210, 222]);
                            let (a, b, d) = (get(tri[0]), get(tri[1]), get(tri[2]));
                            std::array::from_fn(|k| ((u16::from(a[k]) + u16::from(b[k]) + u16::from(d[k])) / 3) as u8 & 0xF8)
                        };
                        let mat = colours.of(&mut m, rgb);
                        m.tri_materials.push(mat);
                    }
                }
                _ => {}
            }
        }
    }
    if !any_colour || m.materials.len() > 8192 {
        m.tri_materials.clear();
        m.materials.clear();
    }
    clean(&mut m);
    Ok(m)
}

// ------------------------------------------------------------------- OFF

pub fn off(text: &str) -> R<Mesh> {
    let mut lines = text.lines().map(|l| l.split('#').next().unwrap_or("").trim()).filter(|l| !l.is_empty());
    let first = lines.next().ok_or("This OFF file is empty.")?;
    let counts = if first.ends_with("OFF") { lines.next().ok_or("This OFF file is damaged.")? } else { first.trim_start_matches(|c: char| c.is_ascii_alphabetic()) };
    let c = ints(counts);
    let (nv, nf) = (*c.first().ok_or("This OFF file is damaged.")? as usize, *c.get(1).ok_or("This OFF file is damaged.")? as usize);
    let (mut m, mut colours, mut coloured) = (Mesh::default(), Colours::default(), false);
    for _ in 0..nv {
        let v = floats(lines.next().ok_or("This OFF file ends too soon.")?);
        m.positions.push([*v.first().unwrap_or(&0.0), *v.get(1).unwrap_or(&0.0), *v.get(2).unwrap_or(&0.0)]);
    }
    for _ in 0..nf {
        let Some(l) = lines.next() else { break };
        let w: Vec<&str> = l.split_whitespace().collect();
        let n = w.first().and_then(|s| s.parse::<usize>().ok()).unwrap_or(0);
        let idx: Vec<u32> = w.iter().skip(1).take(n).filter_map(|s| s.parse().ok()).collect();
        let rest: Vec<f32> = w.iter().skip(1 + n).filter_map(|s| s.parse().ok()).collect();
        let rgb = (rest.len() >= 3).then(|| if rest[..3].iter().any(|v| *v > 1.0) { [rest[0], rest[1], rest[2]].map(|v| v.clamp(0.0, 255.0) as u8) } else { unit_colour(rest[0], rest[1], rest[2]) });
        coloured |= rgb.is_some();
        let mat = match rgb {
            Some(c) => colours.of(&mut m, c),
            None => colours.clay(&mut m),
        };
        let t0 = m.triangles.len();
        fan(&mut m, &idx);
        m.tri_materials.extend(std::iter::repeat_n(mat, m.triangles.len() - t0));
    }
    if !coloured {
        m.tri_materials.clear();
        m.materials.clear();
    }
    clean(&mut m);
    Ok(m)
}

// ------------------------------------------------------------------- 3DS

/// Autodesk's 3DS: chunks of an id and a length; Z-up
pub fn three_ds(d: &[u8]) -> R<Mesh> {
    if d.len() < 6 || u16::from_le_bytes([d[0], d[1]]) != 0x4D4D {
        return Err("This is not a 3DS file.".into());
    }
    let (mut m, mut colours) = (Mesh::default(), Colours::default());
    let mut names: HashMap<String, [u8; 3]> = HashMap::new();
    // (materials first: they can come after the objects that use them)
    let mut faces_mats: Vec<(usize, String, Vec<u16>)> = Vec::new();
    let mut base = 0u32;
    let mut face_start = 0usize;
    walk_3ds(d, 0, d.len(), 0, &mut |id, body| match id {
        0xAFFF => {
            let mut name = String::new();
            let mut rgb = None;
            walk_3ds(body, 0, body.len(), 1, &mut |id, b| match id {
                0xA000 => name = String::from_utf8_lossy(b.split(|c| *c == 0).next().unwrap_or(b)).into_owned(),
                0xA020 => walk_3ds(b, 0, b.len(), 2, &mut |id, c| match id {
                    0x0011 | 0x0012 if c.len() >= 3 && rgb.is_none() => rgb = Some([c[0], c[1], c[2]]),
                    0x0010 | 0x0013 if c.len() >= 12 && rgb.is_none() => {
                        let f = |i: usize| f32::from_le_bytes([c[i], c[i + 1], c[i + 2], c[i + 3]]);
                        rgb = Some(unit_colour(f(0), f(4), f(8)));
                    }
                    _ => {}
                }),
                _ => {}
            });
            if let Some(c) = rgb {
                names.insert(name, c);
            }
        }
        0x4110 if body.len() >= 2 => {
            base = m.positions.len() as u32;
            let n = usize::from(u16::from_le_bytes([body[0], body[1]]));
            for v in body[2..].as_chunks::<12>().0.iter().take(n) {
                let f = |i: usize| f32::from_le_bytes([v[i], v[i + 1], v[i + 2], v[i + 3]]);
                m.positions.push([f(0), f(4), f(8)]);
            }
        }
        0x4120 if body.len() >= 2 => {
            let n = usize::from(u16::from_le_bytes([body[0], body[1]]));
            face_start = m.triangles.len();
            for f in body[2..].as_chunks::<8>().0.iter().take(n) {
                let i = |k: usize| u32::from(u16::from_le_bytes([f[k], f[k + 1]])) + base;
                m.triangles.push([i(0), i(2), i(4)]);
            }
            let rest = 2 + n * 8;
            if rest < body.len() {
                walk_3ds(body, rest, body.len(), 1, &mut |id, b| {
                    if id == 0x4130 {
                        let name_end = b.iter().position(|c| *c == 0).unwrap_or(b.len());
                        let name = String::from_utf8_lossy(&b[..name_end]).into_owned();
                        let r = b.get(name_end + 1..).unwrap_or(&[]);
                        if r.len() >= 2 {
                            let k = usize::from(u16::from_le_bytes([r[0], r[1]]));
                            let list = r[2..].as_chunks::<2>().0.iter().take(k).map(|x| u16::from_le_bytes(*x)).collect();
                            faces_mats.push((face_start, name, list));
                        }
                    }
                });
            }
        }
        _ => {}
    });
    if !names.is_empty() {
        let clay = colours.clay(&mut m);
        m.tri_materials = vec![clay; m.triangles.len()];
        for (start, name, list) in faces_mats {
            if let Some(rgb) = names.get(&name) {
                let mat = colours.of(&mut m, *rgb);
                for f in list {
                    if let Some(t) = m.tri_materials.get_mut(start + usize::from(f)) {
                        *t = mat;
                    }
                }
            }
        }
    }
    z_up(&mut m);
    clean(&mut m);
    Ok(m)
}

/// The chunks between `from` and `to`, into those that hold others
fn walk_3ds(d: &[u8], from: usize, to: usize, depth: u32, f: &mut dyn FnMut(u16, &[u8])) {
    let mut at = from;
    while at + 6 <= to && depth < 12 {
        let id = u16::from_le_bytes([d[at], d[at + 1]]);
        let len = u32::from_le_bytes([d[at + 2], d[at + 3], d[at + 4], d[at + 5]]) as usize;
        if len < 6 || at + len > to {
            break;
        }
        let body = &d[at + 6..at + len];
        match id {
            0x4D4D | 0x3D3D | 0x4100 => walk_3ds(d, at + 6, at + len, depth + 1, f),
            // an object: its name, then its own chunks
            0x4000 => {
                let n = body.iter().position(|c| *c == 0).map_or(body.len(), |i| i + 1);
                walk_3ds(d, at + 6 + n, at + len, depth + 1, f);
            }
            _ => f(id, body),
        }
        at += len;
    }
}

// --------------------------------------------------------------- COLLADA

pub fn collada(data: &[u8]) -> R<Mesh> {
    let doc = xml(data)?;
    let root = doc.root_element();
    let z = root.descendants().find(|n| n.tag_name().name() == "up_axis").and_then(|n| n.text()).is_some_and(|t| t.trim() == "Z_UP");
    let by_id = |id: &str| root.descendants().find(|n| attr(*n, "id") == Some(id.trim_start_matches('#')));
    // a material's colour: its effect's diffuse
    let colour = |material: &str| -> Option<[u8; 3]> {
        let mat = by_id(material)?;
        let eff = by_id(attr(kid(mat, "instance_effect")?, "url")?)?;
        let d = eff.descendants().find(|n| n.tag_name().name() == "diffuse")?;
        let c = floats(kid(d, "color")?.text()?);
        (c.len() >= 3).then(|| unit_colour(c[0], c[1], c[2]))
    };
    let (mut m, mut colours, mut coloured) = (Mesh::default(), Colours::default(), false);
    let mut place = |geo: roxmltree::Node, at: &Mat, binds: &HashMap<&str, &str>, m: &mut Mesh| {
        let Some(mesh) = kid(geo, "mesh") else { return };
        // where its positions are: <vertices> names a <source>
        let source = |id: &str| -> Option<Vec<f32>> { Some(floats(by_id(id)?.descendants().find(|n| n.tag_name().name() == "float_array")?.text()?)) };
        let pos_of = |id: &str| -> Option<Vec<f32>> {
            let n = by_id(id)?;
            if n.tag_name().name() == "vertices" {
                let i = n.children().find(|c| attr(*c, "semantic") == Some("POSITION"))?;
                source(attr(i, "source")?)
            } else {
                source(id)
            }
        };
        for prim in mesh.children().filter(|n| matches!(n.tag_name().name(), "triangles" | "polylist" | "polygons" | "trifans" | "tristrips")) {
            let inputs: Vec<_> = kids(prim, "input").collect();
            let stride = inputs.iter().filter_map(|i| attr(*i, "offset").and_then(|o| o.parse::<usize>().ok())).max().unwrap_or(0) + 1;
            let Some(vin) = inputs.iter().find(|i| attr(**i, "semantic") == Some("VERTEX")) else { continue };
            let off: usize = attr(*vin, "offset").and_then(|o| o.parse().ok()).unwrap_or(0);
            let Some(pos) = attr(*vin, "source").and_then(pos_of) else { continue };
            let base = m.positions.len() as u32;
            for p in pos.as_chunks::<3>().0 {
                m.positions.push(apply(at, *p));
            }
            let rgb = attr(prim, "material").and_then(|s| colour(binds.get(s).copied().unwrap_or(s)));
            coloured |= rgb.is_some();
            let mat = match rgb {
                Some(c) => colours.of(m, c),
                None => colours.clay(m),
            };
            let t0 = m.triangles.len();
            let corners = |s: &str| -> Vec<u32> { ints(s).chunks(stride).filter_map(|c| c.get(off)).map(|i| *i as u32 + base).collect() };
            match prim.tag_name().name() {
                "triangles" => {
                    if let Some(p) = kid(prim, "p").and_then(|p| p.text()) {
                        for t in corners(p).as_chunks::<3>().0 {
                            m.triangles.push([t[0], t[1], t[2]]);
                        }
                    }
                }
                "polylist" => {
                    let counts = kid(prim, "vcount").and_then(|v| v.text()).map(ints).unwrap_or_default();
                    let all = kid(prim, "p").and_then(|p| p.text()).map(corners).unwrap_or_default();
                    let mut at = 0;
                    for n in counts {
                        let n = n.max(0) as usize;
                        if let Some(poly) = all.get(at..at + n) {
                            fan(m, poly);
                        }
                        at += n;
                    }
                }
                "tristrips" => {
                    for p in kids(prim, "p").filter_map(|p| p.text()) {
                        let c = corners(p);
                        for i in 2..c.len() {
                            m.triangles.push(if i % 2 == 0 { [c[i - 2], c[i - 1], c[i]] } else { [c[i - 1], c[i - 2], c[i]] });
                        }
                    }
                }
                _ => {
                    for p in kids(prim, "p").filter_map(|p| p.text()) {
                        fan(m, &corners(p));
                    }
                }
            }
            m.tri_materials.extend(std::iter::repeat_n(mat, m.triangles.len() - t0));
        }
    };
    let scene = root
        .descendants()
        .find(|n| n.tag_name().name() == "instance_visual_scene")
        .and_then(|i| by_id(attr(i, "url")?))
        .or_else(|| root.descendants().find(|n| n.tag_name().name() == "visual_scene"));
    match scene {
        Some(s) => {
            // its nodes, each placed in its parent
            let mut stack: Vec<(roxmltree::Node, Mat, u32)> = kids(s, "node").map(|n| (n, ID, 0)).collect();
            while let Some((n, parent, depth)) = stack.pop() {
                let mut local = ID;
                for t in n.children().filter(|c| c.is_element()) {
                    let v = floats(t.text().unwrap_or(""));
                    let step = match (t.tag_name().name(), v.len()) {
                        // (written by rows, for column vectors)
                        ("matrix", 16) => Some([[v[0], v[4], v[8], v[12]], [v[1], v[5], v[9], v[13]], [v[2], v[6], v[10], v[14]], [v[3], v[7], v[11], v[15]]]),
                        ("translate", 3) => Some(translate([v[0], v[1], v[2]])),
                        ("scale", 3) => Some(scale([v[0], v[1], v[2]])),
                        ("rotate", 4) => Some(rotate([v[0], v[1], v[2]], v[3].to_radians())),
                        _ => None,
                    };
                    if let Some(step) = step {
                        local = mul(&step, &local);
                    }
                }
                let at = mul(&local, &parent);
                for g in kids(n, "instance_geometry") {
                    let binds: HashMap<&str, &str> = g.descendants().filter(|c| c.tag_name().name() == "instance_material").filter_map(|c| Some((attr(c, "symbol")?, attr(c, "target")?.trim_start_matches('#')))).collect();
                    if let Some(geo) = attr(g, "url").and_then(by_id) {
                        place(geo, &at, &binds, &mut m);
                    }
                }
                if depth < 64 {
                    stack.extend(kids(n, "node").map(|c| (c, at, depth + 1)));
                }
            }
        }
        None => {
            for g in root.descendants().filter(|n| n.tag_name().name() == "geometry") {
                place(g, &ID, &HashMap::new(), &mut m);
            }
        }
    }
    if !coloured {
        m.tri_materials.clear();
        m.materials.clear();
    }
    if z {
        z_up(&mut m);
    }
    clean(&mut m);
    Ok(m)
}

// ------------------------------------------------------------------ FBX
//
// Binary and text FBX read into the same tree of nodes, then as a scene:
// each Geometry's polygons, placed by the Models it is connected to (their
// translation, rotation and scale, through their parents, and the
// geometry's own offset), in the file's axes (GlobalSettings' up, front and
// side axes) turned to the viewer's, Y up. Without these Blender's models
// lay on their backs: it writes Z-up vertices and turns the object -90° X.

#[derive(Debug, Clone)]
enum FProp {
    Int(i64),
    Num(f64),
    Str(String),
    Nums(Vec<f64>),
    Ints(Vec<i64>),
    Other,
}

#[derive(Debug, Default)]
struct FNode {
    name: String,
    props: Vec<FProp>,
    children: Vec<FNode>,
}

impl FNode {
    fn child(&self, n: &str) -> Option<&FNode> {
        self.children.iter().find(|c| c.name == n)
    }

    /// The node's numbers: its array, its "a:" child's (text 7.x), or its own
    /// list (text 6.x)
    fn nums(&self) -> Vec<f64> {
        let list = |props: &[FProp]| -> Vec<f64> {
            props
                .iter()
                .filter_map(|p| match p {
                    FProp::Num(v) => Some(*v),
                    FProp::Int(v) => Some(*v as f64),
                    _ => None,
                })
                .collect()
        };
        match self.props.first() {
            Some(FProp::Nums(v)) => return v.clone(),
            Some(FProp::Ints(v)) => return v.iter().map(|&i| i as f64).collect(),
            _ => {}
        }
        match self.child("a") {
            Some(a) => list(&a.props),
            None => list(&self.props),
        }
    }

    fn ints(&self) -> Vec<i64> {
        match self.props.first() {
            Some(FProp::Ints(v)) => v.clone(),
            _ => self.nums().into_iter().map(|v| v as i64).collect(),
        }
    }

    /// An object's key: its id (7.x) or its name (6.x)
    fn key(&self, i: usize) -> Option<String> {
        match self.props.get(i)? {
            FProp::Int(v) => Some(v.to_string()),
            FProp::Str(s) => Some(s.clone()),
            _ => None,
        }
    }

    /// Properties70's P (and 6.x's Property) entries: name → its numbers
    fn properties(&self) -> HashMap<String, Vec<f64>> {
        let mut out = HashMap::new();
        for group in self.children.iter().filter(|c| c.name.starts_with("Properties")) {
            for p in group.children.iter().filter(|c| c.name == "P" || c.name == "Property") {
                if let Some(FProp::Str(name)) = p.props.first() {
                    let vals: Vec<f64> = p.props[1..]
                        .iter()
                        .filter_map(|v| match v {
                            FProp::Num(x) => Some(*x),
                            FProp::Int(x) => Some(*x as f64),
                            _ => None,
                        })
                        .collect();
                    out.insert(name.clone(), vals);
                }
            }
        }
        out
    }
}

/// Binary FBX into nodes
pub fn fbx_binary(data: &[u8]) -> R<Mesh> {
    const MAGIC: &[u8] = b"Kaydara FBX Binary  \0";
    if !data.starts_with(MAGIC) || data.len() < 27 {
        return Err("Only binary FBX files can be previewed.".into());
    }
    let version = u32::from_le_bytes(data[23..27].try_into().expect("4 bytes"));
    let wide = version >= 7500;
    let mut roots = Vec::new();
    let mut pos = 27;
    let mut budget = 1usize << 31;
    while let Some((n, next)) = fbx_bin_node(data, pos, wide, 0, &mut budget)? {
        roots.push(n);
        pos = next;
    }
    fbx_scene(&roots)
}

fn fbx_bin_node(d: &[u8], pos: usize, wide: bool, depth: u32, budget: &mut usize) -> R<Option<(FNode, usize)>> {
    let bad = || "This FBX file is damaged.".to_string();
    if depth > 64 {
        return Err(bad());
    }
    let word = if wide { 8 } else { 4 };
    let read = |at: usize| -> Option<u64> {
        let b = d.get(at..at + word)?;
        Some(if wide { u64::from_le_bytes(b.try_into().ok()?) } else { u64::from(u32::from_le_bytes(b.try_into().ok()?)) })
    };
    let end = read(pos).ok_or_else(bad)? as usize;
    if end == 0 {
        return Ok(None);
    }
    let nprops = read(pos + word).ok_or_else(bad)? as usize;
    let prop_len = read(pos + 2 * word).ok_or_else(bad)? as usize;
    let name_len = *d.get(pos + 3 * word).ok_or_else(bad)? as usize;
    let name_at = pos + 3 * word + 1;
    let name = String::from_utf8_lossy(d.get(name_at..name_at + name_len).ok_or_else(bad)?).into_owned();
    let props_at = name_at + name_len;
    let children = props_at.checked_add(prop_len).ok_or_else(bad)?;
    if end > d.len() || children > end || end <= pos {
        return Err(bad());
    }
    let mut node = FNode { name, ..Default::default() };
    let mut at = props_at;
    for _ in 0..nprops.min(1 << 16) {
        if at >= children {
            break;
        }
        let (p, next) = fbx_bin_prop(d, at, budget).ok_or_else(bad)?;
        node.props.push(p);
        at = next;
    }
    let mut at = children;
    while at < end {
        match fbx_bin_node(d, at, wide, depth + 1, budget)? {
            Some((c, next)) => {
                node.children.push(c);
                at = next;
            }
            None => break,
        }
    }
    Ok(Some((node, end)))
}

fn fbx_bin_prop(d: &[u8], at: usize, budget: &mut usize) -> Option<(FProp, usize)> {
    let code = *d.get(at)?;
    let b = |n: usize| d.get(at + 1..at + 1 + n);
    let u32_at = |p: usize| d.get(p..p + 4).map(|b| u32::from_le_bytes(b.try_into().expect("4")) as usize);
    Some(match code {
        b'Y' => (FProp::Int(i64::from(i16::from_le_bytes(b(2)?.try_into().ok()?))), at + 3),
        b'C' => (FProp::Int(i64::from(*b(1)?.first()?)), at + 2),
        b'I' => (FProp::Int(i64::from(i32::from_le_bytes(b(4)?.try_into().ok()?))), at + 5),
        b'F' => (FProp::Num(f64::from(f32::from_le_bytes(b(4)?.try_into().ok()?))), at + 5),
        b'D' => (FProp::Num(f64::from_le_bytes(b(8)?.try_into().ok()?)), at + 9),
        b'L' => (FProp::Int(i64::from_le_bytes(b(8)?.try_into().ok()?)), at + 9),
        b'S' | b'R' => {
            let n = u32_at(at + 1)?;
            let s = d.get(at + 5..at + 5 + n)?;
            // (a name is "name\0\x01Class": the name alone)
            let s = if code == b'S' { FProp::Str(String::from_utf8_lossy(s.split(|&c| c == 0).next().unwrap_or(s)).into_owned()) } else { FProp::Other };
            (s, at + 5 + n)
        }
        b'f' | b'd' | b'l' | b'i' | b'b' => {
            let (len, enc, clen) = (u32_at(at + 1)?, u32_at(at + 5)?, u32_at(at + 9)?);
            let raw = d.get(at + 13..at + 13 + clen)?;
            let size = match code {
                b'd' | b'l' => 8,
                b'b' => 1,
                _ => 4,
            };
            // (never more than the file can hold, all arrays together)
            let want = len.checked_mul(size)?;
            *budget = budget.checked_sub(want)?;
            let bytes: std::borrow::Cow<[u8]> = if enc == 1 {
                let mut out = Vec::with_capacity(want.min(1 << 26));
                flate2::read::ZlibDecoder::new(raw).take(want as u64).read_to_end(&mut out).ok()?;
                out.into()
            } else {
                raw.into()
            };
            let chunks = bytes.chunks_exact(size).take(len);
            let p = match code {
                b'd' => FProp::Nums(chunks.map(|c| f64::from_le_bytes(c.try_into().expect("8"))).collect()),
                b'f' => FProp::Nums(chunks.map(|c| f64::from(f32::from_le_bytes(c.try_into().expect("4")))).collect()),
                b'l' => FProp::Ints(chunks.map(|c| i64::from_le_bytes(c.try_into().expect("8"))).collect()),
                b'i' => FProp::Ints(chunks.map(|c| i64::from(i32::from_le_bytes(c.try_into().expect("4")))).collect()),
                _ => FProp::Other,
            };
            (p, at + 13 + clen)
        }
        _ => return None,
    })
}

/// FBX as text into nodes: `Name: value, value { children }`, ';' comments
pub fn fbx_text(text: &str) -> R<Mesh> {
    let b = text.as_bytes();
    let mut i = 0;
    let roots = fbx_text_nodes(b, &mut i, 0);
    fbx_scene(&roots)
}

fn fbx_text_nodes(b: &[u8], i: &mut usize, depth: u32) -> Vec<FNode> {
    let mut out = Vec::new();
    let skip_ws = |i: &mut usize| {
        while *i < b.len() {
            match b[*i] {
                b' ' | b'\t' | b'\r' | b'\n' => *i += 1,
                b';' => {
                    while *i < b.len() && b[*i] != b'\n' {
                        *i += 1;
                    }
                }
                _ => break,
            }
        }
    };
    loop {
        skip_ws(i);
        if *i >= b.len() {
            return out;
        }
        if b[*i] == b'}' {
            *i += 1;
            return out;
        }
        // the name, up to ':'
        let start = *i;
        while *i < b.len() && !matches!(b[*i], b':' | b'\n' | b'{' | b'}') {
            *i += 1;
        }
        if *i >= b.len() || b[*i] != b':' {
            // (not a node: skip the line)
            while *i < b.len() && b[*i] != b'\n' && b[*i] != b'}' {
                *i += 1;
            }
            continue;
        }
        let mut node = FNode { name: String::from_utf8_lossy(&b[start..*i]).trim().to_string(), ..Default::default() };
        *i += 1;
        // values, comma-separated, on as many lines as end in a comma
        loop {
            while *i < b.len() && matches!(b[*i], b' ' | b'\t' | b'\r') {
                *i += 1;
            }
            if *i >= b.len() || matches!(b[*i], b'\n' | b'}' | b'{' | b';') {
                break;
            }
            let v = if b[*i] == b'"' {
                let s = *i + 1;
                *i = s;
                while *i < b.len() && b[*i] != b'"' {
                    *i += 1;
                }
                let v = FProp::Str(String::from_utf8_lossy(&b[s..(*i).min(b.len())]).into_owned());
                *i = (*i + 1).min(b.len());
                v
            } else {
                let s = *i;
                while *i < b.len() && !matches!(b[*i], b',' | b'\n' | b'{' | b'}' | b'\r') {
                    *i += 1;
                }
                let w = String::from_utf8_lossy(&b[s..*i]).trim().to_string();
                w.parse::<i64>().map(FProp::Int).or_else(|_| w.parse::<f64>().map(FProp::Num)).unwrap_or(FProp::Other)
            };
            node.props.push(v);
            // (a comma goes on, also one at the start of the next line, as 6.x writes)
            let mut j = *i;
            while j < b.len() && matches!(b[j], b' ' | b'\t' | b'\r' | b'\n') {
                j += 1;
            }
            if j < b.len() && b[j] == b',' {
                *i = j + 1;
                skip_ws(i);
                continue;
            }
            break;
        }
        while *i < b.len() && matches!(b[*i], b' ' | b'\t' | b'\r') {
            *i += 1;
        }
        if *i < b.len() && b[*i] == b'{' {
            *i += 1;
            if depth < 64 {
                node.children = fbx_text_nodes(b, i, depth + 1);
            }
        }
        out.push(node);
    }
}

/// The X, Y, Z rotation (degrees) as FBX applies it: X first
fn euler(r: &[f64]) -> Mat {
    let a = |k: usize| (r.get(k).copied().unwrap_or(0.0) as f32).to_radians();
    mul(&mul(&rotate([1.0, 0.0, 0.0], a(0)), &rotate([0.0, 1.0, 0.0], a(1))), &rotate([0.0, 0.0, 1.0], a(2)))
}

fn transposed(m: &Mat) -> Mat {
    let mut o = ID;
    for (i, row) in o.iter_mut().enumerate().take(3) {
        for (j, c) in row.iter_mut().enumerate().take(3) {
            *c = m[j][i];
        }
    }
    o
}

fn v3(p: &HashMap<String, Vec<f64>>, k: &str, or: f64) -> [f32; 3] {
    let v = p.get(k);
    let g = |i: usize| v.and_then(|v| v.get(i)).copied().unwrap_or(or) as f32;
    [g(0), g(1), g(2)]
}

fn fbx_scene(roots: &[FNode]) -> R<Mesh> {
    let find = |n: &str| roots.iter().find(|r| r.name == n);
    // (the file's axes to the viewer's: x the side axis, y up, z the front)
    let mut axes = ID;
    if let Some(g) = find("GlobalSettings") {
        let p = g.properties();
        let get = |k: &str, or: i64| p.get(k).and_then(|v| v.first()).map_or(or, |v| *v as i64);
        let (up, front, side) = (get("UpAxis", 1), get("FrontAxis", 2), get("CoordAxis", 0));
        let sign = |k: &str| if get(k, 1) < 0 { -1.0 } else { 1.0 };
        let mut seen = [up, front, side];
        seen.sort_unstable();
        if seen == [0, 1, 2] {
            let mut m = [[0.0; 4]; 4];
            m[3][3] = 1.0;
            m[side as usize][0] = sign("CoordAxisSign");
            m[up as usize][1] = sign("UpAxisSign");
            m[front as usize][2] = sign("FrontAxisSign");
            axes = m;
        }
    }
    let objects = find("Objects");
    let mut geometries: Vec<(String, &FNode)> = Vec::new();
    let mut models: HashMap<String, &FNode> = HashMap::new();
    // (6.x: geometry in the Model itself, keyed by the model)
    // (6.x text may leave its objects at the top)
    for o in objects.map(|o| o.children.iter()).into_iter().flatten().chain(roots.iter()) {
        let key = o.key(0).unwrap_or_default();
        match o.name.as_str() {
            "Geometry" => geometries.push((key, o)),
            "Model" => {
                if o.child("Vertices").is_some() {
                    geometries.push((format!("{key}\u{1}"), o));
                }
                models.insert(key, o);
            }
            _ => {}
        }
    }
    // child → parents (an object may be placed more than once)
    let mut parents: HashMap<String, Vec<String>> = HashMap::new();
    for c in find("Connections").map(|c| c.children.as_slice()).unwrap_or_default() {
        if (c.name == "C" || c.name == "Connect")
            && matches!(c.props.first(), Some(FProp::Str(s)) if s == "OO")
            && let (Some(child), Some(parent)) = (c.key(1), c.key(2))
        {
            parents.entry(child).or_default().push(parent);
        }
    }
    for (key, _) in &geometries {
        if let Some(model) = key.strip_suffix('\u{1}') {
            parents.entry(key.clone()).or_default().push(model.to_string());
        }
    }
    fn local(m: &FNode) -> Mat {
        let p = m.properties();
        let t = translate(v3(&p, "Lcl Translation", 0.0));
        let r = euler(p.get("Lcl Rotation").map(Vec::as_slice).unwrap_or_default());
        let pre = euler(p.get("PreRotation").map(Vec::as_slice).unwrap_or_default());
        let post = transposed(&euler(p.get("PostRotation").map(Vec::as_slice).unwrap_or_default()));
        let s = scale(v3(&p, "Lcl Scaling", 1.0));
        // (row vectors: scaled, rotated, moved)
        mul(&mul(&mul(&mul(&s, &post), &r), &pre), &t)
    }
    fn geometric(m: &FNode) -> Mat {
        let p = m.properties();
        let t = translate(v3(&p, "GeometricTranslation", 0.0));
        let r = euler(p.get("GeometricRotation").map(Vec::as_slice).unwrap_or_default());
        let s = scale(v3(&p, "GeometricScaling", 1.0));
        mul(&mul(&s, &r), &t)
    }
    // a model's place in the world: its own, then its parents', up to the root
    let world = |key: &str| -> Mat {
        let mut m = ID;
        let mut at = key.to_string();
        for _ in 0..64 {
            let Some(node) = models.get(&at) else { break };
            m = mul(&m, &local(node));
            match parents.get(&at).and_then(|p| p.iter().find(|p| models.contains_key(*p))) {
                Some(p) => at = p.clone(),
                None => break,
            }
        }
        m
    };
    let mut out = Mesh::default();
    for (key, g) in &geometries {
        let verts = g.child("Vertices").map(FNode::nums).unwrap_or_default();
        let idx = g.child("PolygonVertexIndex").map(FNode::ints).unwrap_or_default();
        if verts.len() < 9 || idx.is_empty() {
            continue;
        }
        let places: Vec<Mat> = match parents.get(key).map(|p| p.iter().filter(|p| models.contains_key(*p)).collect::<Vec<_>>()) {
            Some(ms) if !ms.is_empty() => ms.iter().map(|m| mul(&geometric(models[*m]), &world(m))).collect(),
            _ => vec![ID],
        };
        for place in places {
            let at = mul(&place, &axes);
            let base = out.positions.len() as u32;
            out.positions.extend(verts.as_chunks::<3>().0.iter().map(|c| apply(&at, [c[0] as f32, c[1] as f32, c[2] as f32])));
            let count = out.positions.len() as u32 - base;
            let mut face: Vec<u32> = Vec::new();
            for &i in &idx {
                // (a polygon's last corner is written as -(i + 1))
                let (v, last) = if i < 0 { (-i - 1, true) } else { (i, false) };
                if (v as u64) < u64::from(count) {
                    face.push(base + v as u32);
                }
                if last {
                    fan(&mut out, &face);
                    face.clear();
                }
            }
        }
    }
    clean(&mut out);
    Ok(out)
}

// ------------------------------------------------------------ X3D, VRML

pub fn x3d(data: &[u8]) -> R<Mesh> {
    let data = unpacked(data.to_vec())?;
    let doc = xml(&data)?;
    let defs: HashMap<&str, roxmltree::Node> = doc.descendants().filter_map(|n| Some((attr(n, "DEF")?, n))).collect();
    fn real<'a, 'i>(defs: &HashMap<&str, roxmltree::Node<'a, 'i>>, n: roxmltree::Node<'a, 'i>) -> roxmltree::Node<'a, 'i> {
        attr(n, "USE").and_then(|u| defs.get(u).copied()).unwrap_or(n)
    }
    let (mut m, mut colours, mut coloured) = (Mesh::default(), Colours::default(), false);
    let scene = doc.descendants().find(|n| n.tag_name().name() == "Scene").unwrap_or(doc.root_element());
    let mut stack: Vec<(roxmltree::Node, Mat, u32)> = vec![(scene, ID, 0)];
    while let Some((n, parent, depth)) = stack.pop() {
        let n = real(&defs, n);
        let mut at = parent;
        if n.tag_name().name() == "Transform" {
            let v = |k: &str| attr(n, k).map(floats);
            let mut local = ID;
            if let Some(s) = v("scale").filter(|s| s.len() == 3) {
                local = mul(&local, &scale([s[0], s[1], s[2]]));
            }
            if let Some(r) = v("rotation").filter(|r| r.len() == 4) {
                local = mul(&local, &rotate([r[0], r[1], r[2]], r[3]));
            }
            if let Some(t) = v("translation").filter(|t| t.len() == 3) {
                local = mul(&local, &translate([t[0], t[1], t[2]]));
            }
            at = mul(&local, &parent);
        }
        if n.tag_name().name() == "Shape" {
            let rgb = n
                .descendants()
                .find(|c| c.tag_name().name() == "Material")
                .map(|c| real(&defs, c))
                .and_then(|c| attr(c, "diffuseColor"))
                .map(floats)
                .filter(|c| c.len() >= 3)
                .map(|c| unit_colour(c[0], c[1], c[2]));
            for set in n.children().filter(|c| c.is_element()).map(|c| real(&defs, c)) {
                let tag = set.tag_name().name();
                if !matches!(tag, "IndexedFaceSet" | "IndexedTriangleSet") {
                    continue;
                }
                let Some(pts) = set.children().find(|c| c.tag_name().name() == "Coordinate").map(|c| real(&defs, c)).and_then(|c| attr(c, "point")) else { continue };
                let base = m.positions.len() as u32;
                for p in floats(pts).as_chunks::<3>().0 {
                    m.positions.push(apply(&at, *p));
                }
                let t0 = m.triangles.len();
                if tag == "IndexedFaceSet" {
                    let mut poly = Vec::new();
                    for i in ints(attr(set, "coordIndex").unwrap_or("")).into_iter().chain([-1]) {
                        if i < 0 {
                            fan(&mut m, &poly);
                            poly.clear();
                        } else {
                            poly.push(i as u32 + base);
                        }
                    }
                } else {
                    for t in ints(attr(set, "index").unwrap_or("")).as_chunks::<3>().0 {
                        m.triangles.push([t[0] as u32 + base, t[1] as u32 + base, t[2] as u32 + base]);
                    }
                }
                coloured |= rgb.is_some();
                let mat = match rgb {
                    Some(c) => colours.of(&mut m, c),
                    None => colours.clay(&mut m),
                };
                m.tri_materials.extend(std::iter::repeat_n(mat, m.triangles.len() - t0));
            }
            continue;
        }
        if depth < 64 {
            stack.extend(n.children().filter(|c| c.is_element()).map(|c| (c, at, depth + 1)));
        }
    }
    if !coloured {
        m.tri_materials.clear();
        m.materials.clear();
    }
    clean(&mut m);
    Ok(m)
}

/// VRML 97: each IndexedFaceSet's points and faces, in its shape's colour
/// (where they are placed is not followed: Transform nodes are left alone)
pub fn vrml(data: &[u8]) -> R<Mesh> {
    let data = unpacked(data.to_vec())?;
    let text = String::from_utf8_lossy(&data);
    // (comments out)
    let text: String = text.lines().map(|l| l.split('#').next().unwrap_or("")).collect::<Vec<_>>().join("\n");
    let list = |from: usize, key: &str, until: usize| -> Option<&str> {
        let k = text[from..until].find(key)? + from + key.len();
        let open = text[k..until].find('[')? + k + 1;
        let close = text[open..].find(']')? + open;
        Some(&text[open..close])
    };
    let (mut m, mut colours, mut coloured) = (Mesh::default(), Colours::default(), false);
    let sets: Vec<usize> = text.match_indices("IndexedFaceSet").map(|(i, _)| i).collect();
    for (k, &at) in sets.iter().enumerate() {
        let until = sets.get(k + 1).copied().unwrap_or(text.len());
        let (Some(pts), Some(idx)) = (list(at, "point", until), list(at, "coordIndex", until)) else { continue };
        let base = m.positions.len() as u32;
        for p in floats(pts).as_chunks::<3>().0 {
            m.positions.push(*p);
        }
        let t0 = m.triangles.len();
        let mut poly = Vec::new();
        for i in ints(idx).into_iter().chain([-1]) {
            if i < 0 {
                fan(&mut m, &poly);
                poly.clear();
            } else {
                poly.push(i as u32 + base);
            }
        }
        // its shape's colour: the last diffuseColor before it
        let rgb = text[..at].rfind("diffuseColor").map(|i| floats(text[i + 12..].lines().next().unwrap_or(""))).filter(|c| c.len() >= 3).map(|c| unit_colour(c[0], c[1], c[2]));
        coloured |= rgb.is_some();
        let mat = match rgb {
            Some(c) => colours.of(&mut m, c),
            None => colours.clay(&mut m),
        };
        m.tri_materials.extend(std::iter::repeat_n(mat, m.triangles.len() - t0));
    }
    if !coloured {
        m.tri_materials.clear();
        m.materials.clear();
    }
    clean(&mut m);
    Ok(m)
}

// ------------------------------------------------------------------- USD

/// USD as text (.usda, or the .usda in a .usdz): each Mesh's points and
/// faces, in its displayColor. Binary USD (.usdc) is not read.
pub fn usd(data: Vec<u8>) -> R<Mesh> {
    let data = if data.starts_with(b"PK") {
        let mut z = zip::ZipArchive::new(std::io::Cursor::new(data)).map_err(|_| "This USDZ file is damaged.".to_string())?;
        let first = zip_names(&z).into_iter().find(|n| n.ends_with(".usda") || n.ends_with(".usdc") || n.ends_with(".usd")).ok_or("This USDZ file has no model in it.")?;
        zip_file(&mut z, &first).ok_or("This USDZ file is damaged.")?
    } else {
        data
    };
    if data.starts_with(b"PXR-USDC") {
        return Err("This model is in binary USD, which the preview can't read yet.".into());
    }
    let text = String::from_utf8_lossy(&data);
    let z = text.lines().take(40).any(|l| l.contains("upAxis") && l.contains("\"Z\""));
    let array = |s: &str, key: &str| -> Option<String> {
        let k = s.find(key)? + key.len();
        let open = s[k..].find('[')? + k + 1;
        let close = s[open..].find(']')? + open;
        Some(s[open..close].to_string())
    };
    let (mut m, mut colours, mut coloured) = (Mesh::default(), Colours::default(), false);
    let starts: Vec<usize> = text.match_indices("def Mesh").map(|(i, _)| i).collect();
    for (k, &at) in starts.iter().enumerate() {
        let part = &text[at..starts.get(k + 1).copied().unwrap_or(text.len())];
        let (Some(pts), Some(counts), Some(idx)) = (array(part, " points"), array(part, "faceVertexCounts"), array(part, "faceVertexIndices")) else { continue };
        let base = m.positions.len() as u32;
        for p in floats(&pts).as_chunks::<3>().0 {
            m.positions.push(*p);
        }
        let idx: Vec<u32> = ints(&idx).into_iter().map(|i| i.max(0) as u32 + base).collect();
        let t0 = m.triangles.len();
        let mut i = 0;
        for n in ints(&counts) {
            let n = n.max(0) as usize;
            if let Some(p) = idx.get(i..i + n) {
                fan(&mut m, p);
            }
            i += n;
        }
        let rgb = array(part, "displayColor").map(|c| floats(&c)).filter(|c| c.len() >= 3).map(|c| unit_colour(c[0], c[1], c[2]));
        coloured |= rgb.is_some();
        let mat = match rgb {
            Some(c) => colours.of(&mut m, c),
            None => colours.clay(&mut m),
        };
        m.tri_materials.extend(std::iter::repeat_n(mat, m.triangles.len() - t0));
    }
    if !coloured {
        m.tri_materials.clear();
        m.materials.clear();
    }
    if z {
        z_up(&mut m);
    }
    clean(&mut m);
    Ok(m)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn top(m: &Mesh) -> f32 {
        m.positions.iter().map(|p| p[1]).fold(f32::MIN, f32::max)
    }

    fn colour(m: &Mesh, t: usize) -> [u8; 3] {
        m.materials[m.tri_materials[t] as usize].color.map(|c| (c * 255.0).round() as u8)
    }

    fn zipped(files: &[(&str, &str)]) -> Vec<u8> {
        use std::io::Write;
        let mut z = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        for (n, t) in files {
            z.start_file(*n, zip::write::SimpleFileOptions::default()).unwrap();
            z.write_all(t.as_bytes()).unwrap();
        }
        z.finish().unwrap().into_inner()
    }

    const TRI_3MF: &str = r##"<?xml version="1.0"?>
<model unit="millimeter" xmlns="http://schemas.microsoft.com/3dmanufacturing/core/2015/02" xmlns:p="http://schemas.microsoft.com/3dmanufacturing/production/2015/06">
 <resources>
  <basematerials id="1"><base name="a" displaycolor="#FF0000FF"/><base name="b" displaycolor="#00FF00"/></basematerials>
  <object id="2" type="model" pid="1" pindex="0"><mesh>
   <vertices><vertex x="0" y="0" z="0"/><vertex x="10" y="0" z="0"/><vertex x="0" y="10" z="0"/><vertex x="0" y="0" z="10"/></vertices>
   <triangles><triangle v1="0" v2="2" v3="1"/><triangle v1="0" v2="1" v3="3" p1="1"/><triangle v1="1" v2="2" v3="3"/><triangle v1="2" v2="0" v3="3"/></triangles>
  </mesh></object>
  <object id="3" type="model"><components><component objectid="2" transform="1 0 0 0 1 0 0 0 1 0 0 5"/><component objectid="4" p:path="/3D/other.model"/></components></object>
 </resources>
 <build><item objectid="3" transform="1 0 0 0 1 0 0 0 1 100 0 0"/></build>
</model>"##;

    #[test]
    fn three_mf_with_parts_and_colours() {
        let other = r#"<model xmlns="http://schemas.microsoft.com/3dmanufacturing/core/2015/02"><resources><object id="4"><mesh><vertices><vertex x="0" y="0" z="0"/><vertex x="1" y="0" z="0"/><vertex x="0" y="1" z="0"/></vertices><triangles><triangle v1="0" v2="1" v3="2"/></triangles></mesh></object></resources><build/></model>"#;
        let rels = r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Target="/3D/3dmodel.model" Id="r" Type="http://schemas.microsoft.com/3dmanufacturing/2013/01/3dmodel"/></Relationships>"#;
        let m = tmf(zipped(&[("_rels/.rels", rels), ("3D/3dmodel.model", TRI_3MF), ("3D/other.model", other)])).unwrap();
        assert_eq!(m.triangles.len(), 5);
        // placed: 100 along X; Z (up) was 5 to 15, now Y
        assert_eq!(m.positions[0], [100.0, 5.0, -0.0]);
        assert_eq!(top(&m), 15.0);
        assert_eq!((colour(&m, 0), colour(&m, 1)), ([255, 0, 0], [0, 255, 0]));
    }

    #[test]
    fn amf_ply_and_off() {
        let a = r#"<amf><object id="0"><mesh><vertices>
            <vertex><coordinates><x>0</x><y>0</y><z>0</z></coordinates></vertex>
            <vertex><coordinates><x>1</x><y>0</y><z>0</z></coordinates></vertex>
            <vertex><coordinates><x>0</x><y>0</y><z>2</z></coordinates></vertex></vertices>
            <volume><color><r>0</r><g>0</g><b>1</b></color><triangle><v1>0</v1><v2>1</v2><v3>2</v3></triangle></volume></mesh></object></amf>"#;
        let m = amf(a.as_bytes().to_vec()).unwrap();
        assert_eq!((m.triangles.len(), top(&m), colour(&m, 0)), (1, 2.0, [0, 0, 255]));
        let z = zipped(&[("model.amf", a)]);
        assert_eq!(amf(z).unwrap().triangles.len(), 1);

        let p = "ply\nformat ascii 1.0\nelement vertex 4\nproperty float x\nproperty float y\nproperty float z\nproperty uchar red\nproperty uchar green\nproperty uchar blue\nelement face 1\nproperty list uchar int vertex_indices\nend_header\n0 0 0 255 0 0\n1 0 0 255 0 0\n1 1 0 255 0 0\n0 1 0 255 0 0\n4 0 1 2 3\n";
        let m = ply(p.as_bytes()).unwrap();
        assert_eq!((m.triangles.len(), colour(&m, 1)), (2, [248, 0, 0]));
        // the same in binary, big-endian, with a face colour and a field to skip
        let mut b = b"ply\r\nformat binary_big_endian 1.0\r\nelement vertex 3\r\nproperty double x\r\nproperty double y\r\nproperty double z\r\nproperty short skip\r\nelement face 1\r\nproperty list uchar uint vertex_indices\r\nproperty uchar red\r\nproperty uchar green\r\nproperty uchar blue\r\nend_header\r\n".to_vec();
        for v in [[0.0f64, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 3.0, 0.0]] {
            for c in v {
                b.extend(c.to_be_bytes());
            }
            b.extend([0, 7]);
        }
        b.push(3);
        for i in [0u32, 1, 2] {
            b.extend(i.to_be_bytes());
        }
        b.extend([10, 20, 30]);
        let m = ply(&b).unwrap();
        assert_eq!((m.triangles.len(), top(&m), colour(&m, 0)), (1, 3.0, [10, 20, 30]));

        let o = "COFF\n# a quad\n4 1 4\n0 0 0\n1 0 0\n1 1 0\n0 1 0\n4 0 1 2 3 0 1 0\n";
        let m = off(o).unwrap();
        assert_eq!((m.triangles.len(), colour(&m, 1)), (2, [0, 255, 0]));
    }

    #[test]
    fn three_ds_chunks() {
        fn chunk(id: u16, body: &[u8]) -> Vec<u8> {
            let mut c = id.to_le_bytes().to_vec();
            c.extend((body.len() as u32 + 6).to_le_bytes());
            c.extend(body);
            c
        }
        let mut colour24 = vec![];
        colour24.extend(chunk(0xA000, b"Gold\0"));
        colour24.extend(chunk(0xA020, &chunk(0x0011, &[200, 150, 0])));
        let mat = chunk(0xAFFF, &colour24);
        let mut verts = 3u16.to_le_bytes().to_vec();
        for v in [[0f32, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 0.0, 4.0]] {
            for c in v {
                verts.extend(c.to_le_bytes());
            }
        }
        let mut faces = 1u16.to_le_bytes().to_vec();
        faces.extend([0, 0, 1, 0, 2, 0, 0, 0]);
        let mut fm = b"Gold\0".to_vec();
        fm.extend([1, 0, 0, 0]);
        faces.extend(chunk(0x4130, &fm));
        let mut tri = chunk(0x4110, &verts);
        tri.extend(chunk(0x4120, &faces));
        let mut obj = b"Box\0".to_vec();
        obj.extend(chunk(0x4100, &tri));
        let mut ed = mat;
        ed.extend(chunk(0x4000, &obj));
        let m = three_ds(&chunk(0x4D4D, &chunk(0x3D3D, &ed))).unwrap();
        assert_eq!((m.triangles.len(), top(&m), colour(&m, 0)), (1, 4.0, [200, 150, 0]));
    }

    #[test]
    fn collada_scene() {
        let d = r##"<COLLADA><asset><up_axis>Z_UP</up_axis></asset>
          <library_effects><effect id="fx"><profile_COMMON><technique><phong><diffuse><color>1 1 0 1</color></diffuse></phong></technique></profile_COMMON></effect></library_effects>
          <library_materials><material id="mat"><instance_effect url="#fx"/></material></library_materials>
          <library_geometries><geometry id="g"><mesh>
            <source id="p"><float_array count="12">0 0 0 1 0 0 1 1 0 0 1 0</float_array></source>
            <vertices id="v"><input semantic="POSITION" source="#p"/></vertices>
            <polylist material="sym" count="1"><input semantic="VERTEX" source="#v" offset="0"/><input semantic="NORMAL" source="#n" offset="1"/><vcount>4</vcount><p>0 0 1 0 2 0 3 0</p></polylist>
          </mesh></geometry></library_geometries>
          <library_visual_scenes><visual_scene id="s"><node><translate>0 0 7</translate>
            <instance_geometry url="#g"><bind_material><technique_common><instance_material symbol="sym" target="#mat"/></technique_common></bind_material></instance_geometry></node></visual_scene></library_visual_scenes>
          <scene><instance_visual_scene url="#s"/></scene></COLLADA>"##;
        let m = collada(d.as_bytes()).unwrap();
        assert_eq!((m.triangles.len(), top(&m), colour(&m, 0)), (2, 7.0, [255, 255, 0]));
    }

    #[test]
    fn text_formats() {
        let f = "; FBX 7.4.0 project file\nObjects:  {\n Geometry: 1, \"Geometry::\", \"Mesh\" {\n  Vertices: *12 {\n   a: 0,0,0,1,0,0,1,1,0,0,1,0\n  }\n  PolygonVertexIndex: *4 {\n   a: 0,1,2,-4\n  }\n }\n}\n";
        assert_eq!(fbx_text(f).unwrap().triangles.len(), 2);
        let old = "Model: \"Model::Box\", \"Mesh\" {\n\t\tVertices: 0,0,0,1,0,0\n\t\t,0,2,0\n\t\tPolygonVertexIndex: 0,1,-3\n\t\tEdges: \n}";
        let m = fbx_text(old).unwrap();
        assert_eq!((m.triangles.len(), top(&m)), (1, 2.0));
        // (a point 3 up in Blender's Z, written as Blender does: the object
        // turned -90° X; and the same in a Z-up file without the turn)
        let tri = "Vertices: *9 {\n a: 0,0,0,1,0,0,0,0,3\n }\n PolygonVertexIndex: *3 {\n a: 0,1,-3\n }";
        let blender = format!("Objects: {{\n Geometry: 10, \"Geometry::\", \"Mesh\" {{\n {tri}\n }}\n Model: 20, \"Model::Cone\", \"Mesh\" {{\n  Properties70: {{\n   P: \"Lcl Rotation\", \"Lcl Rotation\", \"\", \"A\",-90,0,0\n  }}\n }}\n}}\nConnections: {{\n C: \"OO\",10,20\n C: \"OO\",20,0\n}}\n");
        let m = fbx_text(&blender).unwrap();
        assert!((top(&m) - 3.0).abs() < 1e-4, "{}", top(&m));
        let zup = format!("GlobalSettings: {{\n Properties70: {{\n  P: \"UpAxis\", \"int\", \"Integer\", \"\",2\n  P: \"FrontAxis\", \"int\", \"Integer\", \"\",1\n  P: \"FrontAxisSign\", \"int\", \"Integer\", \"\",-1\n }}\n}}\nObjects: {{\n Geometry: 10, \"Geometry::\", \"Mesh\" {{\n {tri}\n }}\n}}\n");
        let m = fbx_text(&zup).unwrap();
        assert!((top(&m) - 3.0).abs() < 1e-4, "{}", top(&m));

        let x = r#"<X3D><Scene><Transform translation="0 5 0"><Shape DEF="S"><Appearance><Material diffuseColor="0 1 1"/></Appearance>
            <IndexedFaceSet coordIndex="0 1 2 -1"><Coordinate DEF="C" point="0 0 0, 1 0 0, 0 1 0"/></IndexedFaceSet></Shape></Transform>
            <Shape USE="S"/></Scene></X3D>"#;
        let m = x3d(x.as_bytes()).unwrap();
        assert_eq!((m.triangles.len(), top(&m), colour(&m, 0)), (2, 6.0, [0, 255, 255]));

        let w = "#VRML V2.0 utf8\nShape { appearance Appearance { material Material { diffuseColor 1 0 0 } }\n geometry IndexedFaceSet { coord Coordinate { point [ 0 0 0, 1 0 0, 1 2 0, 0 1 0 ] } # corners\n coordIndex [ 0, 1, 2, 3, -1 ] } }\n";
        let m = vrml(w.as_bytes()).unwrap();
        assert_eq!((m.triangles.len(), top(&m), colour(&m, 0)), (2, 2.0, [255, 0, 0]));

        let u = "#usda 1.0\n(\n    upAxis = \"Z\"\n)\ndef Mesh \"M\" {\n    int[] faceVertexCounts = [3]\n    int[] faceVertexIndices = [0, 1, 2]\n    point3f[] points = [(0, 0, 0), (1, 0, 0), (0, 0, 3)]\n}\n";
        let m = usd(u.as_bytes().to_vec()).unwrap();
        assert_eq!((m.triangles.len(), top(&m)), (1, 3.0));
        assert_eq!(usd(zipped(&[("model.usda", u)])).unwrap().triangles.len(), 1);
        assert!(usd(b"PXR-USDC\0\0".to_vec()).unwrap_err().contains("binary USD"));
    }

    /// Broken files are only not models
    #[test]
    fn broken_files() {
        let samples: Vec<Vec<u8>> = vec![TRI_3MF.as_bytes().to_vec(), b"ply\nformat binary_little_endian 1.0\nelement vertex 99999999\nproperty float x\nelement face 5\nproperty list uchar int vertex_indices\nend_header\n\x01\x02".to_vec(), b"OFF\n3 1\n".to_vec(), vec![0x4D, 0x4D, 0xFF, 0xFF, 0xFF, 0x0F, 0x10, 0x41]];
        for s in samples {
            for n in 0..s.len().min(400) {
                let c = &s[..n];
                let _ = (tmf(c.to_vec()), amf(c.to_vec()), ply(c), off(&String::from_utf8_lossy(c)), three_ds(c), collada(c), fbx_text(&String::from_utf8_lossy(c)), x3d(c), vrml(c), usd(c.to_vec()));
            }
        }
    }
}
