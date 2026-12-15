//! Uploading an avatar asset bundle (`.vrca`) to VRChat's file API.
//!
//! The flow, confirmed by reading the VRChat SDK's own source (`com.vrchat.base` 3.10.7,
//! `VRCApi.cs` and `ApiFileHelper.cs`):
//!
//! 1. `POST /file` `{ name, mimeType, extension }` → a file object with an `id` (only when
//!    creating a new file; an existing avatar already has one, parsed from its `assetUrl`).
//! 2. `POST /file/{fileId}` `{ fileMd5, fileSizeInBytes, signatureMd5, signatureSizeInBytes }`
//!    → a new version (`signature*` required; `file*` present for a full upload).
//! 3. For `fileType` = `file`, then again for `signature`:
//!    - `PUT /file/{fileId}/{versionId}/{fileType}/start` → `{ url }`, a presigned S3 URL.
//!    - `PUT <url>` with the bytes. The SDK sets `Content-Type` to the file's mime and
//!      `Content-MD5` to the raw MD5 bytes (serialized base64), and reads the `ETag` from the
//!      response.
//!    - `PUT /file/{fileId}/{versionId}/{fileType}/finish`. A single-part (simple) upload sends
//!      no body; a multipart upload sends `{ etags: [...] }` (plus deprecated `maxParts` /
//!      `nextPartNumber` = `"0"`). The SDK chooses simple vs multipart by size, so a small part
//!      (the signature, usually) finishes with no etags and a large one (the bundle) with them.
//! 4. Create or update the avatar record so its `assetUrl` points at the new file version. (Out
//!    of scope here; the caller owns the avatar record.)
//!
//! [`plan`] computes all the metadata (MD5s, sizes, the rsync signature) and lays out the request
//! sequence **without sending anything**, so it can be inspected and tested. The live executor is
//! behind the crate's `upload` feature and is never called by default — it touches the user's
//! real account and has not been run end to end.

use crate::digest::{base64, md5};
use crate::signature::{self, Signature};

/// `mimeType` for an avatar asset bundle in `POST /file` (`GetMimeTypeFromExtension(".vrca")` in
/// the SDK).
pub const AVATAR_MIME: &str = "application/x-avatar";
/// The bundle file extension.
pub const VRCA_EXTENSION: &str = ".vrca";
/// `Content-Type` for the signature part (`.sig` in the SDK's mime map).
pub const SIGNATURE_MIME: &str = "application/x-rsync-signature";

/// What to upload against.
pub struct UploadTarget {
    /// The existing file id (`file_…`) to add a version to, or `None` to create a new file.
    pub file_id: Option<String>,
    /// The file record's `name`.
    pub file_name: String,
}

/// One planned HTTP request in the upload sequence.
#[derive(Debug, Clone, PartialEq)]
pub struct PlannedRequest {
    pub method: &'static str,
    /// A VRChat API path (relative to the base) or a placeholder for the presigned S3 PUT.
    pub url: String,
    /// The JSON body, if any.
    pub body: Option<serde_json::Value>,
    /// What the step does / any header requirement.
    pub note: String,
}

/// The computed metadata and the request sequence for an upload, sent by nothing.
pub struct UploadPlan {
    pub file_md5_base64: String,
    pub file_size: usize,
    pub signature: Signature,
    pub signature_md5_base64: String,
    pub signature_size: usize,
    pub steps: Vec<PlannedRequest>,
}

/// Computes the full upload plan for `bundle` without contacting VRChat.
pub fn plan(bundle: &[u8], target: &UploadTarget) -> UploadPlan {
    let file_md5_base64 = base64(&md5(bundle));
    let file_size = bundle.len();
    let signature = signature::vrchat_signature(bundle);
    let signature_md5_base64 = base64(&md5(&signature.bytes));
    let signature_size = signature.size();

    let mut steps = Vec::new();
    // `{fileId}` is a placeholder until step 1 (or the caller's existing file) resolves it.
    let file_id = target.file_id.clone().unwrap_or_else(|| "{fileId}".into());

    if target.file_id.is_none() {
        steps.push(PlannedRequest {
            method: "POST",
            url: "/file".into(),
            body: Some(serde_json::json!({
                "name": target.file_name,
                "mimeType": AVATAR_MIME,
                "extension": VRCA_EXTENSION,
            })),
            note: "create the file record; response gives the file id".into(),
        });
    }

    steps.push(PlannedRequest {
        method: "POST",
        url: format!("/file/{file_id}"),
        body: Some(serde_json::json!({
            "fileMd5": file_md5_base64,
            "fileSizeInBytes": file_size,
            "signatureMd5": signature_md5_base64,
            "signatureSizeInBytes": signature_size,
        })),
        note: "create a new version; response gives the version number".into(),
    });

    // The bundle is large (multipart: finish carries ETags); the signature is small (simple:
    // finish has no body). The SDK actually decides by size, but this is the usual split.
    for (kind, mime, multipart) in [
        ("file", AVATAR_MIME, true),
        ("signature", SIGNATURE_MIME, false),
    ] {
        steps.push(PlannedRequest {
            method: "PUT",
            url: format!("/file/{file_id}/{{versionId}}/{kind}/start"),
            body: None,
            note: "begin the upload; response gives a presigned S3 url".into(),
        });
        steps.push(PlannedRequest {
            method: "PUT",
            url: "<presigned S3 url from start>".into(),
            body: None,
            note: format!(
                "PUT the {kind} bytes to S3; Content-Type: {mime}, \
                 Content-MD5: base64(md5 of the bytes); response ETag feeds finish"
            ),
        });
        steps.push(PlannedRequest {
            method: "PUT",
            url: format!("/file/{file_id}/{{versionId}}/{kind}/finish"),
            body: if multipart {
                Some(serde_json::json!({ "etags": ["<etag>"] }))
            } else {
                None
            },
            note: "complete the upload".into(),
        });
    }

    UploadPlan {
        file_md5_base64,
        file_size,
        signature,
        signature_md5_base64,
        signature_size,
        steps,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn target() -> UploadTarget {
        UploadTarget {
            file_id: None,
            file_name: "Avatar - Test - Asset bundle".into(),
        }
    }

    #[test]
    fn metadata_matches_independent_digests() {
        let bundle = b"a fake .vrca for planning".repeat(100);
        let p = plan(&bundle, &target());
        assert_eq!(p.file_size, bundle.len());
        assert_eq!(p.file_md5_base64, base64(&md5(&bundle)));
        assert_eq!(p.signature_size, p.signature.bytes.len());
        assert_eq!(p.signature_md5_base64, base64(&md5(&p.signature.bytes)));
        // The signature carries the BLAKE2 header, as the VRChat SDK writes.
        assert_eq!(
            &p.signature.bytes[0..4],
            &signature::BLAKE2_MAGIC.to_be_bytes()
        );
    }

    #[test]
    fn new_file_plan_has_create_then_version_then_two_uploads() {
        let p = plan(b"bundle", &target());
        // POST /file, POST /file/{id}, then start/put/finish x2.
        assert_eq!(p.steps.len(), 1 + 1 + 3 * 2);
        assert_eq!(p.steps[0].method, "POST");
        assert_eq!(p.steps[0].url, "/file");
        assert_eq!(p.steps[1].url, "/file/{fileId}");
        assert!(p.steps[2].url.ends_with("/file/start"));
        assert!(p.steps[5].url.ends_with("/signature/start"));
    }

    #[test]
    fn existing_file_skips_the_create_step() {
        let t = UploadTarget {
            file_id: Some("file_abc".into()),
            file_name: "x".into(),
        };
        let p = plan(b"bundle", &t);
        assert_eq!(p.steps.len(), 1 + 3 * 2);
        assert_eq!(p.steps[0].url, "/file/file_abc");
        assert!(p.steps[1].url.starts_with("/file/file_abc/"));
    }

    #[test]
    fn version_body_has_required_signature_fields() {
        let p = plan(b"bundle", &target());
        let version = p.steps.iter().find(|s| s.url == "/file/{fileId}").unwrap();
        let body = version.body.as_ref().unwrap();
        assert!(body.get("signatureMd5").is_some());
        assert!(body.get("signatureSizeInBytes").is_some());
        assert_eq!(body["fileSizeInBytes"], serde_json::json!(b"bundle".len()));
    }

    #[test]
    fn simple_signature_finish_has_no_body_multipart_file_finish_has_etags() {
        let p = plan(b"bundle", &target());
        let sig_finish = p
            .steps
            .iter()
            .find(|s| s.url.ends_with("/signature/finish"))
            .unwrap();
        assert!(sig_finish.body.is_none());
        let file_finish = p
            .steps
            .iter()
            .find(|s| s.url.ends_with("/file/finish"))
            .unwrap();
        assert!(file_finish.body.as_ref().unwrap().get("etags").is_some());
    }
}
