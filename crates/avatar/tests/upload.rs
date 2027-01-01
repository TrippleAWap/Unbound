//! The upload flow against a fake VRChat API.

use avatar::bundle::Packed;
use avatar::upload::{Changes, MAX_BYTES, MAX_UNPACKED, Request, Steps, change, upload};
use serde_json::json;
use vrchat_api::fake::{FakeVrc, ME};
use vrchat_api::uploader::Transport;

/// Builds a "bundle" holding the avatar ID, and fails when told to.
#[derive(Default)]
struct Caller {
    reserved: Vec<String>,
    built: Vec<String>,
    unpacked: u64,
    extra: usize,
    fail: bool,
}

impl Steps for Caller {
    fn reserved(&mut self, id: &str) -> Result<(), String> {
        self.reserved.push(id.into());
        Ok(())
    }

    fn build(&mut self, id: &str) -> Result<Packed, String> {
        self.built.push(id.into());
        if self.fail {
            return Err("no shaders".into());
        }
        let mut bytes = format!("{id} build {}", self.built.len()).into_bytes();
        bytes.resize(bytes.len() + self.extra, 0);
        Ok(Packed {
            bytes,
            unpacked: self.unpacked,
            objects: 1,
            warnings: vec!["something".into()],
        })
    }

    fn progress(&mut self, _: &str, _: f32) {}
}

fn request() -> Request {
    Request {
        name: " Bot ".into(),
        warnings: vec!["content_horror".into()],
        image: Some(b"png".to_vec()),
        ..Request::default()
    }
}

#[test]
fn a_new_avatar_then_its_update() {
    let mut vrc = FakeVrc::new(usize::MAX);
    let mut c = Caller::default();
    let r = upload(&mut vrc, ME, &request(), &mut c).unwrap();
    assert!(r.new);
    assert_eq!(r.name, "Bot");
    assert_eq!(r.warnings, ["something"]);
    assert_eq!(c.reserved, [r.id.as_str()]);
    // The bundle is built for the ID it is uploaded to.
    assert_eq!(c.built, [r.id.as_str()]);
    let a = &vrc.avatars[&r.id];
    assert_eq!(a["releaseStatus"], "private");
    assert_eq!(a["tags"], json!(["content_horror"]));

    // An update changes the build, not what the avatar is called or who sees it.
    let image = a["imageUrl"].clone();
    let again = Request {
        id: Some(r.id.clone()),
        name: "Other".into(),
        public: true,
        ..Request::default()
    };
    let u = upload(&mut vrc, ME, &again, &mut c).unwrap();
    assert!(!u.new);
    assert_eq!((u.id, u.name.as_str()), (r.id.clone(), "Bot"));
    assert_eq!(c.reserved.len(), 1);
    let a = &vrc.avatars[&r.id];
    assert_eq!(a["releaseStatus"], "private");
    assert!(a["assetUrl"].as_str().unwrap().ends_with("/2/file"));
    assert_eq!(a["imageUrl"], image);
}

#[test]
fn an_uploaded_avatar_changes_without_a_build() {
    let mut vrc = FakeVrc::new(usize::MAX);
    let mut c = Caller::default();
    let id = upload(&mut vrc, ME, &request(), &mut c).unwrap().id;
    let before = vrc.avatars[&id].clone();

    let public = Changes {
        public: Some(true),
        ..Changes::default()
    };
    assert_eq!(
        change(&mut vrc, ME, &id, &public).unwrap()["releaseStatus"],
        "public"
    );
    // Only what was asked for.
    let mut expected = before.clone();
    expected["releaseStatus"] = json!("public");
    assert_eq!(vrc.avatars[&id], expected);

    let rest = Changes {
        name: Some(" Robot ".into()),
        description: Some("Beeps".into()),
        public: Some(false),
        image: Some(b"png 2".to_vec()),
    };
    change(&mut vrc, ME, &id, &rest).unwrap();
    let a = &vrc.avatars[&id];
    assert_eq!(a["name"], "Robot");
    assert_eq!(a["description"], "Beeps");
    assert_eq!(a["releaseStatus"], "private");
    assert!(a["imageUrl"].as_str().unwrap().ends_with("/2/file"));
    assert_eq!(a["assetUrl"], before["assetUrl"]);
    assert_eq!(a["tags"], before["tags"]);
    assert_eq!(c.built.len(), 1);
}

#[test]
fn a_change_that_is_not_allowed_writes_nothing() {
    let mut vrc = FakeVrc::new(usize::MAX);
    let mut c = Caller::default();
    let id = upload(&mut vrc, ME, &request(), &mut c).unwrap().id;
    let body = json!({ "name": "Reserved" });
    let reserved = vrc.api("POST", "/avatars", Some(&body)).unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string();
    let writes = |v: &FakeVrc| v.log.iter().filter(|l| !l.starts_with("GET")).count();
    let had = writes(&vrc);
    let public = Changes {
        public: Some(true),
        ..Changes::default()
    };
    let unnamed = Changes {
        name: Some(" ".into()),
        ..public.clone()
    };
    for (me, id, c, why) in [
        ("usr_other", &id, &public, "another account"),
        (ME, &reserved, &public, "no build"),
        (ME, &id, &Changes::default(), "nothing to change"),
        (ME, &id, &unnamed, "needs a name"),
    ] {
        let e = change(&mut vrc, me, id, c).unwrap_err();
        assert!(e.contains(why), "{e}");
    }
    assert_eq!(writes(&vrc), had);
}

#[test]
fn a_failed_first_upload_goes_on_with_its_id() {
    let mut vrc = FakeVrc::new(usize::MAX);
    let mut c = Caller {
        fail: true,
        ..Caller::default()
    };
    assert_eq!(
        upload(&mut vrc, ME, &request(), &mut c).unwrap_err(),
        "no shaders"
    );
    c.fail = false;
    let retry = Request {
        id: c.reserved.first().cloned(),
        ..request()
    };
    let r = upload(&mut vrc, ME, &retry, &mut c).unwrap();
    assert!(r.new);
    assert_eq!(c.reserved, [r.id]);
    assert_eq!(vrc.avatars.len(), 1);
}

#[test]
fn nothing_is_written_for_what_cannot_be_uploaded() {
    let mut vrc = FakeVrc::new(usize::MAX);
    let mut c = Caller::default();
    let writes = |v: &FakeVrc| v.log.iter().filter(|l| !l.starts_with("GET")).count();
    for bad in [
        Request {
            name: " ".into(),
            ..request()
        },
        Request {
            image: None,
            ..request()
        },
        Request {
            warnings: vec!["nice".into()],
            ..request()
        },
    ] {
        upload(&mut vrc, ME, &bad, &mut c).unwrap_err();
    }
    assert_eq!(writes(&vrc), 0);

    // Someone else's avatar: a package bought from its creator carries their ID.
    let body = json!({ "name": "Theirs" });
    let id = vrc.api("POST", "/avatars", Some(&body)).unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string();
    let had = writes(&vrc);
    let r = Request {
        id: Some(id.clone()),
        ..request()
    };
    let e = upload(&mut vrc, "usr_other", &r, &mut c).unwrap_err();
    assert!(e.contains("another account"), "{e}");
    assert!(c.built.is_empty());

    // Over VRChat's limits.
    for (extra, unpacked) in [(MAX_BYTES as usize, 0), (0, MAX_UNPACKED + 1)] {
        (c.extra, c.unpacked) = (extra, unpacked);
        let e = upload(&mut vrc, ME, &r, &mut c).unwrap_err();
        assert!(e.contains("allows"), "{e}");
    }
    assert_eq!(writes(&vrc), had);
}
