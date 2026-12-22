//! Uploading the avatar to a VRChat account: which avatar it goes to, the build with that
//! avatar's ID, VRChat's size limits, and then [`vrchat_api::uploader`]'s port of the SDK.

use builder::pack::Packed;
use serde_json::Value;
use vrchat_api::uploader::{AvatarInfo, Transport, Uploader};

/// VRChat's limits for a PC avatar, in bytes: as downloaded, and unpacked.
pub const MAX_BYTES: u64 = 200 << 20;
pub const MAX_UNPACKED: u64 = 500 << 20;

/// VRChat's content warnings: the tag, and what it says.
pub const WARNINGS: [(&str, &str); 5] = [
    ("content_sex", "Sexually suggestive"),
    ("content_adult", "Adult language and themes"),
    ("content_violence", "Graphic violence"),
    ("content_gore", "Excessive gore"),
    ("content_horror", "Extreme horror"),
];

/// What to upload.
#[derive(Debug, Clone, Default)]
pub struct Request {
    /// The avatar to update; `None` makes a new one.
    pub id: Option<String>,
    /// Name, description, visibility and warnings are for a new avatar; an update leaves them.
    pub name: String,
    pub description: String,
    pub public: bool,
    /// Tags from [`WARNINGS`].
    pub warnings: Vec<String>,
    /// The thumbnail, a PNG. A new avatar needs one; an update without it keeps the old one.
    pub image: Option<Vec<u8>>,
}

/// A finished upload.
#[derive(Debug, Clone)]
pub struct Uploaded {
    pub id: String,
    pub name: String,
    /// It is the avatar's first upload.
    pub new: bool,
    pub bytes: usize,
    /// What the bundle leaves out and why.
    pub warnings: Vec<String>,
}

/// What an upload tells its caller.
pub trait Steps {
    /// The avatar ID a new avatar got. It exists on the account from now on, whatever happens
    /// next: keep it, and pass it as [`Request::id`] to try again.
    fn reserved(&mut self, id: &str) -> Result<(), String>;
    /// Builds the bundle for this avatar ID.
    fn build(&mut self, id: &str) -> Result<Packed, String>;
    /// What is going on, and how much of the transfer is done (0 to 1).
    fn progress(&mut self, status: &str, done: f32);
}

fn mb(bytes: u64) -> String {
    format!("{:.1} MB", bytes as f64 / f64::from(1 << 20))
}

/// Why a build can't be uploaded, by VRChat's limits.
fn too_big(p: &Packed) -> Option<String> {
    let over = |what: &str, is: u64, max: u64| {
        (is > max).then(|| {
            format!(
                "the avatar is {} {what}; VRChat allows {} on PC",
                mb(is),
                mb(max)
            )
        })
    };
    over("to download", p.bytes.len() as u64, MAX_BYTES)
        .or_else(|| over("unpacked", p.unpacked, MAX_UNPACKED))
}

/// Uploads to the account `me` (a user ID) signed in on `t`.
pub fn upload<T: Transport>(
    t: &mut T,
    me: &str,
    r: &Request,
    steps: &mut dyn Steps,
) -> Result<Uploaded, String> {
    if let Some(w) = r
        .warnings
        .iter()
        .find(|w| !WARNINGS.iter().any(|(t, _)| t == w))
    {
        return Err(format!("no content warning {w:?}"));
    }
    let info = AvatarInfo {
        name: r.name.trim().to_string(),
        description: r.description.trim().to_string(),
        tags: r.warnings.clone(),
        release_status: if r.public { "public" } else { "private" }.into(),
    };
    let ready = |info: &AvatarInfo| {
        if info.name.is_empty() {
            Err("a new avatar needs a name")
        } else if r.image.is_none() {
            Err("a new avatar needs a thumbnail")
        } else {
            Ok(())
        }
    };

    let (id, name, new) = match &r.id {
        Some(id) => {
            steps.progress("Looking the avatar up", 0.0);
            let a = t.api("GET", &format!("/avatars/{id}"), None)?;
            if a["authorId"].as_str() != Some(me) {
                return Err(format!(
                    "{id} belongs to another account; upload this as a new avatar"
                ));
            }
            // Reserved by an upload that didn't get through.
            let new = a["pendingUpload"].as_bool() == Some(true);
            if new {
                ready(&info)?;
            }
            let name = match a["name"].as_str() {
                Some(n) if !new => n.to_string(),
                _ => info.name.clone(),
            };
            (id.clone(), name, new)
        }
        None => {
            ready(&info)?;
            steps.progress("Reserving an avatar ID", 0.0);
            let id = Uploader::new(t, &mut |_, _| {}).reserve_avatar(&info)?;
            steps.reserved(&id)?;
            (id, info.name.clone(), true)
        }
    };

    steps.progress("Building the avatar", 0.0);
    let packed = steps.build(&id)?;
    if let Some(e) = too_big(&packed) {
        return Err(e);
    }

    let done: Value = {
        let mut progress = |s: &str, p: f32| steps.progress(s, p);
        let mut up = Uploader::new(t, &mut progress);
        if new {
            let image = r.image.as_deref().unwrap_or_default();
            up.create_new_avatar(&id, &info, &packed.bytes, image)?
        } else {
            let a = up.update_avatar_bundle(&id, &name, &packed.bytes)?;
            match &r.image {
                Some(image) => up
                    .update_avatar_image(&id, &name, image)
                    .map_err(|e| format!("the avatar is updated, but not its thumbnail: {e}"))?,
                None => a,
            }
        }
    };
    Ok(Uploaded {
        name: done["name"].as_str().unwrap_or(&name).to_string(),
        id,
        new,
        bytes: packed.bytes.len(),
        warnings: packed.warnings,
    })
}

/// [`upload`] to the account the VRChat app is signed in to.
#[cfg(windows)]
pub fn upload_live(r: &Request, steps: &mut dyn Steps) -> Result<Uploaded, String> {
    steps.progress("Signing in", 0.0);
    let mut session = vrchat_api::Session::from_vrchat_app()?;
    let me = session.current_user()?.id;
    upload(&mut session, &me, r, steps)
}

#[cfg(not(windows))]
pub fn upload_live(_: &Request, _: &mut dyn Steps) -> Result<Uploaded, String> {
    Err("uploading is only available on Windows".into())
}
