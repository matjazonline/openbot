//! Embedded Building view scripts, vendored three.js modules, and Polyfork `.glb` models
//! (`plan/building-3d/02A`).
//!
//! Loaded on the Building view only: Map and Directory never request any route here. Every asset
//! is served with immutable cache headers; first-party modules (`scene-kit.js`, `building-view.js`)
//! are fingerprinted by content hash so rebuilds invalidate cached copies.
use std::sync::LazyLock;

use axum::{
    Router,
    extract::Path,
    http::{
        StatusCode,
        header::{CACHE_CONTROL, CONTENT_TYPE},
    },
    response::IntoResponse,
    routing::get,
};

use super::assets::{IMMUTABLE_CACHE, fingerprint};

const JS_TYPE: &str = "text/javascript; charset=utf-8";
const GLB_TYPE: &str = "model/gltf-binary";

/// Bounds from `plan/building-3d/02-scene-and-navigation.md` ("Bounds").
pub const MODEL_FILE_LIMIT: usize = 64;
pub const MODEL_BYTES_LIMIT: usize = 16 * 1024 * 1024;

const THREE_JS: &[u8] = include_bytes!("../../../../assets/building/three-0.170.0.module.min.js");
const GLTF_LOADER_JS: &[u8] = include_bytes!("../../../../assets/building/GLTFLoader-0.170.0.js");
const BUFFER_GEOM_UTILS_JS: &[u8] =
    include_bytes!("../../../../assets/building/BufferGeometryUtils-0.170.0.js");
const SKELETON_UTILS_JS: &[u8] =
    include_bytes!("../../../../assets/building/SkeletonUtils-0.170.0.js");
const LAYOUT_JS: &[u8] = include_bytes!("../../../../assets/building/layout.js");
const SCENE_KIT_JS: &[u8] = include_bytes!("../../../../assets/building/scene-kit.js");
const BUILDING_VIEW_JS: &[u8] = include_bytes!("../../../../assets/building/building-view.js");

/// Exact model set served from `/assets/building/models/{file}` (CC BY 4.0, polyfork.dev).
pub const BUILDING_MODELS: &[(&str, &[u8])] = &[
    (
        "acoustic-planter-divider-3e9130.glb",
        include_bytes!("../../../../assets/building/models/acoustic-planter-divider-3e9130.glb"),
    ),
    (
        "alcove-bookcase-83894d.glb",
        include_bytes!("../../../../assets/building/models/alcove-bookcase-83894d.glb"),
    ),
    (
        "arc-floor-lamp-fa0b5f.glb",
        include_bytes!("../../../../assets/building/models/arc-floor-lamp-fa0b5f.glb"),
    ),
    (
        "cardboard-delivery-box-59cc68.glb",
        include_bytes!("../../../../assets/building/models/cardboard-delivery-box-59cc68.glb"),
    ),
    (
        "clean-room-technician-da290a.glb",
        include_bytes!("../../../../assets/building/models/clean-room-technician-da290a.glb"),
    ),
    (
        "coffee-table-acc698.glb",
        include_bytes!("../../../../assets/building/models/coffee-table-acc698.glb"),
    ),
    (
        "construction-worker-c1ad8c.glb",
        include_bytes!("../../../../assets/building/models/construction-worker-c1ad8c.glb"),
    ),
    (
        "delivery-courier-327e30.glb",
        include_bytes!("../../../../assets/building/models/delivery-courier-327e30.glb"),
    ),
    (
        "desk-keyboard-6cd4d9.glb",
        include_bytes!("../../../../assets/building/models/desk-keyboard-6cd4d9.glb"),
    ),
    (
        "desk-monitor-32cfce.glb",
        include_bytes!("../../../../assets/building/models/desk-monitor-32cfce.glb"),
    ),
    (
        "filing-cabinet-f8a251.glb",
        include_bytes!("../../../../assets/building/models/filing-cabinet-f8a251.glb"),
    ),
    (
        "flipchart-easel-6d1844.glb",
        include_bytes!("../../../../assets/building/models/flipchart-easel-6d1844.glb"),
    ),
    (
        "floor-houseplant-8fad17.glb",
        include_bytes!("../../../../assets/building/models/floor-houseplant-8fad17.glb"),
    ),
    (
        "framed-wall-art-d2c8a2.glb",
        include_bytes!("../../../../assets/building/models/framed-wall-art-d2c8a2.glb"),
    ),
    (
        "lift-landing-door-0e2c02.glb",
        include_bytes!("../../../../assets/building/models/lift-landing-door-0e2c02.glb"),
    ),
    (
        "medium-rock-e08405.glb",
        include_bytes!("../../../../assets/building/models/medium-rock-e08405.glb"),
    ),
    (
        "oak-tree-50ee7c.glb",
        include_bytes!("../../../../assets/building/models/oak-tree-50ee7c.glb"),
    ),
    (
        "office-desk-021eb3.glb",
        include_bytes!("../../../../assets/building/models/office-desk-021eb3.glb"),
    ),
    (
        "office-directory-totem-619d45.glb",
        include_bytes!("../../../../assets/building/models/office-directory-totem-619d45.glb"),
    ),
    (
        "office-mug-8afee0.glb",
        include_bytes!("../../../../assets/building/models/office-mug-8afee0.glb"),
    ),
    (
        "paper-stack-713359.glb",
        include_bytes!("../../../../assets/building/models/paper-stack-713359.glb"),
    ),
    (
        "potted-shrub-43bd21.glb",
        include_bytes!("../../../../assets/building/models/potted-shrub-43bd21.glb"),
    ),
    (
        "seated-office-worker-854671.glb",
        include_bytes!("../../../../assets/building/models/seated-office-worker-854671.glb"),
    ),
    (
        "service-robot-93f82e.glb",
        include_bytes!("../../../../assets/building/models/service-robot-93f82e.glb"),
    ),
    (
        "small-server-rack-8ae0a4.glb",
        include_bytes!("../../../../assets/building/models/small-server-rack-8ae0a4.glb"),
    ),
    (
        "sofa-9c0e7e.glb",
        include_bytes!("../../../../assets/building/models/sofa-9c0e7e.glb"),
    ),
    (
        "standing-worker-on-a-8a0f9a.glb",
        include_bytes!("../../../../assets/building/models/standing-worker-on-a-8a0f9a.glb"),
    ),
    (
        "task-chair-ccd944.glb",
        include_bytes!("../../../../assets/building/models/task-chair-ccd944.glb"),
    ),
    (
        "tea-point-counter-module-1ad43e.glb",
        include_bytes!("../../../../assets/building/models/tea-point-counter-module-1ad43e.glb"),
    ),
    (
        "towering-cloud-2e00f1.glb",
        include_bytes!("../../../../assets/building/models/towering-cloud-2e00f1.glb"),
    ),
    (
        "visitor-with-badge-1005a3.glb",
        include_bytes!("../../../../assets/building/models/visitor-with-badge-1005a3.glb"),
    ),
    (
        "whiteboard-ea98f7.glb",
        include_bytes!("../../../../assets/building/models/whiteboard-ea98f7.glb"),
    ),
];

static BUILDING_VIEW_JS_URL: LazyLock<String> = LazyLock::new(|| {
    format!(
        "/assets/building/building-view.js?v={}",
        fingerprint(&[BUILDING_VIEW_JS, SCENE_KIT_JS, LAYOUT_JS])
    )
});

/// Fingerprinted URL for the Building view's ES module entry point.
pub fn building_view_js_url() -> &'static str {
    &BUILDING_VIEW_JS_URL
}

pub fn router<S: Clone + Send + Sync + 'static>() -> Router<S> {
    Router::new()
        .route(
            "/assets/building/three-0.170.0.module.min.js",
            get(|| serve(JS_TYPE, THREE_JS)),
        )
        .route(
            "/assets/building/GLTFLoader-0.170.0.js",
            get(|| serve(JS_TYPE, GLTF_LOADER_JS)),
        )
        .route(
            "/assets/building/BufferGeometryUtils-0.170.0.js",
            get(|| serve(JS_TYPE, BUFFER_GEOM_UTILS_JS)),
        )
        .route(
            "/assets/building/SkeletonUtils-0.170.0.js",
            get(|| serve(JS_TYPE, SKELETON_UTILS_JS)),
        )
        .route(
            "/assets/building/layout.js",
            get(|| serve(JS_TYPE, LAYOUT_JS)),
        )
        .route(
            "/assets/building/scene-kit.js",
            get(|| serve(JS_TYPE, SCENE_KIT_JS)),
        )
        .route(
            "/assets/building/building-view.js",
            get(|| serve(JS_TYPE, BUILDING_VIEW_JS)),
        )
        .route("/assets/building/models/{file}", get(model_asset))
}

async fn serve(content_type: &'static str, bytes: &'static [u8]) -> impl IntoResponse {
    (
        [
            (CONTENT_TYPE, content_type),
            (CACHE_CONTROL, IMMUTABLE_CACHE),
        ],
        bytes,
    )
}

async fn model_asset(Path(file): Path<String>) -> impl IntoResponse {
    if let Some((_, bytes)) = BUILDING_MODELS.iter().find(|(name, _)| *name == file) {
        return (
            StatusCode::OK,
            [(CONTENT_TYPE, GLB_TYPE), (CACHE_CONTROL, IMMUTABLE_CACHE)],
            *bytes,
        )
            .into_response();
    }
    StatusCode::NOT_FOUND.into_response()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;
    use std::path::Path;

    /// `plan/building-3d/02A.3` + Bounds: the scene kit's model list, embedded routes, and files on
    /// disk must agree 1-to-1 and stay within `MODEL_FILE_LIMIT` (64) and `MODEL_BYTES_LIMIT` (16 MiB).
    #[test]
    fn building_model_inventory_matches_scene_kit_and_limits() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let kit = std::fs::read_to_string(root.join("assets/building/scene-kit.js"))
            .expect("scene-kit.js exists");
        let block = kit
            .split("export const SCENE_MODELS = Object.freeze({")
            .nth(1)
            .expect("SCENE_MODELS block")
            .split("});")
            .next()
            .expect("closing SCENE_MODELS");
        let mut kit_models = BTreeSet::new();
        for piece in block.split('\'') {
            if piece.ends_with(".glb") {
                assert!(
                    kit_models.insert(piece.to_string()),
                    "duplicate model entry in SCENE_MODELS: {piece}"
                );
            }
        }
        assert!(!kit_models.is_empty(), "SCENE_MODELS must list models");

        let embedded: BTreeSet<String> = BUILDING_MODELS
            .iter()
            .map(|(name, _)| (*name).to_string())
            .collect();
        assert_eq!(
            kit_models, embedded,
            "SCENE_MODELS and BUILDING_MODELS must match 1-to-1"
        );

        let models_dir = root.join("assets/building/models");
        let mut disk_models = BTreeSet::new();
        let mut total_bytes: usize = 0;
        for entry in std::fs::read_dir(&models_dir).expect("assets/building/models readable") {
            let path = entry.expect("entry").path();
            if path.is_file() {
                let name = path.file_name().unwrap().to_string_lossy().to_string();
                let len = std::fs::metadata(&path).unwrap().len() as usize;
                assert!(len > 0, "empty model file: {name}");
                total_bytes += len;
                disk_models.insert(name);
            }
        }
        assert_eq!(
            kit_models, disk_models,
            "disk files in assets/building/models/ must match SCENE_MODELS with no missing or unlisted files"
        );
        assert!(
            disk_models.len() <= MODEL_FILE_LIMIT,
            "model count {} exceeds MODEL_FILE_LIMIT {}",
            disk_models.len(),
            MODEL_FILE_LIMIT
        );
        assert!(
            total_bytes <= MODEL_BYTES_LIMIT,
            "model bytes {} exceeds MODEL_BYTES_LIMIT {}",
            total_bytes,
            MODEL_BYTES_LIMIT
        );
    }

    #[test]
    fn building_view_module_url_is_fingerprinted() {
        let (path, version) = building_view_js_url()
            .split_once("?v=")
            .expect("fingerprinted building-view.js url");
        assert_eq!(path, "/assets/building/building-view.js");
        assert_eq!(version.len(), 16);
        assert_ne!(
            fingerprint(&[BUILDING_VIEW_JS, SCENE_KIT_JS, LAYOUT_JS]),
            fingerprint(&[BUILDING_VIEW_JS, b"changed-scene-kit", LAYOUT_JS]),
            "fingerprint must track scene-kit.js bytes"
        );
        assert_ne!(
            fingerprint(&[BUILDING_VIEW_JS, SCENE_KIT_JS, LAYOUT_JS]),
            fingerprint(&[BUILDING_VIEW_JS, SCENE_KIT_JS, b"changed-layout"]),
            "fingerprint must track layout.js bytes"
        );
        let view_src = std::str::from_utf8(BUILDING_VIEW_JS).expect("utf-8 building-view.js");
        let kit_src = std::str::from_utf8(SCENE_KIT_JS).expect("utf-8 scene-kit.js");
        assert!(
            !view_src.contains("from './scene-kit.js'"),
            "building-view.js must not statically import unversioned './scene-kit.js'"
        );
        assert!(
            !view_src.contains("from './layout.js'"),
            "building-view.js must not statically import unversioned './layout.js'"
        );
        assert!(
            !kit_src.contains("from './layout.js'"),
            "scene-kit.js must not statically import unversioned './layout.js'"
        );
        assert!(
            view_src.contains("./scene-kit.js${new URL(import.meta.url).search}"),
            "building-view.js must forward its fingerprint query string when importing scene-kit.js"
        );
        assert!(
            view_src.contains("./layout.js${new URL(import.meta.url).search}"),
            "building-view.js must forward its fingerprint query string when importing layout.js"
        );
        assert!(
            kit_src.contains("./layout.js${new URL(import.meta.url).search}"),
            "scene-kit.js must forward its fingerprint query string when importing layout.js"
        );
    }
}
