use gltf::binary::{Glb, Header};
use meshoptimizer as meshopt;
use serde_json::Value;

use super::MAX_MODEL_BYTES;

const EXT: &str = "EXT_meshopt_compression";
const LIMIT: usize = MAX_MODEL_BYTES as usize;

/// Materialize compressed buffer views in the GLB's BIN chunk for the glTF loaders.
pub(super) fn decode(bytes: Vec<u8>) -> Result<Vec<u8>, String> {
    if !bytes.starts_with(b"glTF") {
        return Ok(bytes);
    }
    // gltf's chunk reader subtracts the header length from the declared size.
    let declared_len = bytes
        .get(8..12)
        .map(|word| u32::from_le_bytes(word.try_into().unwrap()) as usize);
    if declared_len != Some(bytes.len()) {
        return Err("Invalid GLB length.".into());
    }
    let glb = Glb::from_slice(&bytes).map_err(|error| error.to_string())?;
    // Only scan the JSON chunk; ordinary GLBs need no JSON parse, copy, or rewrite here.
    // A JSON escape could hide the extension name, so parse in that case as well.
    if !glb
        .json
        .windows(EXT.len())
        .any(|window| window == EXT.as_bytes())
        && !glb.json.windows(2).any(|window| window == b"\\u")
    {
        return Ok(bytes);
    }
    let mut doc: Value = serde_json::from_slice(&glb.json).map_err(|error| error.to_string())?;
    if !doc["bufferViews"].as_array().is_some_and(|views| {
        views
            .iter()
            .any(|view| view["extensions"].get(EXT).is_some())
    }) {
        return Ok(bytes);
    }

    let bin = glb.bin.as_deref().ok_or("Meshopt GLB has no BIN chunk.")?;
    let root = doc.as_object_mut().ok_or("Invalid meshopt GLB JSON.")?;
    let mut buffers = root
        .remove("buffers")
        .and_then(|buffers| match buffers {
            Value::Array(buffers) => Some(buffers),
            _ => None,
        })
        .filter(|buffers| !buffers.is_empty())
        .ok_or("Meshopt GLB has no buffers.")?;
    if buffers[0].get("uri").is_some() {
        return Err("Meshopt GLB buffer 0 is not embedded.".into());
    }
    let bin = bin
        .get(..number(&buffers[0], "byteLength")?)
        .ok_or("Meshopt GLB buffer 0 exceeds the BIN chunk.")?;
    let views = root.get_mut("bufferViews").unwrap().as_array_mut().unwrap();
    // Keep the original BIN offsets when an ordinary view (e.g. a texture) still uses them.
    let mut output = if views
        .iter()
        .any(|view| view["extensions"].get(EXT).is_none() && view["buffer"].as_u64() == Some(0))
    {
        if bin.len() > LIMIT {
            return Err(too_large());
        }
        bin.to_vec()
    } else {
        Vec::new()
    };
    let mut used = vec![false; buffers.len()];
    let mut fallback = vec![false; buffers.len()];
    used[0] = true;
    for (index, view) in views.iter_mut().enumerate() {
        let buffer = number(view, "buffer")?;
        if buffer >= buffers.len() {
            return Err(format!(
                "Invalid buffer reference in GLB bufferView {index}."
            ));
        }
        if let Some(compression) = view["extensions"].get(EXT) {
            fallback[buffer] = true;
            let (offset, length) = append_view(&mut output, bin, view, compression)
                .map_err(|error| format!("Meshopt bufferView {index}: {error}"))?;
            view["buffer"] = 0.into();
            view["byteOffset"] = offset.into();
            view["byteLength"] = length.into();
            remove_extension(view);
        } else {
            used[buffer] = true;
        }
    }

    // Drop superseded fallback buffers, including URI-less placeholders. Bevy
    // otherwise tries to load every listed buffer even when no view uses it.
    let mut remap = vec![0; buffers.len()];
    let mut kept = 0;
    let mut old = 0;
    buffers.retain(|buffer| {
        let keep = used[old]
            || (!fallback[old] && buffer["extensions"][EXT]["fallback"].as_bool() != Some(true));
        if keep {
            remap[old] = kept;
            kept += 1;
        }
        old += 1;
        keep
    });
    for view in views {
        view["buffer"] = remap[number(view, "buffer")?].into();
    }
    for buffer in &mut buffers {
        remove_extension(buffer);
    }
    buffers[0]["byteLength"] = output.len().into();
    root.insert("buffers".into(), buffers.into());
    for key in ["extensionsUsed", "extensionsRequired"] {
        if let Some(extensions) = root.get_mut(key).and_then(Value::as_array_mut) {
            extensions.retain(|extension| extension.as_str() != Some(EXT));
            if extensions.is_empty() {
                root.remove(key);
            }
        }
    }

    let json = serde_json::to_vec(&doc).map_err(|error| error.to_string())?;
    if 28 + align4(json.len()) + align4(output.len()) > LIMIT {
        return Err(too_large());
    }
    Glb {
        header: Header {
            magic: *b"glTF",
            version: 2,
            length: 0, // Glb::to_vec computes the serialized length.
        },
        json: json.into(),
        bin: Some(output.into()),
    }
    .to_vec()
    .map_err(|error| error.to_string())
}

fn number(value: &Value, key: &str) -> Result<usize, String> {
    value[key]
        .as_u64()
        .and_then(|number| usize::try_from(number).ok())
        .ok_or_else(|| format!("Missing or invalid {key}."))
}

fn remove_extension(value: &mut Value) {
    if let Some(extensions) = value.get_mut("extensions").and_then(Value::as_object_mut) {
        extensions.remove(EXT);
        if extensions.is_empty() {
            value.as_object_mut().unwrap().remove("extensions");
        }
    }
}

fn too_large() -> String {
    "The decoded GLB is too large to preview.".into()
}

fn align4(length: usize) -> usize {
    (length + 3) & !3
}

fn append_view(
    output: &mut Vec<u8>,
    bin: &[u8],
    view: &Value,
    compression: &Value,
) -> Result<(usize, usize), String> {
    if number(compression, "buffer")? != 0 {
        return Err("Compressed data must be in the GLB's embedded buffer.".into());
    }
    let offset = if compression.get("byteOffset").is_some() {
        number(compression, "byteOffset")?
    } else {
        0
    };
    let length = number(compression, "byteLength")?;
    let source = offset
        .checked_add(length)
        .and_then(|end| bin.get(offset..end))
        .ok_or("Compressed data lies outside the embedded buffer.")?;
    let stride = number(compression, "byteStride")?;
    let count = number(compression, "count")?;
    let mode = compression["mode"]
        .as_str()
        .ok_or("Missing or invalid mode.")?;
    let filter = match compression.get("filter") {
        Some(filter) => filter.as_str().ok_or("Invalid filter.")?,
        None => "NONE",
    };
    let triangles = mode == "TRIANGLES";
    match mode {
        "ATTRIBUTES" if (4..=256).contains(&stride) && stride % 4 == 0 => match (filter, stride) {
            ("NONE" | "EXPONENTIAL", _) | ("OCTAHEDRAL", 4 | 8) | ("QUATERNION", 8) => {}
            _ => return Err("Unsupported meshopt filter or invalid filter stride.".into()),
        },
        "TRIANGLES" | "INDICES"
            if matches!(stride, 2 | 4) && filter == "NONE" && (!triangles || count % 3 == 0) => {}
        _ => return Err("Unsupported meshopt mode or invalid stride, count, or filter.".into()),
    }
    if count == 0 || (view.get("byteStride").is_some() && number(view, "byteStride")? != stride) {
        return Err("Invalid count or bufferView byteStride.".into());
    }
    let decoded = stride.checked_mul(count).ok_or_else(too_large)?;
    if decoded != number(view, "byteLength")? {
        return Err("Decoded length does not match bufferView byteLength.".into());
    }
    let start = align4(output.len());
    let end = start
        .checked_add(decoded)
        .filter(|end| *end <= LIMIT)
        .ok_or_else(too_large)?;
    output.resize(end, 0);
    let destination = &mut output[start..end];
    let result = match (mode, stride) {
        ("ATTRIBUTES", _) => {
            meshopt::decode_vertex_buffer(destination, count, stride, source, source.len())
                .and_then(|()| match filter {
                    "OCTAHEDRAL" => meshopt::decode_filter_oct(destination, count, stride),
                    "QUATERNION" => meshopt::decode_filter_quat(destination, count, stride),
                    "EXPONENTIAL" => meshopt::decode_filter_exp(destination, count, stride),
                    _ => Ok(()),
                })
        }
        (_, 2) => decode_indices::<u16, 2>(destination, source, count, triangles, u16::to_le_bytes),
        _ => decode_indices::<u32, 4>(destination, source, count, triangles, u32::to_le_bytes),
    };
    result.map_err(|error| error.to_string())?;
    Ok((start, decoded))
}

fn decode_indices<T: meshopt::IndexType, const N: usize>(
    destination: &mut [u8],
    source: &[u8],
    count: usize,
    triangles: bool,
    to_bytes: impl Fn(T) -> [u8; N],
) -> meshopt::Result<()> {
    let mut indices = vec![T::default(); count];
    if triangles {
        meshopt::decode_index_buffer(&mut indices, count, source, source.len())?;
    } else {
        meshopt::decode_index_sequence(&mut indices, count, source, source.len())?;
    }
    for (chunk, index) in destination.chunks_exact_mut(N).zip(indices) {
        chunk.copy_from_slice(&to_bytes(index));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn glb(doc: &Value, bin: Vec<u8>) -> Vec<u8> {
        Glb {
            header: Header {
                magic: *b"glTF",
                version: 2,
                length: 0,
            },
            json: serde_json::to_vec(doc).unwrap().into(),
            bin: Some(bin.into()),
        }
        .to_vec()
        .unwrap()
    }

    fn attributes(input: &[u8], stride: usize) -> Vec<u8> {
        let count = input.len() / stride;
        let capacity = meshopt::encode_vertex_buffer_bound(count, stride).unwrap();
        let mut encoded = vec![0; capacity];
        let length =
            meshopt::encode_vertex_buffer(&mut encoded, capacity, input, count, stride).unwrap();
        encoded.truncate(length);
        encoded
    }

    fn view(offset: usize, length: usize, stride: usize, count: usize, mode: &str) -> Value {
        json!({
            "buffer": 1, "byteLength": stride * count,
            "extensions": { (EXT): {
                "buffer": 0, "byteOffset": offset, "byteLength": length,
                "byteStride": stride, "count": count, "mode": mode
            }}
        })
    }

    fn document(bin_len: usize, views: Vec<Value>) -> Value {
        json!({
            "asset": {"version": "2.0"},
            "extensionsRequired": [EXT],
            "extensionsUsed": ["VENDOR_metadata", EXT],
            "buffers": [
                {"byteLength": bin_len},
                {"byteLength": 64, "extensions": { (EXT): { "fallback": true }}}
            ],
            "bufferViews": views
        })
    }

    #[test]
    fn uncompressed_glb_returns_original_allocation() {
        let bytes = glb(
            &json!({"asset": {"version": "2.0"}}),
            EXT.as_bytes().to_vec(),
        );
        let ptr = bytes.as_ptr();
        let original = bytes.clone();
        let decoded = decode(bytes).unwrap();
        assert_eq!(decoded, original);
        assert_eq!(decoded.as_ptr(), ptr);
    }

    #[test]
    fn expands_attributes_triangles_and_indices_and_preserves_other_views() {
        let vertices = (0..36u8).collect::<Vec<_>>();
        let attr = attributes(&vertices, 12);
        let mut bin = vec![91, 92, 93, 94];
        let mut attr_view = view(bin.len(), attr.len(), 12, 3, "ATTRIBUTES");
        attr_view["byteStride"] = 12.into();
        attr_view["extensions"]["VENDOR_metadata"] = json!({"key": "value"});
        bin.extend_from_slice(&attr);

        let mut encoded = [0; 128];
        let triangle = [0u16, 1, 2];
        let length = meshopt::encode_index_buffer(&mut encoded, 128, &triangle, 3).unwrap();
        let triangle_view = view(bin.len(), length, 2, 3, "TRIANGLES");
        bin.extend_from_slice(&encoded[..length]);
        let indices = [2u32, 70_000, 4];
        let length = meshopt::encode_index_sequence(&mut encoded, 128, &indices, 3).unwrap();
        let index_view = view(bin.len(), length, 4, 3, "INDICES");
        bin.extend_from_slice(&encoded[..length]);

        let mut doc = document(
            bin.len(),
            vec![
                json!({"buffer": 0, "byteLength": 4}),
                attr_view,
                triangle_view,
                index_view,
                json!({"buffer": 2, "byteLength": 4}),
            ],
        );
        doc["buffers"].as_array_mut().unwrap().push(json!({
            "uri": "data:application/octet-stream;base64,AAAAAA==",
            "byteLength": 4
        }));
        let decoded = decode(glb(&doc, bin)).unwrap();
        gltf::Gltf::from_slice(&decoded).unwrap();
        let glb = Glb::from_slice(&decoded).unwrap();
        let doc: Value = serde_json::from_slice(&glb.json).unwrap();
        let bin = glb.bin.unwrap();
        let view_bytes = |index: usize| {
            let view = &doc["bufferViews"][index];
            let offset = view["byteOffset"].as_u64().unwrap_or_default() as usize;
            assert_eq!(offset % 4, 0);
            &bin[offset..offset + number(view, "byteLength").unwrap()]
        };
        assert_eq!(view_bytes(0), [91, 92, 93, 94]);
        assert_eq!(view_bytes(1), vertices);
        assert_eq!(
            view_bytes(2),
            triangle
                .into_iter()
                .flat_map(u16::to_le_bytes)
                .collect::<Vec<_>>()
        );
        assert_eq!(
            view_bytes(3),
            indices
                .into_iter()
                .flat_map(u32::to_le_bytes)
                .collect::<Vec<_>>()
        );
        assert_eq!(doc["bufferViews"][1]["byteStride"], 12);
        assert_eq!(
            doc["bufferViews"][1]["extensions"],
            json!({"VENDOR_metadata": {"key": "value"}})
        );
        assert_eq!(doc["bufferViews"][4]["buffer"], 1);
        assert_eq!(doc["buffers"].as_array().unwrap().len(), 2);
        assert_eq!(doc["extensionsUsed"], json!(["VENDOR_metadata"]));
        assert!(doc.get("extensionsRequired").is_none());
    }

    #[test]
    fn applies_filters_after_attribute_decode() {
        // 24-bit signed mantissa 3, 8-bit exponent 2: 3 * 2^2 = 12.
        let exp = 0x0200_0003u32.to_le_bytes();
        let mut oct = [0; 4];
        meshopt::encode_filter_oct(&mut oct, 1, 4, 5, &[0.0, 0.0, 1.0, 0.0]).unwrap();
        let mut quat = [0; 8];
        meshopt::encode_filter_quat(&mut quat, 1, 8, 12, &[0.0, 0.0, 0.0, 1.0]).unwrap();
        for (filter, packed, expected) in [
            (
                "EXPONENTIAL",
                exp.as_slice(),
                12.0f32.to_le_bytes().to_vec(),
            ),
            ("OCTAHEDRAL", oct.as_slice(), vec![0, 0, 127, 0]),
            (
                "QUATERNION",
                quat.as_slice(),
                vec![0, 0, 0, 0, 0, 0, 255, 127],
            ),
        ] {
            let encoded = attributes(packed, packed.len());
            let mut filtered = view(0, encoded.len(), packed.len(), 1, "ATTRIBUTES");
            let extension = filtered["extensions"][EXT].as_object_mut().unwrap();
            extension.remove("byteOffset");
            extension.insert("filter".into(), filter.into());
            let doc = document(encoded.len(), vec![filtered]);
            let decoded = decode(glb(&doc, encoded)).unwrap();
            let glb = Glb::from_slice(&decoded).unwrap();
            assert_eq!(glb.bin.unwrap().as_ref(), expected, "{filter}");
        }
    }

    #[test]
    fn rejects_oversize_expansion_and_out_of_range_payload() {
        let bin = vec![0; 4];
        let large = view(0, bin.len(), 4, LIMIT / 4 + 1, "ATTRIBUTES");
        let result = decode(glb(&document(bin.len(), vec![large]), bin.clone()));
        assert!(result.unwrap_err().contains("too large"));
        let invalid = view(3, 2, 4, 1, "ATTRIBUTES");
        let result = decode(glb(&document(bin.len(), vec![invalid]), bin));
        assert!(result.unwrap_err().contains("outside"));
    }

    #[test]
    fn rejects_corrupt_stream_and_short_header() {
        let bin = vec![0; 4];
        let corrupt = view(0, bin.len(), 4, 1, "ATTRIBUTES");
        let result = decode(glb(&document(bin.len(), vec![corrupt]), bin));
        assert!(result.unwrap_err().starts_with("Meshopt bufferView 0:"));
        assert!(decode(b"glTF\x02\0\0\0\x01\0\0\0".to_vec()).is_err());
    }
}
