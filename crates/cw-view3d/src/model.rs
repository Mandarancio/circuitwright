//! The geometry of a `.glb`: every mesh of the scene flattened into one
//! list of coloured triangles, in millimetres.

use crate::LoadError;
use glam::{Mat4, Vec3};

/// glTF is in metres.
const MM_PER_UNIT: f32 = 1000.0;

/// One flat triangle.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Triangle {
    /// The corners, millimetres, y up as glTF has it.
    pub corners: [Vec3; 3],
    /// The material's base colour, sRGB.
    pub colour: [u8; 3],
}

/// A triangle soup.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Model {
    pub triangles: Vec<Triangle>,
    /// The nodes that have a name, with their triangles. KiCad calls those
    /// of a component after its reference.
    pub parts: Vec<(String, std::ops::Range<usize>)>,
}

/// What of a model to point out.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Lit {
    /// The names of parts, which take on `colour`.
    pub parts: Vec<String>,
    /// Drawn besides the model, in their own colours.
    pub extra: Vec<Triangle>,
    pub colour: [u8; 3],
}

impl Model {
    /// Reads a binary glTF 2.0 asset.
    pub fn from_glb(bytes: &[u8]) -> Result<Self, LoadError> {
        let gltf =
            gltf::Gltf::from_slice(bytes).map_err(|error| LoadError::Parse(error.to_string()))?;
        let blob = gltf.blob.as_deref();
        let scene = gltf
            .default_scene()
            .or_else(|| gltf.scenes().next())
            .ok_or_else(|| LoadError::Parse("the file has no scene".into()))?;
        let mut model = Self::default();
        let root = Mat4::from_scale(Vec3::splat(MM_PER_UNIT));
        for node in scene.nodes() {
            model.add_node(&node, root, blob)?;
        }
        Ok(model)
    }

    /// Adds the meshes of `node` and everything under it.
    fn add_node(
        &mut self,
        node: &gltf::Node,
        parent: Mat4,
        blob: Option<&[u8]>,
    ) -> Result<(), LoadError> {
        let first = self.triangles.len();
        let transform = parent * Mat4::from_cols_array_2d(&node.transform().matrix());
        if let Some(mesh) = node.mesh() {
            for primitive in mesh.primitives() {
                self.add_primitive(&primitive, transform, blob)?;
            }
        }
        for child in node.children() {
            self.add_node(&child, transform, blob)?;
        }
        // KiCad names the board's own pieces by their meshes.
        let mesh = node.mesh().and_then(|mesh| mesh.name());
        let name = node.name().filter(|name| !name.starts_with("=>"));
        if let Some(name) = name.or(mesh) {
            self.parts.push((name.to_string(), first..self.triangles.len()));
        }
        Ok(())
    }

    /// Adds a primitive's triangles. Lines, points and strips are left out:
    /// a board's solids have none.
    fn add_primitive(
        &mut self,
        primitive: &gltf::Primitive,
        transform: Mat4,
        blob: Option<&[u8]>,
    ) -> Result<(), LoadError> {
        if primitive.mode() != gltf::mesh::Mode::Triangles {
            return Ok(());
        }
        // Only the buffer inside the file is read, never one it points to.
        let reader = primitive.reader(|buffer| match buffer.source() {
            gltf::buffer::Source::Bin => blob,
            gltf::buffer::Source::Uri(_) => None,
        });
        let corners: Vec<Vec3> = reader
            .read_positions()
            .ok_or_else(|| LoadError::Parse("a mesh has no readable positions".into()))?
            .map(|position| transform.transform_point3(position.into()))
            .collect();
        let indices: Vec<u32> = match reader.read_indices() {
            Some(indices) => indices.into_u32().collect(),
            None => (0..corners.len() as u32).collect(),
        };
        let [r, g, b, _] = primitive
            .material()
            .pbr_metallic_roughness()
            .base_color_factor();
        let colour = [r, g, b].map(srgb);
        let corner = |index: u32| {
            corners.get(index as usize).copied().ok_or_else(|| {
                LoadError::Parse(format!("index {index} is past the mesh's vertices"))
            })
        };
        for triangle in indices.as_chunks::<3>().0 {
            self.triangles.push(Triangle {
                corners: [
                    corner(triangle[0])?,
                    corner(triangle[1])?,
                    corner(triangle[2])?,
                ],
                colour,
            });
        }
        Ok(())
    }

    /// The corners of the bounding box, `None` for an empty model.
    pub fn bounds(&self) -> Option<(Vec3, Vec3)> {
        self.triangles
            .iter()
            .flat_map(|triangle| triangle.corners)
            .fold(None, |bounds, corner| match bounds {
                None => Some((corner, corner)),
                Some((min, max)) => Some((min.min(corner), max.max(corner))),
            })
    }
}

/// A linear channel, as glTF states colours, in 8-bit sRGB.
fn srgb(linear: f32) -> u8 {
    let linear = linear.clamp(0.0, 1.0);
    let encoded = if linear <= 0.003_130_8 {
        linear * 12.92
    } else {
        1.055 * linear.powf(1.0 / 2.4) - 0.055
    };
    (encoded * 255.0).round() as u8
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use serde_json::json;

    /// A glb of one unit triangle (metres) in a red material, under a node
    /// moved by `translation`. `indices` are u32.
    pub(crate) fn glb(translation: [f32; 3], indices: &[u32]) -> Vec<u8> {
        let mut bin: Vec<u8> = Vec::new();
        for value in [0.0f32, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0] {
            bin.extend(value.to_le_bytes());
        }
        for index in indices {
            bin.extend(index.to_le_bytes());
        }
        let mut json = json!({
            "asset": {"version": "2.0"},
            "scene": 0,
            "scenes": [{"nodes": [0]}],
            "nodes": [
                {"children": [1], "translation": translation},
                {"mesh": 0}
            ],
            "materials": [{"pbrMetallicRoughness": {"baseColorFactor": [1.0, 0.0, 0.0, 1.0]}}],
            "meshes": [{"primitives": [
                {"attributes": {"POSITION": 0}, "indices": 1, "material": 0}
            ]}],
            "buffers": [{"byteLength": bin.len()}],
            "bufferViews": [
                {"buffer": 0, "byteOffset": 0, "byteLength": 36},
                {"buffer": 0, "byteOffset": 36, "byteLength": indices.len() * 4}
            ],
            "accessors": [
                {"bufferView": 0, "componentType": 5126, "count": 3, "type": "VEC3",
                 "min": [0.0, 0.0, 0.0], "max": [1.0, 1.0, 0.0]},
                {"bufferView": 1, "componentType": 5125, "count": indices.len(), "type": "SCALAR"}
            ]
        })
        .to_string()
        .into_bytes();
        while !json.len().is_multiple_of(4) {
            json.push(b' ');
        }
        let mut out = b"glTF".to_vec();
        out.extend(2u32.to_le_bytes());
        out.extend((12 + 8 + json.len() as u32 + 8 + bin.len() as u32).to_le_bytes());
        out.extend((json.len() as u32).to_le_bytes());
        out.extend(b"JSON");
        out.extend(json);
        out.extend((bin.len() as u32).to_le_bytes());
        out.extend(b"BIN\0");
        out.extend(bin);
        out
    }

    #[test]
    fn a_glb_loads_in_millimetres_with_its_node_transforms() {
        let model = Model::from_glb(&glb([0.0, 0.0, 2.0], &[0, 1, 2])).expect("loads");
        assert_eq!(
            model.triangles[0].corners,
            [
                Vec3::new(0.0, 0.0, 2000.0),
                Vec3::new(1000.0, 0.0, 2000.0),
                Vec3::new(0.0, 1000.0, 2000.0),
            ]
        );
    }

    #[test]
    fn a_triangle_takes_its_material_colour() {
        let model = Model::from_glb(&glb([0.0; 3], &[0, 1, 2])).expect("loads");
        assert_eq!(model.triangles[0].colour, [255, 0, 0]);
    }

    #[test]
    fn an_index_past_the_vertices_is_an_error() {
        assert!(Model::from_glb(&glb([0.0; 3], &[0, 1, 9])).is_err());
    }

    #[test]
    fn garbage_is_an_error() {
        assert!(Model::from_glb(b"not a glb").is_err());
    }

    #[test]
    fn bounds_cover_every_corner() {
        let model = Model::from_glb(&glb([0.0; 3], &[0, 1, 2])).expect("loads");
        assert_eq!(
            model.bounds(),
            Some((Vec3::ZERO, Vec3::new(1000.0, 1000.0, 0.0)))
        );
    }

    #[test]
    fn an_empty_model_has_no_bounds() {
        assert_eq!(Model::default().bounds(), None);
    }
}
