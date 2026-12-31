//! Adds the fitted hair cards to the body mesh so they can stand in for its groom.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::{Value, json};

const PARTS: [&str; 6] = ["bufferViews", "accessors", "images", "samplers", "textures", "materials"];
const BAD: &str = "The Characters module contains an invalid model";

pub(super) fn read(bytes: &[u8]) -> Result<(Value, &[u8]), String> {
    let word = |at: usize| bytes.get(at..at + 4).map(|word| u32::from_le_bytes(word.try_into().unwrap()) as usize);
    let end = 20usize.checked_add(word(12).ok_or(BAD)?).ok_or(BAD)?;
    let json = bytes.get(20..end).ok_or(BAD)?;
    let start = end.checked_add(8).ok_or(BAD)?;
    let bin = bytes.get(start..).ok_or(BAD)?;
    if bytes.get(..4) != Some(b"glTF") || word(4) != Some(2) || word(8) != Some(bytes.len())
        || bytes.get(16..20) != Some(b"JSON") || bytes.get(end + 4..start) != Some(b"BIN\0")
        || word(end) != Some(bin.len())
    {
        return Err(BAD.into());
    }
    let doc = serde_json::from_slice(json).map_err(|_| BAD)?;
    Ok((doc, bin))
}

fn move_index(value: &mut Value, name: &str, from: usize) -> Result<(), String> {
    if let Some(index) = value.get_mut(name) {
        let at = index.as_u64().ok_or(BAD)?;
        *index = at.checked_add(from as u64).ok_or(BAD)?.into();
    }
    Ok(())
}

fn skin_order(doc: &Value) -> Option<Vec<&str>> {
    doc.get("skins")?.get(0)?.get("joints")?.as_array()?.iter().map(|joint| {
        doc["nodes"].get(joint.as_u64()? as usize)?.get("name")?.as_str()
    }).collect()
}

pub(super) fn with_cards(body: &[u8], cards: &[u8]) -> Result<Vec<u8>, String> {
    let (mut doc, first) = read(body)?;
    let (mut piece, second) = read(cards)?;
    let order = skin_order(&doc).ok_or(BAD)?;
    if skin_order(&piece).as_ref() != Some(&order) {
        return Err("The body and hair cards in the Characters module use different rigs".into());
    }
    let from = first.len().next_multiple_of(4);
    let [views, accessors, images, samplers, textures, materials] =
        PARTS.map(|part| doc[part].as_array().map_or(0, Vec::len));
    for view in piece["bufferViews"].as_array_mut().ok_or(BAD)? {
        let offset = view.get("byteOffset").and_then(Value::as_u64).unwrap_or(0);
        view["byteOffset"] = offset.checked_add(from as u64).ok_or(BAD)?.into();
    }
    for part in ["accessors", "images"] {
        if let Some(list) = piece[part].as_array_mut() {
            for value in list {
                if value.get("sparse").is_some() {
                    return Err(BAD.into());
                }
                move_index(value, "bufferView", views)?;
            }
        }
    }
    if let Some(list) = piece["textures"].as_array_mut() {
        for texture in list {
            move_index(texture, "source", images)?;
            move_index(texture, "sampler", samplers)?;
        }
    }
    for material in piece["materials"].as_array_mut().ok_or(BAD)? {
        for field in ["normalTexture", "occlusionTexture", "emissiveTexture"] {
            if let Some(texture) = material.get_mut(field) { move_index(texture, "index", textures)?; }
        }
        if let Some(pbr) = material.get_mut("pbrMetallicRoughness") {
            for field in ["baseColorTexture", "metallicRoughnessTexture"] {
                if let Some(texture) = pbr.get_mut(field) { move_index(texture, "index", textures)?; }
            }
        }
    }
    let primitives_of = |doc: &mut Value| -> Option<Vec<Value>> {
        let parts = doc.get_mut("meshes")?.get_mut(0)?.get_mut("primitives")?;
        parts.take().as_array().cloned()
    };
    let mut primitives = primitives_of(&mut piece).ok_or(BAD)?;
    for part in &mut primitives {
        move_index(part, "indices", accessors)?;
        move_index(part, "material", materials)?;
        for index in part["attributes"].as_object_mut().ok_or(BAD)?.values_mut() {
            *index = index.as_u64().ok_or(BAD)?.checked_add(accessors as u64).ok_or(BAD)?.into();
        }
    }
    let mut body_parts = primitives_of(&mut doc).ok_or(BAD)?;
    body_parts.append(&mut primitives);
    doc["meshes"][0]["primitives"] = Value::Array(body_parts);
    for part in PARTS {
        if let Some(mut list) = piece[part].take().as_array().cloned() {
            if let Some(ours) = doc[part].as_array_mut() { ours.append(&mut list); }
            else { doc[part] = Value::Array(list); }
        }
    }
    let mut bin = Vec::with_capacity(from.checked_add(second.len()).ok_or(BAD)?);
    bin.extend_from_slice(first);
    bin.resize(from, 0);
    bin.extend_from_slice(second);
    write(doc, &bin)
}

/// Keeps the animation samplers, skin matrices and the node hierarchy. The source mesh and its pictures take no part.
pub(super) fn motion(bytes: &[u8]) -> Result<(Vec<u8>, Vec<String>), String> {
    let (mut source, bin) = read(bytes)?;
    let mut doc = json!({});
    for key in ["asset", "scene", "scenes", "nodes", "skins", "animations"] {
        doc[key] = source[key].take();
    }
    for node in doc["nodes"].as_array_mut().ok_or(BAD)? {
        let fields = node.as_object_mut().ok_or(BAD)?;
        fields.remove("mesh");
        fields.remove("skin");
    }

    let mut used = BTreeSet::new();
    let use_accessor = |value: &Value, used: &mut BTreeSet<usize>| -> Result<(), String> {
        used.insert(value.as_u64().ok_or(BAD)? as usize);
        Ok(())
    };
    let mut names = Vec::new();
    for clip in doc["animations"].as_array_mut().ok_or(BAD)? {
        names.push(clip["name"].as_str().ok_or(BAD)?.to_owned());
        for sampler in clip["samplers"].as_array_mut().ok_or(BAD)? {
            use_accessor(&sampler["input"], &mut used)?;
            use_accessor(&sampler["output"], &mut used)?;
        }
    }
    for skin in doc["skins"].as_array_mut().ok_or(BAD)? {
        use_accessor(&skin["inverseBindMatrices"], &mut used)?;
    }
    let mut accessors = Vec::new();
    let mut views = Vec::new();
    let mut copied = Vec::new();
    let mut seen_views = BTreeMap::new();
    let mut seen_accessors = BTreeMap::new();
    for index in used {
        let mut accessor = source["accessors"].get_mut(index).ok_or(BAD)?.take();
        if accessor.get("sparse").is_some() {
            return Err(BAD.into());
        }
        let view = accessor["bufferView"].as_u64().ok_or(BAD)? as usize;
        let moved = if let Some(moved) = seen_views.get(&view) {
            *moved
        } else {
            let mut entry = source["bufferViews"].get_mut(view).ok_or(BAD)?.take();
            let start = entry["byteOffset"].as_u64().unwrap_or(0) as usize;
            let end = start.checked_add(entry["byteLength"].as_u64().ok_or(BAD)? as usize).ok_or(BAD)?;
            copied.resize(copied.len().next_multiple_of(4), 0);
            entry["byteOffset"] = copied.len().into();
            copied.extend_from_slice(bin.get(start..end).ok_or(BAD)?);
            let moved = views.len();
            views.push(entry);
            seen_views.insert(view, moved);
            moved
        };
        accessor["bufferView"] = moved.into();
        seen_accessors.insert(index, accessors.len());
        accessors.push(accessor);
    }
    let rewrite = |value: &mut Value| {
        let index = value.as_u64().ok_or(BAD)? as usize;
        *value = (*seen_accessors.get(&index).ok_or(BAD)?).into();
        Ok::<(), String>(())
    };
    for clip in doc["animations"].as_array_mut().ok_or(BAD)? {
        for sampler in clip["samplers"].as_array_mut().ok_or(BAD)? {
            rewrite(&mut sampler["input"])?;
            rewrite(&mut sampler["output"])?;
        }
    }
    for skin in doc["skins"].as_array_mut().ok_or(BAD)? {
        rewrite(&mut skin["inverseBindMatrices"])?;
    }
    doc["accessors"] = Value::Array(accessors);
    doc["bufferViews"] = Value::Array(views);
    Ok((write(doc, &copied)?, names))
}

fn write(mut doc: Value, bytes: &[u8]) -> Result<Vec<u8>, String> {
    let end = bytes.len().next_multiple_of(4);
    doc["buffers"] = json!([{ "byteLength": end }]);
    let mut header = serde_json::to_vec(&doc).map_err(|_| BAD)?;
    header.resize(header.len().next_multiple_of(4), b' ');
    let length = u32::try_from(28 + header.len() + end).map_err(|_| BAD)?;
    let mut out = Vec::with_capacity(length as usize);
    out.extend_from_slice(b"glTF\x02\0\0\0");
    out.extend_from_slice(&length.to_le_bytes());
    out.extend_from_slice(&(header.len() as u32).to_le_bytes());
    out.extend_from_slice(b"JSON");
    out.extend(header);
    out.extend_from_slice(&(end as u32).to_le_bytes());
    out.extend_from_slice(b"BIN\0");
    out.extend_from_slice(bytes);
    out.resize(length as usize, 0);
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use horizon::render3d::nanite::mesh3d::import::{NoFiles, import, import_motion};

    #[test]
    fn the_engine_reads_appended_hair_material_and_texture() {
        let body = super::super::plain_figure();
        let (mut card, bins) = read(&body).unwrap();
        let bin_len = bins.len();
        let mut data = bins.to_vec();
        let texture = horizon::desktop::encode_png_rgba(1, 1, &[90, 60, 40, 255]).unwrap();
        data.extend_from_slice(&texture);
        let views = card["bufferViews"].as_array_mut().unwrap();
        let view = views.len();
        views.push(json!({ "buffer": 0, "byteOffset": bin_len, "byteLength": texture.len() }));
        card["images"] = json!([{ "bufferView": view, "mimeType": "image/png" }]);
        card["textures"] = json!([{ "source": 0 }]);
        card["materials"] = json!([{
            "name": "test_cards",
            "pbrMetallicRoughness": { "baseColorTexture": { "index": 0 } }
        }]);
        let mut primitive = card["meshes"][0]["primitives"][0].clone();
        primitive["material"] = 0.into();
        card["meshes"][0]["primitives"] = json!([primitive]);

        let body = with_cards(&body, &write(card, &data).unwrap()).unwrap();
        let merged = import("body.glb", &body, &NoFiles).unwrap();
        let material = *merged.meshes[0].slot_materials.last().unwrap();
        let material = &merged.materials[material.unwrap()];
        assert_eq!(material.name, "test_cards");
        assert!(material.base_color_map.is_some());
    }

    #[test]
    fn the_kit_keeps_the_player_skin_and_every_movement_clip() {
        let original = super::super::FIGURE;
        let (stripped, names) = motion(original).unwrap();
        assert!(stripped.len() < original.len() / 2);
        let original = import_motion("player.glb", original, &NoFiles).unwrap();
        let stripped = import_motion("player_clips.glb", &stripped, &NoFiles).unwrap();
        assert_eq!(stripped.clips.iter().map(|clip| &clip.name).collect::<Vec<_>>(), names.iter().collect::<Vec<_>>());
        assert_eq!(stripped.clips.len(), original.clips.len());
        assert_eq!(stripped.skins[0].joints, original.skins[0].joints);
    }
}
