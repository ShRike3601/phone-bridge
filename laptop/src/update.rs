//! App updates from the laptop: `phone-bridge publish-app <apk>` keeps a copy of the newest phone app
//! in the state folder; the phone asks `GET /app/version` and, when its own app differs, downloads
//! `GET /app.apk` and lets Android install it (the user confirms). The SHA-256 of the APK is its
//! version, so no version numbers have to be kept in step. Android itself refuses an APK signed by
//! another key, so a swapped file can't replace the app.

use axum::{
    extract::Request,
    http::StatusCode,
    response::{IntoResponse, Response},
    Json,
};
use base64::Engine;
use sha2::{Digest, Sha256};
use tower::ServiceExt;

fn apk() -> std::path::PathBuf {
    crate::state_dir().join("app.apk")
}

/// Base64url SHA-256 of an APK (same encoding as the certificate fingerprint).
pub fn digest(bytes: &[u8]) -> String {
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(Sha256::digest(bytes))
}

/// CLI: copies a built APK in as the version phones should run.
pub fn publish(path: &str) -> Result<String, String> {
    let b = std::fs::read(path).map_err(|e| format!("{path}: {e}"))?;
    if !b.starts_with(b"PK\x03\x04") {
        return Err(format!("{path} is not an APK"));
    }
    let tmp = apk().with_extension("tmp");
    std::fs::write(&tmp, &b).and_then(|_| std::fs::rename(&tmp, apk())).map_err(|e| e.to_string())?;
    std::fs::write(apk().with_extension("sha256"), digest(&b)).map_err(|e| e.to_string())?;
    Ok(format!("Published ({} MB). Phones offer the update the next time they connect.", b.len() / 1_000_000))
}

/// `{"sha256", "size"}` of the published app; 404 when none was published.
pub async fn version() -> Result<Json<serde_json::Value>, StatusCode> {
    let sha = std::fs::read_to_string(apk().with_extension("sha256")).map_err(|_| StatusCode::NOT_FOUND)?;
    let size = std::fs::metadata(apk()).map_err(|_| StatusCode::NOT_FOUND)?.len();
    Ok(Json(serde_json::json!({ "sha256": sha.trim(), "size": size })))
}

pub async fn download(req: Request) -> Result<Response, StatusCode> {
    if !apk().is_file() {
        return Err(StatusCode::NOT_FOUND);
    }
    let res = tower_http::services::ServeFile::new_with_mime(apk(), &"application/vnd.android.package-archive".parse().unwrap())
        .oneshot(req)
        .await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    Ok(res.map(axum::body::Body::new).into_response())
}

#[cfg(test)]
#[test]
fn digest_is_base64url_sha256() {
    assert_eq!(digest(b""), "47DEQpj8HBSa-_TImW-5JCeuQeRkm5NMpJWZG3hSuFU");
}
