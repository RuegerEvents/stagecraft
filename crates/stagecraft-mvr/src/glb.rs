//! A minimal glTF 2.0 binary writer for MVR geometry: one mesh, one node, positions,
//! normals, 32-bit indices and optional surface colours. Input in MVR space (mm, z up); the file
//! is in glTF space (metres, y up): (x, y, z) → (x, z, −y) / 1000. Deterministic.

use serde_json::{Value, json};

/// The look of a run of triangles. It becomes a glTF material called "StageCraft timber",
/// "StageCraft timber finish" (with a colour of its own) or "StageCraft finish"; BeamCraft
/// reads the names. The default has none.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Finish {
    /// What it is made of: `timber`, `metal` or `cloth`.
    pub material: Option<&'static str>,
    /// sRGB.
    pub color: Option<[u8; 3]>,
}

impl Finish {
    fn name(self) -> Option<String> {
        let words = [self.material, self.color.map(|_| "finish")];
        (self != Self::default()).then(|| words.into_iter().flatten().fold("StageCraft".into(), |n, w| n + " " + w))
    }
}

/// Writes a `.glb`. `normals` may be empty. Indices must be triangles into `positions`.
pub fn write_glb(positions: &[[f32; 3]], normals: &[[f32; 3]], indices: &[u32]) -> Vec<u8> {
    write_colored_glb(positions, normals, indices, &[(indices.len() as u32, Finish::default())])
}

/// One primitive per finish. `runs` covers `indices` in order: how many, and their
/// finish. glTF baseColorFactor is linear.
pub fn write_colored_glb(
    positions: &[[f32; 3]],
    normals: &[[f32; 3]],
    indices: &[u32],
    runs: &[(u32, Finish)],
) -> Vec<u8> {
    debug_assert_eq!(runs.iter().map(|r| r.0 as usize).sum::<usize>(), indices.len());
    let mut looks: Vec<(Finish, Vec<u32>)> = Vec::new();
    let mut rest = indices;
    for &(count, finish) in runs {
        let (run, tail) = rest.split_at(count as usize);
        rest = tail;
        match looks.iter_mut().find(|c| c.0 == finish) {
            Some(c) => c.1.extend(run),
            None if run.is_empty() && !indices.is_empty() => {}
            None => looks.push((finish, run.to_vec())),
        }
    }
    let mut bin: Vec<u8> = Vec::new();
    let (mut views, mut accessors, mut primitives, mut materials) = (vec![], vec![], vec![], vec![]);
    let mut push = |bytes: Vec<u8>, target: u32, mut accessor: Value| {
        accessor["bufferView"] = json!(views.len());
        views.push(json!({"buffer":0,"byteOffset":bin.len(),"byteLength":bytes.len(),"target":target}));
        bin.extend(bytes);
        bin.resize(bin.len().next_multiple_of(4), 0);
        accessors.push(accessor);
        accessors.len() - 1
    };
    let to_gltf = |p: [f32; 3], k: f32| [p[0] * k, p[2] * k, -p[1] * k];
    let bytes = |v: &[[f32; 3]]| v.iter().flatten().flat_map(|x| x.to_le_bytes()).collect::<Vec<u8>>();
    let single = looks.len() == 1;
    for (finish, mut run) in looks {
        // Readers load every vertex of a primitive's accessor, so each finish gets its own.
        let used: Vec<u32> = if single {
            (0..positions.len() as u32).collect()
        } else {
            let mut slot = vec![u32::MAX; positions.len()];
            let mut used = Vec::new();
            for i in &mut run {
                let s = &mut slot[*i as usize];
                if *s == u32::MAX {
                    *s = used.len() as u32;
                    used.push(*i);
                }
                *i = *s;
            }
            used
        };
        let pos: Vec<_> = used.iter().map(|&i| to_gltf(positions[i as usize], 0.001)).collect();
        let bound = |f: fn(f32, f32) -> f32| {
            pos.iter().copied().reduce(|a, b| std::array::from_fn(|i| f(a[i], b[i]))).unwrap_or_default()
        };
        let mut primitive = json!({"attributes":{},"mode":4});
        primitive["attributes"]["POSITION"] = json!(push(
            bytes(&pos),
            34962,
            json!({"componentType":5126,"count":pos.len(),"type":"VEC3","min":bound(f32::min),"max":bound(f32::max)}),
        ));
        if !normals.is_empty() && normals.len() == positions.len() {
            let nrm: Vec<_> = used.iter().map(|&i| to_gltf(normals[i as usize], 1.0)).collect();
            primitive["attributes"]["NORMAL"] =
                json!(push(bytes(&nrm), 34962, json!({"componentType":5126,"count":nrm.len(),"type":"VEC3"})));
        }
        primitive["indices"] = json!(push(
            run.iter().flat_map(|i| i.to_le_bytes()).collect(),
            34963,
            json!({"componentType":5125,"count":run.len(),"type":"SCALAR"}),
        ));
        if let Some(name) = finish.name() {
            let mut look = json!({"metallicFactor":0.0,"roughnessFactor":0.75});
            if let Some(rgb) = finish.color {
                let [r, g, b] = rgb.map(|byte| {
                    let v = byte as f32 / 255.;
                    if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
                });
                look["baseColorFactor"] = json!([r, g, b, 1.0]);
            }
            primitive["material"] = json!(materials.len());
            materials.push(json!({"name":name,"pbrMetallicRoughness":look}));
        }
        primitives.push(primitive);
    }
    let mut root = json!({
        "asset":{"version":"2.0","generator":"StageCraft"},"scene":0,"scenes":[{"nodes":[0]}],
        "nodes":[{"mesh":0}],"meshes":[{"primitives":primitives}],
        "accessors":accessors,"bufferViews":views,"buffers":[{"byteLength":bin.len()}],
    });
    if !materials.is_empty() {
        root["materials"] = json!(materials);
    }
    let mut json = serde_json::to_vec(&root).expect("generated glTF");
    while !json.len().is_multiple_of(4) {
        json.push(b' ');
    }
    let total = 12 + 8 + json.len() + 8 + bin.len();
    let mut out = Vec::with_capacity(total);
    out.extend_from_slice(b"glTF");
    out.extend_from_slice(&2u32.to_le_bytes());
    out.extend_from_slice(&(total as u32).to_le_bytes());
    out.extend_from_slice(&(json.len() as u32).to_le_bytes());
    out.extend_from_slice(b"JSON");
    out.extend_from_slice(&json);
    out.extend_from_slice(&(bin.len() as u32).to_le_bytes());
    out.extend_from_slice(b"BIN\0");
    out.extend_from_slice(&bin);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_colour_gets_its_own_primitive_and_vertices() {
        let p: Vec<_> = (0..9).map(|i| [i as f32 * 1000., 0., 0.]).collect();
        let red = Finish { material: None, color: Some([255, 0, 0]) };
        let none = Finish::default();
        let g = write_colored_glb(&p, &p, &[0, 1, 2, 3, 4, 5, 6, 7, 8], &[(3, none), (3, red), (3, none)]);
        let n = u32::from_le_bytes(g[12..16].try_into().unwrap()) as usize;
        let root: Value = serde_json::from_slice(&g[20..20 + n]).unwrap();
        let prims = root["meshes"][0]["primitives"].as_array().unwrap();
        assert_eq!(prims.len(), 2);
        assert!(prims[0]["material"].is_null() && prims[1]["material"] == 0);
        let count = |i: usize| {
            root["accessors"][prims[i]["attributes"]["POSITION"].as_u64().unwrap() as usize]["count"].clone()
        };
        assert_eq!((count(0), count(1)), (json!(6), json!(3)));
    }

    #[test]
    fn header_and_chunks_are_aligned() {
        let g = write_glb(&[[0.0, 0.0, 0.0], [1000.0, 0.0, 0.0], [0.0, 1000.0, 0.0]], &[], &[0, 1, 2]);
        assert_eq!(&g[0..4], b"glTF");
        assert_eq!(u32::from_le_bytes(g[8..12].try_into().unwrap()) as usize, g.len());
        let json_len = u32::from_le_bytes(g[12..16].try_into().unwrap()) as usize;
        assert_eq!(json_len % 4, 0);
        let json = std::str::from_utf8(&g[20..20 + json_len]).unwrap();
        // y (upstage) becomes −z in glTF, metres.
        assert!(json.contains("\"min\":[0.0,0.0,-1.0]"), "{json}");
        assert_eq!(
            write_glb(&[[1.0, 2.0, 3.0]; 3], &[], &[0, 1, 2]),
            write_glb(&[[1.0, 2.0, 3.0]; 3], &[], &[0, 1, 2])
        );
    }
}
