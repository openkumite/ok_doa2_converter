//! Minimal glTF 2.0 binary (.glb) builder: meshes, embedded PNG textures, materials,
//! node hierarchy, skins and animations. No external dependencies beyond serde_json.

use serde_json::{json, Value};

#[derive(Default)]
pub struct Gltf {
    bin: Vec<u8>,
    views: Vec<Value>,
    accessors: Vec<Value>,
    images: Vec<Value>,
    textures: Vec<Value>,
    pub materials: Vec<Value>,
    meshes: Vec<Value>,
    pub nodes: Vec<Value>,
    skins: Vec<Value>,
    animations: Vec<Value>,
    scene_roots: Vec<usize>,
    samplers_added: bool,
}

pub struct Prim {
    pub pos: Vec<[f32; 3]>,
    pub nrm: Vec<[f32; 3]>,
    pub uv: Vec<[f32; 2]>,
    pub idx: Vec<u32>,
    pub material: Option<usize>,
    pub col: Option<Vec<[f32; 4]>>,
    pub joints: Option<Vec<[u16; 4]>>,
    pub weights: Option<Vec<[f32; 4]>>,
    /// the primitive's extras (a stage chunk's {"chunk": k})
    pub extras: Option<Value>,
}

impl Gltf {
    fn push_view(&mut self, bytes: &[u8], target: Option<u32>) -> usize {
        while self.bin.len() % 4 != 0 {
            self.bin.push(0);
        }
        let off = self.bin.len();
        self.bin.extend_from_slice(bytes);
        let mut v = json!({"buffer": 0, "byteOffset": off, "byteLength": bytes.len()});
        if let Some(t) = target {
            v["target"] = json!(t);
        }
        self.views.push(v);
        self.views.len() - 1
    }

    fn accessor_f32<const N: usize>(&mut self, data: &[[f32; N]], ty: &str, minmax: bool, target: Option<u32>) -> usize {
        let bytes: Vec<u8> = data.iter().flatten().flat_map(|f| f.to_le_bytes()).collect();
        let view = self.push_view(&bytes, target);
        let mut a = json!({"bufferView": view, "componentType": 5126, "count": data.len(), "type": ty});
        if minmax && !data.is_empty() {
            let mut mn = [f32::MAX; N];
            let mut mx = [f32::MIN; N];
            for v in data {
                for i in 0..N {
                    mn[i] = mn[i].min(v[i]);
                    mx[i] = mx[i].max(v[i]);
                }
            }
            a["min"] = json!(mn.to_vec());
            a["max"] = json!(mx.to_vec());
        }
        self.accessors.push(a);
        self.accessors.len() - 1
    }

    pub fn add_png(&mut self, png: &[u8]) -> usize {
        if !self.samplers_added {
            self.samplers_added = true;
        }
        let view = self.push_view(png, None);
        self.images.push(json!({"bufferView": view, "mimeType": "image/png"}));
        self.textures.push(json!({"source": self.images.len() - 1, "sampler": 0}));
        self.textures.len() - 1
    }

    pub fn add_material(&mut self, name: &str, tex: Option<usize>, alpha_mask: bool) -> usize {
        self.add_material_mode(name, tex, if alpha_mask { "MASK" } else { "OPAQUE" })
    }

    pub fn add_material_mode(&mut self, name: &str, tex: Option<usize>, mode: &str) -> usize {
        let mut pbr = json!({"metallicFactor": 0.0, "roughnessFactor": 0.85});
        if let Some(t) = tex {
            pbr["baseColorTexture"] = json!({"index": t});
        }
        let mut m = json!({"name": name, "pbrMetallicRoughness": pbr, "doubleSided": true});
        match mode {
            "MASK" => {
                m["alphaMode"] = json!("MASK");
                m["alphaCutoff"] = json!(0.3);
            }
            "BLEND" => m["alphaMode"] = json!("BLEND"),
            _ => {}
        }
        self.materials.push(m);
        self.materials.len() - 1
    }

    pub fn add_mesh(&mut self, name: &str, prims: Vec<Prim>) -> Option<usize> {
        let mut out = Vec::new();
        for p in prims {
            if p.idx.is_empty() {
                continue;
            }
            let pos = self.accessor_f32(&p.pos, "VEC3", true, Some(34962));
            let mut attrs = json!({"POSITION": pos});
            if !p.nrm.is_empty() {
                let nrm: Vec<[f32; 3]> = p
                    .nrm
                    .iter()
                    .map(|n| {
                        let l = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt();
                        if l > 1e-6 { [n[0] / l, n[1] / l, n[2] / l] } else { [0.0, 1.0, 0.0] }
                    })
                    .collect();
                attrs["NORMAL"] = json!(self.accessor_f32(&nrm, "VEC3", false, Some(34962)));
            }
            if !p.uv.is_empty() {
                attrs["TEXCOORD_0"] = json!(self.accessor_f32(&p.uv, "VEC2", false, Some(34962)));
            }
            if let Some(c) = &p.col {
                attrs["COLOR_0"] = json!(self.accessor_f32(c, "VEC4", false, Some(34962)));
            }
            if let (Some(j), Some(w)) = (&p.joints, &p.weights) {
                let jb: Vec<u8> = j.iter().flatten().flat_map(|x| x.to_le_bytes()).collect();
                let jv = self.push_view(&jb, Some(34962));
                self.accessors.push(json!({"bufferView": jv, "componentType": 5123, "count": j.len(), "type": "VEC4"}));
                attrs["JOINTS_0"] = json!(self.accessors.len() - 1);
                attrs["WEIGHTS_0"] = json!(self.accessor_f32(w, "VEC4", false, Some(34962)));
            }
            let ib: Vec<u8> = p.idx.iter().flat_map(|i| i.to_le_bytes()).collect();
            let iv = self.push_view(&ib, Some(34963));
            self.accessors.push(json!({"bufferView": iv, "componentType": 5125, "count": p.idx.len(), "type": "SCALAR"}));
            let mut prim = json!({"attributes": attrs, "indices": self.accessors.len() - 1, "mode": 4});
            if let Some(m) = p.material {
                prim["material"] = json!(m);
            }
            if let Some(e) = p.extras {
                prim["extras"] = e;
            }
            out.push(prim);
        }
        if out.is_empty() {
            return None;
        }
        self.meshes.push(json!({"name": name, "primitives": out}));
        Some(self.meshes.len() - 1)
    }

    pub fn add_node(&mut self, node: Value) -> usize {
        self.nodes.push(node);
        self.nodes.len() - 1
    }

    pub fn add_root(&mut self, node: usize) {
        self.scene_roots.push(node);
    }

    /// Skin: joints = node indices, inverse bind matrices column-major.
    pub fn add_skin(&mut self, joints: Vec<usize>, ibm: &[[f32; 16]], skeleton: usize) -> usize {
        let acc = self.accessor_f32(ibm, "MAT4", false, None);
        self.skins.push(json!({"joints": joints, "inverseBindMatrices": acc, "skeleton": skeleton}));
        self.skins.len() - 1
    }

    /// Animation: per channel (node, "rotation"|"translation"|"scale", keyframe values).
    pub fn add_animation(&mut self, name: &str, times: &[f32], channels: Vec<(usize, &str, Vec<Vec<f32>>)>) {
        let t: Vec<[f32; 1]> = times.iter().map(|&x| [x]).collect();
        let tin = self.accessor_f32(&t, "SCALAR", true, None);
        let mut samplers = Vec::new();
        let mut chans = Vec::new();
        for (node, path, vals) in channels {
            let acc = match path {
                "rotation" => {
                    let v: Vec<[f32; 4]> = vals.iter().map(|q| [q[0], q[1], q[2], q[3]]).collect();
                    self.accessor_f32(&v, "VEC4", false, None)
                }
                _ => {
                    let v: Vec<[f32; 3]> = vals.iter().map(|q| [q[0], q[1], q[2]]).collect();
                    self.accessor_f32(&v, "VEC3", false, None)
                }
            };
            samplers.push(json!({"input": tin, "output": acc, "interpolation": "LINEAR"}));
            chans.push(json!({"sampler": samplers.len() - 1, "target": {"node": node, "path": path}}));
        }
        self.animations.push(json!({"name": name, "samplers": samplers, "channels": chans}));
    }

    pub fn to_glb(mut self) -> Vec<u8> {
        while self.bin.len() % 4 != 0 {
            self.bin.push(0);
        }
        let mut root = json!({
            "asset": {"version": "2.0", "generator": "doa2conv"},
            "scene": 0,
            "scenes": [{"nodes": self.scene_roots}],
            "nodes": self.nodes,
            "buffers": [{"byteLength": self.bin.len()}],
            "bufferViews": self.views,
            "accessors": self.accessors,
        });
        let opt = |root: &mut Value, k: &str, v: Vec<Value>| {
            if !v.is_empty() {
                root[k] = Value::Array(v);
            }
        };
        if !self.textures.is_empty() {
            // nearest filtering keeps the PS2 look crisp; repeat wrapping
            root["samplers"] = json!([{"magFilter": 9729, "minFilter": 9987, "wrapS": 10497, "wrapT": 10497}]);
        }
        opt(&mut root, "images", self.images);
        opt(&mut root, "textures", self.textures);
        opt(&mut root, "materials", self.materials);
        opt(&mut root, "meshes", self.meshes);
        opt(&mut root, "skins", self.skins);
        opt(&mut root, "animations", self.animations);
        let mut js = serde_json::to_vec(&root).unwrap();
        while js.len() % 4 != 0 {
            js.push(b' ');
        }
        let total = 12 + 8 + js.len() + 8 + self.bin.len();
        let mut out = Vec::with_capacity(total);
        out.extend_from_slice(b"glTF");
        out.extend_from_slice(&2u32.to_le_bytes());
        out.extend_from_slice(&(total as u32).to_le_bytes());
        out.extend_from_slice(&(js.len() as u32).to_le_bytes());
        out.extend_from_slice(b"JSON");
        out.extend_from_slice(&js);
        out.extend_from_slice(&(self.bin.len() as u32).to_le_bytes());
        out.extend_from_slice(b"BIN\0");
        out.extend_from_slice(&self.bin);
        out
    }
}
