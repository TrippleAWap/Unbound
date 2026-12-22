//! A fake VRChat file and avatar API for tests, with S3 parts kept in memory.

use std::collections::HashMap;

use serde_json::{Value, json};

use crate::digest::{base64, md5};
use crate::uploader::Transport;

/// The user it is signed in as.
pub const ME: &str = "usr_me";

/// The fake. Statuses follow the
/// real API: a new version's parts are `waiting` until `finish`; a part is `simple` below
/// `multipart_over` bytes.
#[derive(Default)]
pub struct FakeVrc {
    pub files: HashMap<String, Value>,
    pub avatars: HashMap<String, Value>,
    /// Uploaded bytes by (file, version, kind), joined across parts.
    pub stored: HashMap<(String, i64, String), Vec<Vec<u8>>>,
    multipart_over: usize,
    next: u32,
    /// Every request, as `METHOD path`.
    pub log: Vec<String>,
}

impl FakeVrc {
    pub fn new(multipart_over: usize) -> Self {
        FakeVrc {
            multipart_over,
            ..Default::default()
        }
    }

    fn id(&mut self, prefix: &str) -> String {
        self.next += 1;
        format!("{prefix}_{:08}", self.next)
    }

    fn version_mut(&mut self, f: &str, v: i64) -> &mut Value {
        &mut self.files.get_mut(f).unwrap()["versions"][v as usize]
    }
}

impl Transport for FakeVrc {
    fn api(&mut self, method: &str, path: &str, body: Option<&Value>) -> Result<Value, String> {
        self.log.push(format!("{method} {path}"));
        let (path, query) = path.split_once('?').unwrap_or((path, ""));
        let seg: Vec<&str> = path.trim_matches('/').split('/').collect();
        match (method, seg.as_slice()) {
            ("POST", ["avatars"]) => {
                let id = self.id("avtr");
                let mut a = body.unwrap().clone();
                a["id"] = json!(id);
                a["authorId"] = json!(ME);
                a["pendingUpload"] = json!(true);
                self.avatars.insert(id.clone(), a.clone());
                Ok(a)
            }
            ("GET", ["avatars", id]) => self
                .avatars
                .get(*id)
                .cloned()
                .ok_or_else(|| "404".to_string()),
            ("PUT", ["avatars", id]) => {
                let a = self.avatars.get_mut(*id).ok_or("404")?;
                for (k, v) in body.unwrap().as_object().unwrap() {
                    a[k] = v.clone();
                }
                a["pendingUpload"] = json!(false);
                Ok(a.clone())
            }
            ("POST", ["file"]) => {
                let id = self.id("file");
                let mut f = body.unwrap().clone();
                f["id"] = json!(id);
                f["versions"] = json!([{ "version": 0, "status": "complete" }]);
                self.files.insert(id.clone(), f.clone());
                Ok(f)
            }
            ("GET", ["file", id]) => self.files.get(*id).cloned().ok_or_else(|| "404".into()),
            ("DELETE", ["file", id]) => {
                self.files.remove(*id);
                Ok(Value::Null)
            }
            ("POST", ["file", id]) => {
                let b = body.unwrap();
                let over = self.multipart_over;
                let f = self.files.get_mut(*id).ok_or("404")?;
                let n = f["versions"].as_array().unwrap().len();
                let part = |size: &Value, md5: &Value, kind: &str| {
                    let big = size.as_u64().unwrap() as usize > over;
                    json!({
                        "status": "waiting",
                        "category": if big { "multipart" } else { "simple" },
                        "sizeInBytes": size, "md5": md5,
                        "url": format!("https://api.vrchat.cloud/api/1/file/{id}/{n}/{kind}"),
                    })
                };
                let v = json!({
                    "version": n, "status": "waiting",
                    "file": part(&b["fileSizeInBytes"], &b["fileMd5"], "file"),
                    "signature": part(&b["signatureSizeInBytes"], &b["signatureMd5"], "signature"),
                });
                f["versions"].as_array_mut().unwrap().push(v);
                Ok(f.clone())
            }
            ("PUT", ["file", id, v, kind, "start"]) => {
                let part = query.strip_prefix("partNumber=").unwrap_or("1");
                Ok(json!({ "url": format!("https://s3.example/{id}/{v}/{kind}/{part}") }))
            }
            ("GET", ["file", _, _, _, "status"]) => Ok(json!({ "nextPartNumber": 0, "etags": [] })),
            ("PUT", ["file", id, v, kind, "finish"]) => {
                let v: i64 = v.parse().unwrap();
                let key = (id.to_string(), v, kind.to_string());
                let parts = self.stored.get(&key).cloned().unwrap_or_default();
                let joined: Vec<u8> = parts.concat();
                let (id, kind) = (id.to_string(), kind.to_string());
                let p = &mut self.version_mut(&id, v)[kind.as_str()];
                assert_eq!(p["sizeInBytes"].as_u64().unwrap() as usize, joined.len());
                assert_eq!(p["md5"].as_str().unwrap(), base64(&md5(&joined)));
                if p["category"] == "multipart" {
                    let etags = body.expect("multipart finish has a body")["etags"].clone();
                    assert_eq!(etags.as_array().unwrap().len(), parts.len());
                } else {
                    assert!(body.is_none(), "simple finish has no body");
                }
                p["status"] = json!("complete");
                let ver = self.version_mut(&id, v);
                if ver["file"]["status"] == "complete" && ver["signature"]["status"] == "complete" {
                    ver["status"] = json!("complete");
                }
                Ok(Value::Null)
            }
            _ => Err(format!("unexpected {method} {path}")),
        }
    }

    fn put_presigned(
        &mut self,
        url: &str,
        body: &[u8],
        content_type: Option<&str>,
        content_md5: Option<&str>,
    ) -> Result<Option<String>, String> {
        self.log.push(format!("S3 {url}"));
        let seg: Vec<&str> = url
            .trim_start_matches("https://s3.example/")
            .split('/')
            .collect();
        let key = (
            seg[0].to_string(),
            seg[1].parse().unwrap(),
            seg[2].to_string(),
        );
        let part: usize = seg[3].parse().unwrap();
        let category = self.files[seg[0]]["versions"][key.1 as usize][seg[2]]["category"].clone();
        if category == "simple" {
            assert!(content_type.is_some() && content_md5 == Some(base64(&md5(body)).as_str()));
        }
        let parts = self.stored.entry(key).or_default();
        assert_eq!(parts.len() + 1, part, "parts in order");
        parts.push(body.to_vec());
        Ok(Some(format!("etag{part}")))
    }

    fn sleep(&mut self, _ms: u64) {}
}
