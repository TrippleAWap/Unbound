//! Live upload to the signed-in VRChat account (the VRChat app's stored session). Each command
//! writes to the account; run them only on purpose.
//!
//! ```text
//! upload_avatar reserve <name>                          # prints a new avtr_… id
//! upload_avatar create <avtr_id> <name> <bundle.vrca> <thumbnail.png>
//! upload_avatar update <avtr_id> <name> <bundle.vrca>
//! ```
//!
//! A new avatar: `reserve`, build the bundle with that id as its `blueprintId` (e.g.
//! `build-slice out.vrca --blueprint-id avtr_…`), then `create`. Avatars are created private.

use std::path::Path;

use vrchat_api::uploader::{AvatarInfo, Uploader};

fn read(p: &str) -> Vec<u8> {
    std::fs::read(Path::new(p)).unwrap_or_else(|e| fail(&format!("reading {p}: {e}")))
}

fn fail(msg: &str) -> ! {
    eprintln!("{msg}");
    std::process::exit(1);
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut session =
        vrchat_api::Session::from_vrchat_app().unwrap_or_else(|e| fail(&format!("sign-in: {e}")));
    let info = |name: &str| AvatarInfo {
        name: name.to_string(),
        description: String::new(),
        tags: Vec::new(),
        release_status: "private".into(),
    };
    let mut progress = |status: &str, p: f32| eprintln!("{:>5.1}%  {status}", p * 100.0);
    let mut up = Uploader::new(&mut session, &mut progress);
    let result = match args.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        ["reserve", name] => up.reserve_avatar(&info(name)).map(|id| {
            println!("{id}");
        }),
        ["create", id, name, bundle, image] => up
            .create_new_avatar(id, &info(name), &read(bundle), &read(image))
            .map(|a| println!("created {id}: {}", a["name"])),
        ["update", id, name, bundle] => up
            .update_avatar_bundle(id, name, &read(bundle))
            .map(|_| println!("updated {id}")),
        _ => fail(
            "usage: upload_avatar reserve <name> | create <avtr_id> <name> <bundle.vrca> <thumbnail.png> | update <avtr_id> <name> <bundle.vrca>",
        ),
    };
    if let Err(e) = result {
        fail(&e);
    }
}
