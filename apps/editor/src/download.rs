//! Files from the internet: fetched off the UI thread, checked and unpacked.

use std::os::windows::process::CommandExt;
use std::path::Path;
use std::process::Command;
use std::sync::mpsc::{Receiver, TryRecvError, channel};

use vrchat_api::digest::hex;
use vrchat_api::http::{Header, request};
use windows::Win32::Security::Cryptography::{BCRYPT_SHA256_ALG_HANDLE, BCryptHash};

const USER_AGENT: &str = concat!("unbound/", env!("CARGO_PKG_VERSION"));

pub type Task<T> = Receiver<Result<T, String>>;

pub fn spawn<T: Send + 'static>(
    ctx: &egui::Context,
    work: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> Task<T> {
    let (tx, rx) = channel();
    let ctx = ctx.clone();
    std::thread::spawn(move || {
        let _ = tx.send(work());
        ctx.request_repaint();
    });
    rx
}

pub fn finished<T>(task: &Task<T>) -> Option<Result<T, String>> {
    match task.try_recv() {
        Ok(result) => Some(result),
        Err(TryRecvError::Empty) => None,
        Err(TryRecvError::Disconnected) => Some(Err("it stopped unexpectedly".into())),
    }
}

pub fn get(url: &str, accept: &str) -> Result<Vec<u8>, String> {
    let accept = Header {
        name: "Accept",
        value: accept.into(),
    };
    let response = request(USER_AGENT, "GET", url, &[accept], &[])?;
    if !response.ok() {
        let site = url.split('/').nth(2).unwrap_or(url);
        return Err(format!("{site} answered with status {}", response.status));
    }
    Ok(response.body)
}

/// The file at `url`, which must have this SHA-256 (in hex).
pub fn get_file(url: &str, sha256: &str) -> Result<Vec<u8>, String> {
    let bytes = get(url, "application/octet-stream")?;
    if !hash(&bytes)?.eq_ignore_ascii_case(sha256) {
        return Err("the download is damaged; try again".into());
    }
    Ok(bytes)
}

/// The SHA-256 in hex.
fn hash(bytes: &[u8]) -> Result<String, String> {
    let mut hash = [0; 32];
    // SAFETY: the algorithm is one of Windows' constant handles and the buffers outlive the call.
    unsafe { BCryptHash(BCRYPT_SHA256_ALG_HANDLE, None, bytes, &mut hash) }
        .ok()
        .map_err(|e| format!("checking the download: {e}"))?;
    Ok(hex(&hash))
}

/// With the `tar` that Windows has since 10, which reads zips and stays inside `into`.
pub fn unpack(zip: &Path, into: &Path) -> Result<(), String> {
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let windows = std::env::var_os("SystemRoot").ok_or("Windows has no SystemRoot")?;
    let output = Command::new(Path::new(&windows).join("System32").join("tar.exe"))
        .arg("-xf")
        .arg(zip)
        .arg("-C")
        .arg(into)
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .map_err(|e| format!("unpacking: {e}"))?;
    if !output.status.success() {
        let problem = String::from_utf8_lossy(&output.stderr);
        return Err(format!("unpacking: {}", problem.trim()));
    }
    Ok(())
}

pub fn in_file(path: &Path, e: &std::io::Error) -> String {
    format!("{}: {e}", path.display())
}

/// Files and a web server for the tests of what downloads.
#[cfg(test)]
pub mod testing {
    use std::fs;
    use std::io::{BufRead, BufReader, Write};
    use std::net::TcpListener;
    use std::path::PathBuf;

    use super::*;

    pub fn sha256(bytes: &[u8]) -> String {
        hash(bytes).unwrap()
    }

    /// A new folder in the temporary one.
    pub fn folder(name: &str, files: &[(&str, impl AsRef<[u8]>)]) -> PathBuf {
        let root = std::env::temp_dir().join(format!("unbound-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        for (file, content) in files {
            let file = root.join(file);
            fs::create_dir_all(file.parent().unwrap()).unwrap();
            fs::write(file, content).unwrap();
        }
        root
    }

    /// The bytes of a zip with `files`.
    pub fn zipped(name: &str, files: &[(&str, impl AsRef<[u8]>)]) -> Vec<u8> {
        let root = folder(name, files);
        let zip = root.with_extension("zip");
        let tar = Path::new(&std::env::var_os("SystemRoot").unwrap()).join("System32/tar.exe");
        let made = Command::new(tar)
            .arg("-acf")
            .arg(&zip)
            .arg("-C")
            .arg(&root)
            .arg(".")
            .status();
        assert!(made.unwrap().success());
        let bytes = fs::read(&zip).unwrap();
        fs::remove_file(zip).unwrap();
        fs::remove_dir_all(root).unwrap();
        bytes
    }

    /// Answers each request with what `pages` has for its path.
    pub fn serve(pages: Vec<(&'static str, Vec<u8>)>, listener: TcpListener) {
        for stream in listener.incoming().take(pages.len()) {
            let mut stream = stream.unwrap();
            let mut lines = BufReader::new(stream.try_clone().unwrap()).lines();
            let asked = lines.next().unwrap().unwrap();
            while !lines.next().unwrap().unwrap().is_empty() {}
            let path = asked.split(' ').nth(1).unwrap();
            let (_, body) = pages.iter().find(|(p, _)| *p == path).unwrap();
            let head = format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n", body.len());
            stream.write_all(head.as_bytes()).unwrap();
            stream.write_all(body).unwrap();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::testing::sha256;

    #[test]
    fn hashes_as_github_does() {
        let empty = "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855";
        assert_eq!(sha256(b""), empty);
    }
}
