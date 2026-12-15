//! Live check: read the VRChat app's stored session and show who it belongs to.
//! Prints only the display name and avatar count — never the cookie values.
fn main() {
    let session = match vrchat_api::Session::from_vrchat_app() {
        Ok(s) => s,
        Err(e) => {
            eprintln!("sign-in: {e}");
            std::process::exit(1);
        }
    };
    match session.current_user() {
        Ok(u) => println!("signed in as {} ({})", u.display_name, &u.id[..8]),
        Err(e) => {
            eprintln!("current_user: {e}");
            std::process::exit(1);
        }
    }
    match session.my_avatars() {
        Ok(a) => println!("own avatars: {}", a.len()),
        Err(e) => eprintln!("my_avatars: {e}"),
    }
}
