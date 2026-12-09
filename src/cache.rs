//! Preview raster cache and shared hashing and undo snapshot helpers.

use crate::ast::{Document, NodeId, NodeKind};
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::SystemTime;

static MAX_CACHE_ENTRIES: AtomicUsize = AtomicUsize::new(50);

#[cfg(test)]
std::thread_local! {
    static TEST_MAX_CACHE_ENTRIES: std::cell::Cell<Option<usize>> = const { std::cell::Cell::new(None) };
}

pub fn set_max_cache_entries(n: usize) {
    MAX_CACHE_ENTRIES.store(n, Ordering::Relaxed);
}

pub(crate) fn max_cache_entries() -> usize {
    #[cfg(test)]
    if let Some(n) = TEST_MAX_CACHE_ENTRIES.with(std::cell::Cell::get) {
        return n;
    }
    MAX_CACHE_ENTRIES.load(Ordering::Relaxed)
}

pub(crate) fn hash_bytes(data: &[u8]) -> String {
    let digest = Sha256::digest(data);
    digest.iter().map(|b| format!("{b:02x}")).collect()
}

pub fn hash_text(text: &str) -> String {
    hash_bytes(text.as_bytes())
}

pub(crate) fn hash_file(path: &Path) -> std::io::Result<String> {
    let data = fs::read(path)?;
    Ok(hash_bytes(&data))
}

/// Prune `cache/raster/*.png` to `max_cache_entries`.
pub(crate) fn prune_raster_dir(dir: &Path) {
    let max = max_cache_entries();
    let Ok(rd) = fs::read_dir(dir) else {
        return;
    };
    let mut entries: Vec<(PathBuf, Option<SystemTime>)> = Vec::new();
    for ent in rd.flatten() {
        let path = ent.path();
        if path.extension().and_then(|s| s.to_str()) != Some("png") {
            continue;
        }
        if !path.is_file() {
            continue;
        }
        let atime = fs::metadata(&path).ok().and_then(|m| m.accessed().ok());
        entries.push((path, atime));
    }
    if entries.len() <= max {
        return;
    }
    entries.sort_by_key(|(_, t)| t.unwrap_or(SystemTime::UNIX_EPOCH));
    let excess = entries.len() - max;
    for (path, _) in entries.into_iter().take(excess) {
        let _ = fs::remove_file(path);
    }
}

pub(crate) fn node_to_json(doc: &Document, id: NodeId) -> Value {
    match &doc.node(id).kind {
        NodeKind::Document => document_to_json_at(doc, id),
        NodeKind::Block {
            tag,
            args,
            is_begin_variant,
        } => {
            let mut m = Map::new();
            m.insert("type".into(), json!("block"));
            m.insert("tag".into(), json!(tag));
            if let Some(a) = args {
                m.insert("args".into(), json!(a));
            }
            m.insert("isBeginVariant".into(), json!(is_begin_variant));
            m.insert(
                "children".into(),
                Value::Array(
                    doc.node(id)
                        .children
                        .iter()
                        .map(|&c| node_to_json(doc, c))
                        .collect(),
                ),
            );
            Value::Object(m)
        }
        NodeKind::Property { key, value } => {
            let mut m = Map::new();
            m.insert("type".into(), json!("property"));
            m.insert("key".into(), json!(key));
            if let Some(v) = value {
                m.insert("value".into(), json!(v));
            }
            Value::Object(m)
        }
        NodeKind::Text { text } => json!({ "type": "text", "text": text }),
    }
}

fn document_to_json_at(doc: &Document, id: NodeId) -> Value {
    json!({
        "type": "document",
        "children": doc.node(id).children.iter().map(|&c| node_to_json(doc, c)).collect::<Vec<_>>(),
    })
}

pub(crate) fn node_from_json(doc: &mut Document, value: &Value) -> Option<NodeId> {
    match value.get("type")?.as_str()? {
        "document" => {
            let id = doc.alloc(NodeKind::Document);
            for child in value.get("children")?.as_array()? {
                let c = node_from_json(doc, child)?;
                doc.push_child(id, c);
            }
            Some(id)
        }
        "block" => {
            let tag = value.get("tag")?.as_str()?.to_string();
            let args = value
                .get("args")
                .and_then(|v| v.as_str())
                .map(str::to_string);
            let is_begin_variant = value.get("isBeginVariant")?.as_bool()?;
            let id = doc.alloc(NodeKind::Block {
                tag,
                args,
                is_begin_variant,
            });
            if let Some(children) = value.get("children").and_then(|v| v.as_array()) {
                for child in children {
                    let c = node_from_json(doc, child)?;
                    doc.push_child(id, c);
                }
            }
            Some(id)
        }
        "property" => {
            let key = value.get("key")?.as_str()?.to_string();
            let val = value
                .get("value")
                .and_then(|v| v.as_str())
                .map(str::to_string);
            Some(doc.alloc(NodeKind::Property { key, value: val }))
        }
        "text" => {
            let text = value.get("text")?.as_str()?.to_string();
            Some(doc.alloc(NodeKind::Text { text }))
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hash_text_sha256_abc() {
        assert_eq!(
            hash_text("abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }

    #[test]
    fn raster_pruning_caps_pngs_and_preserves_other_files() {
        struct Reset;
        impl Drop for Reset {
            fn drop(&mut self) {
                TEST_MAX_CACHE_ENTRIES.with(|slot| slot.set(None));
            }
        }
        let _reset = Reset;
        TEST_MAX_CACHE_ENTRIES.with(|slot| slot.set(Some(2)));
        let raster = std::env::temp_dir().join(format!(
            "lq_raster_prune_{}_{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(SystemTime::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir(&raster).unwrap();
        for name in ["one.png", "two.png", "three.png", "pending.png.tmp"] {
            fs::write(raster.join(name), []).unwrap();
        }

        prune_raster_dir(&raster);

        let pngs = fs::read_dir(&raster)
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .filter(|path| path.extension().is_some_and(|ext| ext == "png"))
            .count();
        assert_eq!(pngs, 2);
        assert!(raster.join("pending.png.tmp").is_file());
        fs::remove_dir_all(raster).unwrap();
    }
}
