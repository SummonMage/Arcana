use std::io::Cursor;

use gltf::{
    accessor::{DataType, Dimensions},
    mesh::{Mode, Semantic},
};
use image::{ImageDecoder, Limits};

use crate::{
    invalid, AssetInfo, ContentError, MAX_GLB_TRIANGLES, MAX_GLB_VERTICES, MAX_IMAGE_EDGE,
};

pub(crate) struct Pixels {
    pub width: u32,
    pub height: u32,
    pub channels: usize,
    pub bytes: Vec<u8>,
}

pub(crate) fn png(bytes: &[u8]) -> Result<(AssetInfo, Pixels), ContentError> {
    check_png_chunks(bytes)?;
    let map_err = |e: ::png::DecodingError| invalid("PNG", e.to_string());
    let mut decoder = ::png::Decoder::new(Cursor::new(bytes));
    decoder.set_limits(::png::Limits {
        bytes: 8 * 1024 * 1024,
    });
    decoder.set_ignore_text_chunk(true);
    decoder.set_ignore_iccp_chunk(true);
    decoder.set_transformations(::png::Transformations::normalize_to_color8());
    let mut reader = decoder.read_info().map_err(map_err)?;
    let header = reader.info();
    image_size(header.width, header.height)?;
    if header.animation_control.is_some() {
        return Err(invalid("PNG", "animated PNG is not a static texture"));
    }
    let info = AssetInfo::Png {
        width: header.width,
        height: header.height,
        channels: header.color_type.samples() as u8,
        bit_depth: header.bit_depth as u8,
    };
    let mut pixels = vec![
        0;
        reader
            .output_buffer_size()
            .ok_or(ContentError::Limit("PNG output size"))?
    ];
    let output = reader.next_frame(&mut pixels).map_err(map_err)?;
    reader.finish().map_err(map_err)?;
    Ok((
        info,
        Pixels {
            width: output.width,
            height: output.height,
            channels: output.color_type.samples(),
            bytes: pixels,
        },
    ))
}

fn check_png_chunks(bytes: &[u8]) -> Result<(), ContentError> {
    let mut offset = 8;
    if !bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        return Err(invalid("PNG", "missing PNG signature"));
    }
    for _ in 0..65_536 {
        if !range_fits(offset, 12, bytes.len()) {
            return Err(invalid("PNG", "truncated or missing chunk"));
        }
        let len = u32::from_be_bytes(bytes[offset..offset + 4].try_into().expect("four bytes"));
        let Some(end) = (offset + 12)
            .checked_add(len as usize)
            .filter(|end| *end <= bytes.len())
        else {
            return Err(invalid("PNG", "chunk exceeds file length"));
        };
        match &bytes[offset + 4..offset + 8] {
            b"IEND" if len == 0 && end == bytes.len() => return Ok(()),
            b"IEND" => return Err(invalid("PNG", "expected IEND at end of file")),
            b"acTL" | b"fcTL" | b"fdAT" => {
                return Err(invalid("PNG", "animated PNG is not a static texture"));
            }
            _ => offset = end,
        }
    }
    Err(ContentError::Limit("PNG has more than 65536 chunks"))
}

fn image_size(width: u32, height: u32) -> Result<u64, ContentError> {
    if !(1..=MAX_IMAGE_EDGE).contains(&width) || !(1..=MAX_IMAGE_EDGE).contains(&height) {
        return Err(ContentError::Limit(
            "image dimensions must be 1-4096 pixels",
        ));
    }
    Ok(u64::from(width) * u64::from(height))
}

pub(crate) fn glb(bytes: &[u8]) -> Result<(gltf::Gltf, AssetInfo), ContentError> {
    let bad = |reason: &str| invalid("GLB", reason);
    // Reject trailing content, loose chunks and padded/missing container
    // lengths before letting the glTF crate parse the document.
    if bytes.len() < 28
        || &bytes[..4] != b"glTF"
        || u32_at(bytes, 4) != 2
        || u32_at(bytes, 8) as usize != bytes.len()
    {
        return Err(bad("expected an exact glTF 2.0 binary container"));
    }
    let json_len = u32_at(bytes, 12) as usize;
    if json_len > 4 * 1024 * 1024 {
        return Err(ContentError::Limit("GLB JSON exceeds 4 MiB"));
    }
    let bin_header = 20 + json_len;
    if json_len % 4 != 0
        || &bytes[16..20] != b"JSON"
        || bin_header + 8 > bytes.len()
        || &bytes[bin_header + 4..bin_header + 8] != b"BIN\0"
        || u32_at(bytes, bin_header) as usize != bytes.len() - bin_header - 8
        || bytes.len() % 4 != 0
    {
        return Err(bad(
            "expected exactly one aligned JSON chunk and one BIN chunk",
        ));
    }
    let mut glb = gltf::Gltf::from_slice_without_validation(bytes)
        .map_err(|e| invalid("GLB", e.to_string()))?;
    // The upstream validation hook indexes POSITION before its normal
    // reference checks. Guard the index before calling that hook.
    let json = glb.document.into_json();
    let position_key = gltf::json::validation::Checked::Valid(gltf::Semantic::Positions);
    if json
        .meshes
        .iter()
        .flat_map(|mesh| &mesh.primitives)
        .any(|p| {
            p.attributes
                .get(&position_key)
                .is_some_and(|index| index.value() >= json.accessors.len())
        })
    {
        return Err(bad("POSITION accessor index is out of bounds"));
    }
    glb.document = gltf::Document::from_json(json).map_err(|e| invalid("GLB", e.to_string()))?;
    let bin = glb
        .blob
        .as_deref()
        .ok_or_else(|| bad("missing binary buffer"))?;
    let json = glb.document.as_json();
    if json.buffers.len() != 1 || json.buffers[0].uri.is_some() {
        return Err(bad("only an embedded binary buffer is allowed"));
    }
    if glb.extensions_required().next().is_some()
        || !json.animations.is_empty()
        || !json.skins.is_empty()
        || json.meshes.iter().any(|m| m.weights.is_some())
    {
        return Err(bad(
            "only static meshes without required extensions are supported",
        ));
    }
    if json.meshes.len() > 1024
        || json.nodes.len() > 4096
        || json.scenes.len() > 32
        || json.accessors.len() > 4096
        || json.buffer_views.len() > 4096
        || json.images.len() > 16
    {
        return Err(ContentError::Limit("GLB document objects"));
    }
    let buffer_len = glb
        .buffers()
        .next()
        .ok_or_else(|| bad("missing buffer"))?
        .length();
    if buffer_len > bin.len()
        || bin.len() - buffer_len > 3
        || bin[buffer_len..].iter().any(|value| *value != 0)
    {
        return Err(bad("buffer length or padding is invalid"));
    }
    for view in glb.views() {
        if !range_fits(view.offset(), view.length(), buffer_len) {
            return Err(bad("buffer view exceeds binary data"));
        }
    }
    for accessor in glb.accessors() {
        let Some(view) = accessor.view() else {
            return Err(bad("accessor must reference an embedded buffer view"));
        };
        let element = accessor.size();
        let stride = view.stride().unwrap_or(element);
        let alignment = accessor.data_type().size();
        let max_count = match accessor.dimensions() {
            Dimensions::Scalar => MAX_GLB_TRIANGLES * 3,
            _ => MAX_GLB_VERTICES,
        };
        if accessor.sparse().is_some()
            || !matches!(
                accessor.dimensions(),
                Dimensions::Scalar | Dimensions::Vec2 | Dimensions::Vec3 | Dimensions::Vec4
            )
            || stride < element
            || stride % alignment != 0
            || accessor.offset() % alignment != 0
            || view
                .offset()
                .checked_add(accessor.offset())
                .is_none_or(|offset| offset % alignment != 0)
            || accessor.count() == 0
            || accessor.count() > max_count
            || (accessor.count() - 1)
                .checked_mul(stride)
                .and_then(|n| n.checked_add(element))
                .is_none_or(|len| !range_fits(accessor.offset(), len, view.length()))
        {
            return Err(bad("unsupported accessor storage, alignment or bounds"));
        }
    }
    let mut pixels = 0;
    for asset in &json.images {
        let (Some(index), Some(mime_type), None) =
            (&asset.buffer_view, &asset.mime_type, &asset.uri)
        else {
            return Err(bad(
                "embed textures with a MIME type in a buffer view; image URIs are not allowed",
            ));
        };
        let view = glb
            .views()
            .nth(index.value())
            .ok_or_else(|| bad("invalid image view index"))?;
        let bytes = &bin[view.offset()..][..view.length()];
        let size = match mime_type.0.as_str() {
            "image/png" => {
                let (_, pixels) = png(bytes)?;
                image_size(pixels.width, pixels.height)?
            }
            "image/jpeg" => {
                let err = |e: image::ImageError| invalid("GLB JPEG", e.to_string());
                let mut jpeg =
                    image::codecs::jpeg::JpegDecoder::new(Cursor::new(bytes)).map_err(err)?;
                let (width, height) = jpeg.dimensions();
                let size = image_size(width, height)?;
                let mut limits = Limits::default();
                limits.max_image_width = Some(MAX_IMAGE_EDGE);
                limits.max_image_height = Some(MAX_IMAGE_EDGE);
                limits.max_alloc = Some(64 * 1024 * 1024);
                jpeg.set_limits(limits).map_err(err)?;
                let mut output = vec![0; jpeg.total_bytes() as usize];
                jpeg.read_image(&mut output).map_err(err)?;
                size
            }
            _ => return Err(bad("embedded textures must be PNG or JPEG")),
        };
        pixels += size;
        if pixels > 32 * 1024 * 1024 {
            return Err(ContentError::Limit("GLB texture pixels exceed 32 Mi"));
        }
    }
    let mut vertices = 0;
    let mut triangles = 0;
    let mut meshes = vec![(0usize, 0usize); json.meshes.len()];
    for mesh in glb.meshes() {
        for primitive in mesh.primitives() {
            let Some(position) = primitive.get(&Semantic::Positions) else {
                return Err(bad("every primitive must supply vertex positions"));
            };
            if primitive.mode() != Mode::Triangles
                || primitive.morph_targets().len() != 0
                || position.data_type() != DataType::F32
                || position.dimensions() != Dimensions::Vec3
                || position.normalized()
            {
                return Err(bad("triangles with float VEC3 positions are required"));
            }
            let count = position.count();
            let index_count = match primitive.indices() {
                Some(indices)
                    if indices.dimensions() == Dimensions::Scalar
                        && matches!(
                            indices.data_type(),
                            DataType::U8 | DataType::U16 | DataType::U32
                        )
                        && !indices.normalized() =>
                {
                    indices.count()
                }
                Some(_) => return Err(bad("invalid index accessor type")),
                None => count,
            };
            if index_count % 3 != 0 {
                return Err(bad("incomplete triangle"));
            }
            vertices += count;
            triangles += index_count / 3;
            meshes[mesh.index()].0 += index_count / 3;
            meshes[mesh.index()].1 += count;
            if triangles > MAX_GLB_TRIANGLES
                || vertices > MAX_GLB_VERTICES
                || primitive.attributes().len() > 16
            {
                return Err(ContentError::Limit("GLB geometry budgets"));
            }
            for (semantic, attribute) in primitive.attributes() {
                let kind_ok = match semantic {
                    Semantic::Positions | Semantic::Normals => {
                        attribute.data_type() == DataType::F32
                            && attribute.dimensions() == Dimensions::Vec3
                    }
                    Semantic::Tangents => {
                        attribute.data_type() == DataType::F32
                            && attribute.dimensions() == Dimensions::Vec4
                    }
                    Semantic::Colors(_) => {
                        matches!(attribute.dimensions(), Dimensions::Vec3 | Dimensions::Vec4)
                    }
                    Semantic::TexCoords(_) => attribute.dimensions() == Dimensions::Vec2,
                    _ => false,
                };
                let component_ok = match attribute.data_type() {
                    DataType::F32 => !attribute.normalized(),
                    DataType::U8 | DataType::U16 => attribute.normalized(),
                    _ => false,
                };
                if attribute.count() != count || !kind_ok || !component_ok {
                    return Err(bad("unsupported vertex attribute or mismatched count"));
                }
                if attribute.data_type() == DataType::F32 {
                    let view = attribute
                        .view()
                        .ok_or_else(|| bad("missing attribute view"))?;
                    let begin = view.offset() + attribute.offset();
                    let size = attribute.size();
                    let stride = view.stride().unwrap_or(size);
                    for i in 0..count {
                        let from = begin + stride * i;
                        if bin[from..from + size].chunks_exact(4).any(|v| {
                            let f = f32::from_le_bytes([v[0], v[1], v[2], v[3]]);
                            !(-1_000_000.0..=1_000_000.0).contains(&f)
                        }) {
                            return Err(bad("vertex attribute is non-finite or out of bounds"));
                        }
                    }
                }
            }
            if primitive
                .reader(|_| Some(bin))
                .read_indices()
                .is_some_and(|indices| indices.into_u32().any(|index| index as usize >= count))
            {
                return Err(bad("triangle index exceeds vertex count"));
            }
        }
    }
    let mut parent_counts = vec![0u8; json.nodes.len()];
    for node in glb.nodes() {
        if node
            .transform()
            .matrix()
            .into_iter()
            .flatten()
            .any(|f| !(-1_000_000.0..=1_000_000.0).contains(&f))
        {
            return Err(bad("node transform is non-finite or out of bounds"));
        }
        for child in node.children() {
            let count = &mut parent_counts[child.index()];
            if *count != 0 {
                return Err(bad("nodes with multiple parents are not supported"));
            }
            *count = 1;
        }
    }
    let roots = glb
        .nodes()
        .filter(|n| parent_counts[n.index()] == 0)
        .collect::<Vec<_>>();
    let mut visited = 0;
    let mut stack = roots.into_iter().map(|n| (n, 0)).collect::<Vec<_>>();
    while let Some((node, depth)) = stack.pop() {
        if depth > 32 {
            return Err(ContentError::Limit("GLB node depth exceeds 32"));
        }
        visited += 1;
        stack.extend(node.children().map(|child| (child, depth + 1)));
    }
    if visited != json.nodes.len() {
        return Err(bad("cyclic node hierarchy"));
    }
    let mut all_scene_triangles = 0;
    let mut all_scene_vertices = 0;
    for scene in glb.scenes() {
        let mut seen = std::collections::HashSet::new();
        let mut stack = Vec::new();
        for node in scene.nodes() {
            if parent_counts[node.index()] != 0 || !seen.insert(node.index()) {
                return Err(bad("invalid or duplicate scene root"));
            }
            stack.push(node);
        }
        while let Some(node) = stack.pop() {
            if let Some(mesh) = node.mesh() {
                all_scene_triangles += meshes[mesh.index()].0;
                all_scene_vertices += meshes[mesh.index()].1;
                if all_scene_triangles > MAX_GLB_TRIANGLES || all_scene_vertices > MAX_GLB_VERTICES
                {
                    return Err(ContentError::Limit("GLB scene instancing budget"));
                }
            }
            stack.extend(node.children());
        }
    }
    if triangles == 0 || all_scene_triangles == 0 {
        return Err(bad("no drawable triangles in a scene"));
    }
    let info = AssetInfo::Glb {
        meshes: json.meshes.len(),
        vertices,
        triangles,
        textures: json.textures.len(),
    };
    Ok((glb, info))
}

fn range_fits(offset: usize, len: usize, limit: usize) -> bool {
    offset.checked_add(len).is_some_and(|end| end <= limit)
}

pub(crate) struct Wav<'a> {
    pub channels: u16,
    pub sample_rate: u32,
    pub bits: u16,
    pub frames: u32,
    samples: &'a [u8],
    float: bool,
}

impl Wav<'_> {
    pub(crate) fn info(&self) -> AssetInfo {
        AssetInfo::Wav {
            channels: self.channels,
            sample_rate: self.sample_rate,
            bits_per_sample: self.bits,
            frames: self.frames,
        }
    }

    pub(crate) fn samples(&self) -> impl Iterator<Item = f32> + '_ {
        self.samples
            .chunks_exact(usize::from(self.bits / 8))
            .map(|sample| match sample {
                [a] => (f32::from(*a) - 128.0) / 128.0,
                &[a, b] => f32::from(i16::from_le_bytes([a, b])) / 32768.0,
                &[a, b, c] => (i32::from_le_bytes([0, a, b, c]) as f32) / 2147483648.0,
                &[a, b, c, d] if self.float => f32::from_le_bytes([a, b, c, d]),
                &[a, b, c, d] => (i32::from_le_bytes([a, b, c, d]) as f32) / 2147483648.0,
                _ => unreachable!("validated WAV sample size"),
            })
    }
}

pub(crate) fn wav(bytes: &[u8]) -> Result<Wav<'_>, ContentError> {
    let bad = |reason: &str| invalid("WAV", reason);
    if bytes.len() < 12
        || &bytes[..4] != b"RIFF"
        || &bytes[8..12] != b"WAVE"
        || u32_at(bytes, 4) as usize != bytes.len() - 8
    {
        return Err(bad("expected an exact RIFF WAVE container"));
    }
    let mut cursor = 12;
    let mut fmt = None;
    let mut data = None;
    let mut chunk_count = 0;
    while cursor < bytes.len() {
        chunk_count += 1;
        if chunk_count > 1024 {
            return Err(ContentError::Limit("WAV chunks"));
        }
        if !range_fits(cursor, 8, bytes.len()) {
            return Err(bad("truncated chunk header"));
        }
        let size = u32_at(bytes, cursor + 4) as usize;
        let start = cursor + 8;
        if size
            .checked_add(size % 2)
            .is_none_or(|len| !range_fits(start, len, bytes.len()))
        {
            return Err(bad("truncated chunk or padding"));
        }
        let chunk = &bytes[start..start + size];
        match &bytes[cursor..cursor + 4] {
            b"fmt " if fmt.is_none() && size >= 16 && data.is_none() => fmt = Some(chunk),
            b"data" if data.is_none() && fmt.is_some() => data = Some(chunk),
            b"fmt " | b"data" => return Err(bad("invalid or duplicate fmt/data chunk")),
            _ => {}
        }
        cursor = start + size + (size % 2);
    }
    let fmt = fmt.ok_or_else(|| bad("missing fmt chunk"))?;
    let samples = data.ok_or_else(|| bad("missing data chunk"))?;
    let format = u16_at(fmt, 0);
    let channels = u16_at(fmt, 2);
    let sample_rate = u32_at(fmt, 4);
    let bits = u16_at(fmt, 14);
    if (fmt.len() != 16 && !(fmt.len() == 18 && u16_at(fmt, 16) == 0))
        || !matches!((format, bits), (1, 8 | 16 | 24 | 32) | (3, 32))
        || !matches!(channels, 1 | 2)
        || !(8_000..=192_000).contains(&sample_rate)
    {
        return Err(bad(
            "expected mono or stereo PCM (8/16/24/32-bit) or float32 at 8-192 kHz",
        ));
    }
    let align = channels * (bits / 8);
    if align != u16_at(fmt, 12)
        || u32::from(align) * sample_rate != u32_at(fmt, 8)
        || samples.is_empty()
        || samples.len() % usize::from(align) != 0
    {
        return Err(bad("inconsistent block alignment, byte rate or frame data"));
    }
    let frames = (samples.len() / usize::from(align)) as u32;
    if frames > sample_rate * 300 {
        return Err(ContentError::Limit("WAV duration exceeds 300 seconds"));
    }
    let wav = Wav {
        channels,
        sample_rate,
        bits,
        frames,
        samples,
        float: format == 3,
    };
    if wav.float && wav.samples().any(|sample| !(-1.0..=1.0).contains(&sample)) {
        return Err(bad("float samples must be finite and in -1..=1"));
    }
    Ok(wav)
}

fn u16_at(bytes: &[u8], offset: usize) -> u16 {
    u16::from_le_bytes([bytes[offset], bytes[offset + 1]])
}

fn u32_at(bytes: &[u8], offset: usize) -> u32 {
    u32::from_le_bytes([
        bytes[offset],
        bytes[offset + 1],
        bytes[offset + 2],
        bytes[offset + 3],
    ])
}
