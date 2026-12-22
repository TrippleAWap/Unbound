//! Uploading an avatar: the VRChat SDK's own sequence (`com.vrchat.base` 3.10.7,
//! `VRCApi.CreateAvatarRecord` / `CreateNewAvatar` / `UpdateAvatarBundle` /
//! `UpdateAvatarImage` / `UploadFile` / `UploadSimple` / `UploadMultipart`), ported step for
//! step over a [`Transport`] so the whole flow runs against a fake server in tests. The live
//! transport is [`crate::Session`] (behind the `upload` feature). See
//! `docs/upload-protocol.md`.
//!
//! A new avatar is two calls: [`Uploader::reserve_avatar`] gets its id (the bundle's
//! PipelineManager `blueprintId` must be that id, so the bundle is built after), then
//! [`Uploader::create_new_avatar`] uploads the bundle and the thumbnail and fills in the record.
//! An existing avatar takes [`Uploader::update_avatar_bundle`] (and optionally
//! [`Uploader::update_avatar_image`]).

use serde_json::{Value, json};

use crate::digest::{base64, md5};
use crate::signature;

/// `Tools.Platform` for PC.
pub const PLATFORM: &str = "standalonewindows";
/// The Unity version bundles are built for (`Tools.UnityVersion`).
pub const UNITY_VERSION: &str = "2022.3.22f1";
/// `ApiAvatar.VERSION.ApiVersion`.
pub const API_VERSION: u32 = 1;
/// `API.GetServerEnvironmentForApiUrl()` for the release API.
pub const SERVER_ENVIRONMENT: &str = "Release";
/// `MULTIPART_PART_SIZE`.
pub const PART_SIZE: usize = 100 * 1024 * 1024;

/// What the uploader needs from the network.
pub trait Transport {
    /// A VRChat API request (`path` relative to [`crate::API`], e.g. `/file`), with a JSON
    /// body when given. A 2xx response's JSON (`Null` when empty); otherwise an error message.
    fn api(&mut self, method: &str, path: &str, body: Option<&Value>) -> Result<Value, String>;
    /// `PUT`s bytes to a presigned (S3) URL, with no VRChat cookies; returns the `ETag`.
    fn put_presigned(
        &mut self,
        url: &str,
        body: &[u8],
        content_type: Option<&str>,
        content_md5: Option<&str>,
    ) -> Result<Option<String>, String>;
    /// Waits, as the SDK does between steps (the API processes versions asynchronously).
    fn sleep(&mut self, ms: u64);
}

/// The record fields of an avatar.
#[derive(Debug, Clone)]
pub struct AvatarInfo {
    pub name: String,
    pub description: String,
    pub tags: Vec<String>,
    /// `private` or `public`.
    pub release_status: String,
}

/// `mimeType` by extension (`VRCTools.GetMimeTypeFromExtension`).
pub fn mime_type(extension: &str) -> &'static str {
    match extension {
        ".vrcw" => "application/x-world",
        ".vrca" => "application/x-avatar",
        ".vrcp" => "application/x-prop",
        ".dll" => "application/x-msdownload",
        ".unitypackage" | ".gz" => "application/gzip",
        ".jpg" => "image/jpg",
        ".png" => "image/png",
        ".sig" => "application/x-rsync-signature",
        ".delta" => "application/x-rsync-delta",
        _ => "application/octet-stream",
    }
}

/// The file record's `name`, as the SDK spells it (`kind` is `Asset bundle` or `Image`).
pub fn friendly_name(avatar: &str, kind: &str) -> String {
    format!(
        "Avatar - {avatar} - {kind} - {UNITY_VERSION}_{API_VERSION}_{PLATFORM}_{SERVER_ENVIRONMENT}"
    )
}

/// The `file_…` id in a file API URL (`…/file/{fileId}/{version}/file`), as
/// `ApiFile.ParseFileIdFromFileAPIUrl`.
pub fn parse_file_id(url: &str) -> Option<String> {
    let mut parts = url.split('/');
    parts.find(|p| *p == "file")?;
    parts
        .next()
        .filter(|id| id.starts_with("file_"))
        .map(str::to_string)
}

/// Runs uploads over a transport, reporting progress as (status, 0..1).
pub struct Uploader<'a, T: Transport> {
    t: &'a mut T,
    progress: &'a mut dyn FnMut(&str, f32),
    /// Where the current step's 0..1 lands in the whole: (start, span).
    range: (f32, f32),
    /// [`PART_SIZE`]; smaller in tests.
    pub part_size: usize,
}

/// A file record (`VRCFile`) as JSON, with the SDK's helpers.
struct FileRecord(Value);

impl FileRecord {
    fn id(&self) -> Result<String, String> {
        self.0
            .get("id")
            .and_then(Value::as_str)
            .filter(|s| !s.trim().is_empty())
            .map(str::to_string)
            .ok_or_else(|| "the file record has no id".to_string())
    }

    fn versions(&self) -> &[Value] {
        self.0
            .get("versions")
            .and_then(Value::as_array)
            .map_or(&[], Vec::as_slice)
    }

    /// `GetLatestVersion`: the last index (versions are numbered by position).
    fn latest(&self) -> i64 {
        self.versions().len() as i64 - 1
    }

    fn version(&self) -> &Value {
        let v = self.versions();
        v.last().unwrap_or(&Value::Null)
    }

    fn part(&self, kind: &str) -> &Value {
        self.version().get(kind).unwrap_or(&Value::Null)
    }

    fn status(v: &Value) -> &str {
        v.get("status").and_then(Value::as_str).unwrap_or("")
    }

    /// `HasExistingOrPendingVersion`.
    fn has_version(&self) -> bool {
        let mut latest = self.latest();
        if latest > 0 {
            latest -= self
                .versions()
                .iter()
                .filter(|v| v.is_null() || v.get("deleted").and_then(Value::as_bool) == Some(true))
                .count() as i64;
        }
        latest > 0
    }

    fn latest_is(&self, status: &str) -> bool {
        self.has_version()
            && (Self::status(self.version()) == status
                || Self::status(self.part("file")) == status
                || Self::status(self.part("signature")) == status)
    }

    /// `HasQueuedOperation`.
    fn has_queued_operation(&self) -> bool {
        !self.latest_is("waiting") && self.latest_is("queued")
    }
}

impl<'a, T: Transport> Uploader<'a, T> {
    pub fn new(t: &'a mut T, progress: &'a mut dyn FnMut(&str, f32)) -> Self {
        Uploader {
            t,
            progress,
            range: (0.0, 1.0),
            part_size: PART_SIZE,
        }
    }

    /// `POST /avatars` (`CreateAvatarRecord`): reserves an avatar id pending its first upload.
    /// Build the bundle with this id as its `blueprintId`, then call
    /// [`Uploader::create_new_avatar`].
    pub fn reserve_avatar(&mut self, info: &AvatarInfo) -> Result<String, String> {
        let body = json!({
            "name": info.name,
            "description": info.description,
            "tags": info.tags,
            "releaseStatus": info.release_status,
            "platform": PLATFORM,
            "unityVersion": UNITY_VERSION,
            "assetVersion": 1,
        });
        let created = self.t.api("POST", "/avatars", Some(&body))?;
        created
            .get("id")
            .and_then(Value::as_str)
            .map(str::to_string)
            .ok_or_else(|| "the new avatar record has no id".into())
    }

    /// `CreateNewAvatar`: the first upload of a reserved avatar. `image` is a PNG thumbnail.
    pub fn create_new_avatar(
        &mut self,
        id: &str,
        info: &AvatarInfo,
        bundle: &[u8],
        image: &[u8],
    ) -> Result<Value, String> {
        let remote = self.t.api("GET", &format!("/avatars/{id}"), None)?;
        if remote.get("pendingUpload").and_then(Value::as_bool) != Some(true) {
            return Err(
                "avatar creation is only allowed for a reserved avatar id pending its first upload"
                    .into(),
            );
        }
        let bundle_url = self.scaled(0.0, 0.5, |u| {
            u.upload_file(
                bundle,
                ".vrca",
                None,
                &friendly_name(&info.name, "Asset bundle"),
            )
        })?;
        let image_url = self.scaled(0.5, 0.5, |u| {
            u.upload_file(image, ".png", None, &friendly_name(&info.name, "Image"))
        })?;
        let body = json!({
            "name": info.name,
            "description": info.description,
            "assetUrl": bundle_url,
            "imageUrl": image_url,
            "tags": info.tags,
            "releaseStatus": info.release_status,
            "platform": PLATFORM,
            "unityVersion": UNITY_VERSION,
            "assetVersion": 1,
        });
        let id = remote.get("id").and_then(Value::as_str).unwrap_or(id);
        self.t.api("PUT", &format!("/avatars/{id}"), Some(&body))
    }

    /// `UpdateAvatarBundle`: a new build of an existing avatar.
    pub fn update_avatar_bundle(
        &mut self,
        id: &str,
        name: &str,
        bundle: &[u8],
    ) -> Result<Value, String> {
        let avatar = self.t.api("GET", &format!("/avatars/{id}"), None)?;
        let file_id = latest_asset_url(&avatar).and_then(|u| parse_file_id(&u));
        let url = self.upload_file(
            bundle,
            ".vrca",
            file_id.as_deref(),
            &friendly_name(name, "Asset bundle"),
        )?;
        let body = json!({
            "assetUrl": url,
            "platform": PLATFORM,
            "unityVersion": UNITY_VERSION,
            "assetVersion": 1,
        });
        self.t.api("PUT", &format!("/avatars/{id}"), Some(&body))?;
        self.t.api("GET", &format!("/avatars/{id}"), None)
    }

    /// `UpdateAvatarImage`: a new thumbnail (PNG) for an existing avatar.
    pub fn update_avatar_image(
        &mut self,
        id: &str,
        name: &str,
        image: &[u8],
    ) -> Result<Value, String> {
        let avatar = self.t.api("GET", &format!("/avatars/{id}"), None)?;
        let file_id = avatar
            .get("imageUrl")
            .and_then(Value::as_str)
            .and_then(parse_file_id);
        let url = self.upload_file(
            image,
            ".png",
            file_id.as_deref(),
            &friendly_name(name, "Image"),
        )?;
        self.t.api(
            "PUT",
            &format!("/avatars/{id}"),
            Some(&json!({ "imageUrl": url })),
        )
    }

    /// Runs `f` with its progress mapped into `start .. start + span` of the current step.
    fn scaled<R>(&mut self, start: f32, span: f32, f: impl FnOnce(&mut Self) -> R) -> R {
        let saved = self.range;
        self.range = (saved.0 + start * saved.1, span * saved.1);
        let r = f(self);
        self.range = saved;
        r
    }

    fn report(&mut self, status: &str, p: f32) {
        let (start, span) = self.range;
        (self.progress)(status, start + p * span);
    }

    fn get_file(&mut self, id: &str) -> Result<FileRecord, String> {
        Ok(FileRecord(self.t.api(
            "GET",
            &format!("/file/{id}"),
            None,
        )?))
    }

    /// Deletes the latest version of a file and reloads it.
    fn drop_latest(&mut self, f: &FileRecord) -> Result<FileRecord, String> {
        let id = f.id()?;
        self.t
            .api("DELETE", &format!("/file/{id}/{}", f.latest()), None)?;
        self.t.sleep(1000);
        self.get_file(&id)
    }

    /// `UploadFile`: adds a version holding `bytes` (and its rsync signature) to file
    /// `file_id`, or to a new file when `None`; returns the version's file URL.
    pub fn upload_file(
        &mut self,
        bytes: &[u8],
        extension: &str,
        file_id: Option<&str>,
        friendly: &str,
    ) -> Result<String, String> {
        let mime = mime_type(extension);
        let creating = file_id.is_none();
        let mut file = match file_id {
            Some(id) => self.get_file(id)?,
            None => FileRecord(self.t.api(
                "POST",
                "/file",
                Some(&json!({ "name": friendly, "mimeType": mime, "extension": extension })),
            )?),
        };
        self.report("Preparing for file upload...", 0.0);
        let id = file.id()?;
        if file.has_queued_operation() || file.latest_is("error") {
            // Leftover queued or failed upload.
            file = self.drop_latest(&file)?;
        }

        self.report("Processing file...", 0.05);
        let file_md5 = md5(bytes);
        let file_md5_b64 = base64(&file_md5);
        let sig = signature::vrchat_signature(bytes);
        let sig_md5 = md5(&sig.bytes);
        let sig_md5_b64 = base64(&sig_md5);

        self.report("Checking existing records...", 0.1);
        let mut retrying = false;
        if file.has_version() {
            let latest_md5 = file.part("file").get("md5").and_then(Value::as_str);
            if latest_md5 == Some(file_md5_b64.as_str()) {
                if !file.latest_is("waiting") {
                    return Err("this file was already uploaded".into());
                }
                retrying = true;
            } else if file.latest_is("waiting") {
                file = self.drop_latest(&file)?;
            }
        }
        let mut version_exists = false;
        if retrying {
            let size = |k: &str| file.part(k).get("sizeInBytes").and_then(Value::as_u64);
            let md5_of = |k: &str| file.part(k).get("md5").and_then(Value::as_str);
            if size("file") == Some(bytes.len() as u64)
                && md5_of("file") == Some(file_md5_b64.as_str())
                && size("signature") == Some(sig.bytes.len() as u64)
                && md5_of("signature") == Some(sig_md5_b64.as_str())
            {
                version_exists = true;
            } else {
                file = self.drop_latest(&file)?;
            }
        }
        if !version_exists {
            let body = json!({
                "signatureMd5": sig_md5_b64,
                "signatureSizeInBytes": sig.bytes.len(),
                "fileMd5": file_md5_b64,
                "fileSizeInBytes": bytes.len(),
            });
            file = FileRecord(self.t.api("POST", &format!("/file/{id}"), Some(&body))?);
            file.id()?;
            self.t.sleep(1000);
        }

        self.report("Starting file upload...", 0.15);
        if FileRecord::status(file.part("file")) != "waiting" {
            return Err("this file was already uploaded; make a new build".into());
        }
        let r = self.scaled(0.15, 0.75, |u| {
            u.upload_part(&file, "file", bytes, mime, &file_md5_b64)
        });
        if let Err(e) = r {
            if creating {
                let _ = self.t.api("DELETE", &format!("/file/{id}"), None);
            }
            return Err(format!("uploading the file: {e}"));
        }
        self.report("File uploaded", 0.9);
        self.t.sleep(1000);

        self.report("Starting signature upload...", 0.95);
        if FileRecord::status(file.part("signature")) != "waiting" {
            return Err("the signature upload is not waiting".into());
        }
        let sig_mime = mime_type(".sig");
        let r = self.scaled(0.95, 0.04, |u| {
            u.upload_part(&file, "signature", &sig.bytes, sig_mime, &sig_md5_b64)
        });
        if let Err(e) = r {
            if creating {
                let _ = self.t.api("DELETE", &format!("/file/{id}"), None);
            }
            return Err(format!("uploading the signature: {e}"));
        }
        self.t.sleep(1000);

        self.report("Refreshing data...", 0.99);
        self.get_file(&id)?;
        self.t.sleep(5000);
        let file = self.get_file(&id)?;
        self.report("File upload finished", 1.0);
        file.part("file")
            .get("url")
            .and_then(Value::as_str)
            .map(str::to_string)
            .ok_or_else(|| "the uploaded version has no URL".into())
    }

    /// Uploads one part kind (`file` or `signature`) the way the server asks: its `category`
    /// is `simple` (one presigned PUT) or multipart.
    fn upload_part(
        &mut self,
        file: &FileRecord,
        kind: &str,
        bytes: &[u8],
        mime: &str,
        md5_b64: &str,
    ) -> Result<(), String> {
        let category = file
            .part(kind)
            .get("category")
            .and_then(Value::as_str)
            .unwrap_or("simple");
        let base = format!("/file/{}/{}/{kind}", file.id()?, file.latest());
        if category == "simple" {
            let start = self.t.api("PUT", &format!("{base}/start"), None)?;
            let url = start
                .get("url")
                .and_then(Value::as_str)
                .filter(|u| !u.trim().is_empty())
                .ok_or("got no upload URL")?;
            self.report(&format!("Uploading {kind}..."), 0.0);
            self.t
                .put_presigned(url, bytes, Some(mime), Some(md5_b64))?;
            self.t.api("PUT", &format!("{base}/finish"), None)?;
            return Ok(());
        }

        // Multipart: resume after the parts the server already has.
        let status = self.t.api("GET", &format!("{base}/status"), None)?;
        let next = 1 + status
            .get("nextPartNumber")
            .and_then(Value::as_u64)
            .unwrap_or(0) as usize;
        let mut etags: Vec<String> = status
            .get("etags")
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .filter_map(|e| e.as_str().map(str::to_string))
                    .collect()
            })
            .unwrap_or_default();
        // The last part takes the remainder (up to twice the part size), as the SDK splits.
        let parts = (bytes.len() / self.part_size).max(1);
        for part in next..=parts {
            let start = self
                .t
                .api("PUT", &format!("{base}/start?partNumber={part}"), None)?;
            let url = start
                .get("url")
                .and_then(Value::as_str)
                .filter(|u| !u.trim().is_empty())
                .ok_or("got no upload URL")?;
            let from = (part - 1) * self.part_size;
            let to = if part < parts {
                from + self.part_size
            } else {
                bytes.len()
            };
            self.report(
                &format!("Uploading {kind} (part {part} of {parts})..."),
                (part - 1) as f32 / parts as f32,
            );
            if let Some(tag) = self.t.put_presigned(url, &bytes[from..to], None, None)? {
                etags.push(tag);
            }
            self.t.sleep(1000);
        }
        self.t.api(
            "PUT",
            &format!("{base}/finish"),
            Some(&json!({ "etags": etags })),
        )?;
        Ok(())
    }
}

/// The current bundle URL for PC (`GetLatestAssetUrlForPlatform`): the newest
/// `unityPackages` entry for [`PLATFORM`], else `assetUrl`.
fn latest_asset_url(avatar: &Value) -> Option<String> {
    let from_packages = avatar
        .get("unityPackages")
        .and_then(Value::as_array)
        .and_then(|ps| {
            ps.iter()
                .filter(|p| p.get("platform").and_then(Value::as_str) == Some(PLATFORM))
                .filter_map(|p| p.get("assetUrl").and_then(Value::as_str))
                .rfind(|u| !u.is_empty())
        });
    from_packages
        .or_else(|| avatar.get("assetUrl").and_then(Value::as_str))
        .filter(|u| !u.is_empty())
        .map(str::to_string)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fake::FakeVrc;

    fn info() -> AvatarInfo {
        AvatarInfo {
            name: "Test".into(),
            description: String::new(),
            tags: vec![],
            release_status: "private".into(),
        }
    }

    fn bundle(n: usize) -> Vec<u8> {
        (0..n).map(|i| (i * 31 % 251) as u8).collect()
    }

    #[test]
    fn new_avatar_reserves_uploads_and_links_both_files() {
        let mut vrc = FakeVrc::new(usize::MAX);
        let mut last = 0.0;
        let mut progress = |_: &str, p: f32| last = p;
        let mut u = Uploader::new(&mut vrc, &mut progress);
        let id = u.reserve_avatar(&info()).unwrap();
        let (b, img) = (bundle(5000), bundle(300));
        let a = u.create_new_avatar(&id, &info(), &b, &img).unwrap();
        assert_eq!(last, 1.0);
        let asset = a["assetUrl"].as_str().unwrap();
        let image = a["imageUrl"].as_str().unwrap();
        assert_eq!(a["pendingUpload"], json!(false));
        assert_eq!(a["platform"], json!(PLATFORM));
        assert_eq!(a["unityVersion"], json!(UNITY_VERSION));
        // Each URL is version 1 of its own file, holding exactly the bytes given.
        let fid = parse_file_id(asset).unwrap();
        assert!(asset.ends_with(&format!("/file/{fid}/1/file")));
        assert_ne!(Some(fid.clone()), parse_file_id(image));
        assert_eq!(vrc.stored[&(fid.clone(), 1, "file".into())].concat(), b);
        let sig = signature::vrchat_signature(&b).bytes;
        assert_eq!(
            vrc.stored[&(fid.clone(), 1, "signature".into())].concat(),
            sig
        );
        assert_eq!(
            vrc.files[&fid]["name"],
            json!(friendly_name("Test", "Asset bundle"))
        );
        assert_eq!(vrc.files[&fid]["mimeType"], json!("application/x-avatar"));
    }

    #[test]
    fn multipart_splits_with_the_last_part_taking_the_remainder() {
        let mut vrc = FakeVrc::new(1000);
        let mut progress = |_: &str, _: f32| {};
        let mut u = Uploader::new(&mut vrc, &mut progress);
        u.part_size = 1024;
        let b = bundle(3 * 1024 + 700);
        let url = u.upload_file(&b, ".vrca", None, "x").unwrap();
        let fid = parse_file_id(&url).unwrap();
        let parts = &vrc.stored[&(fid, 1, "file".into())];
        assert_eq!(
            parts.iter().map(Vec::len).collect::<Vec<_>>(),
            [1024, 1024, 1024 + 700]
        );
    }

    #[test]
    fn update_adds_a_version_to_the_avatars_existing_file() {
        let mut vrc = FakeVrc::new(usize::MAX);
        let mut progress = |_: &str, _: f32| {};
        let mut u = Uploader::new(&mut vrc, &mut progress);
        let id = u.reserve_avatar(&info()).unwrap();
        let first = u
            .create_new_avatar(&id, &info(), &bundle(4000), &bundle(100))
            .unwrap();
        let mut b2 = bundle(4100);
        b2[0] ^= 1;
        let updated = u.update_avatar_bundle(&id, "Test", &b2).unwrap();
        let (a1, a2) = (
            first["assetUrl"].as_str().unwrap(),
            updated["assetUrl"].as_str().unwrap(),
        );
        assert_eq!(parse_file_id(a1), parse_file_id(a2));
        assert!(a2.ends_with("/2/file"));
        // Re-uploading the same build is refused, as the SDK does.
        let again = u.update_avatar_bundle(&id, "Test", &b2).unwrap_err();
        assert!(again.contains("already uploaded"), "{again}");
    }

    #[test]
    fn creating_requires_a_reserved_id() {
        let mut vrc = FakeVrc::new(usize::MAX);
        let mut progress = |_: &str, _: f32| {};
        let mut u = Uploader::new(&mut vrc, &mut progress);
        let id = u.reserve_avatar(&info()).unwrap();
        u.create_new_avatar(&id, &info(), &bundle(10), &bundle(10))
            .unwrap();
        let e = u
            .create_new_avatar(&id, &info(), &bundle(11), &bundle(10))
            .unwrap_err();
        assert!(e.contains("reserved"), "{e}");
    }

    #[test]
    fn file_ids_parse_from_api_urls() {
        assert_eq!(
            parse_file_id("https://api.vrchat.cloud/api/1/file/file_abc-123/4/file").as_deref(),
            Some("file_abc-123")
        );
        assert_eq!(parse_file_id("https://example.com/x.png"), None);
    }
}
