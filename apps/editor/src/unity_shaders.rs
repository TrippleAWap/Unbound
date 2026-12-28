//! Installs Unity's built-in shaders, which the shaders of every avatar include. They come from
//! Unity's site: Unbound ships no Unity files.

use std::fs;
use std::path::{Path, PathBuf};

use renderer::preview::installed_builtin_shaders;

use crate::download::{Task, finished, get_file, in_file, spawn, unpack};

/// Unity's download for the version in [`renderer::preview::BUILTIN_SHADERS_DIR`].
const ARCHIVE: &str =
    "https://download.unity3d.com/download_unity/887be4894c44/builtin_shaders-2022.3.22f1.zip";
const ARCHIVE_SHA256: &str = "01cc1fd2c2e41b753f6c10c5e3ac47c5ffa699a607c07a1a2ee35cd7c7a33f12";
/// The only file in the archive. The shaders are in it.
const INNER_ARCHIVE: &str = "build/BuiltinShaders/builtin_shaders.zip";

#[derive(Default)]
pub struct Installer {
    task: Option<Task<()>>,
    pub problem: Option<String>,
    /// The avatar that opens once they are there: its package and prefab.
    pub waiting: Option<(PathBuf, Option<String>)>,
}

impl Installer {
    pub fn start(&mut self, ctx: &egui::Context) {
        self.problem = None;
        self.task = Some(spawn(ctx, || {
            install(ARCHIVE, ARCHIVE_SHA256, &installed_builtin_shaders())
        }));
    }

    pub fn is_running(&self) -> bool {
        self.task.is_some()
    }

    pub fn poll(&mut self) {
        if let Some(result) = self.task.as_ref().and_then(finished) {
            self.task = None;
            self.problem = result.err().map(|e| format!("Downloading failed: {e}"));
        }
    }
}

/// Makes `folder` with all of the archive's files, or leaves it as it was.
fn install(url: &str, sha256: &str, folder: &Path) -> Result<(), String> {
    let work = folder.with_file_name(format!(".builtin_shaders-new-{}", std::process::id()));
    let result = download(url, sha256, &work).and_then(|files| replace(folder, &files));
    let _ = fs::remove_dir_all(&work);
    result
}

/// Unpacks the archive in `work`. Returns the folder with its files.
fn download(url: &str, sha256: &str, work: &Path) -> Result<PathBuf, String> {
    let archive = get_file(url, sha256)?;
    let (outer, files) = (work.join("outer"), work.join("files"));
    for folder in [&outer, &files] {
        fs::create_dir_all(folder).map_err(|e| in_file(folder, &e))?;
    }
    let zip = work.join("download.zip");
    fs::write(&zip, archive).map_err(|e| in_file(&zip, &e))?;
    unpack(&zip, &outer)?;
    unpack(&outer.join(INNER_ARCHIVE), &files)?;
    Ok(files)
}

fn replace(folder: &Path, files: &Path) -> Result<(), String> {
    if folder.exists() {
        fs::remove_dir_all(folder).map_err(|e| in_file(folder, &e))?;
    }
    fs::rename(files, folder).map_err(|e| in_file(folder, &e))
}

#[cfg(test)]
mod tests {
    use std::net::TcpListener;

    use renderer::preview::has_builtin_shaders;

    use super::*;
    use crate::download::testing::{folder, serve, sha256, zipped};

    const NO_FILES: [(&str, &str); 0] = [];

    /// An archive like Unity's.
    fn archive(name: &str) -> Vec<u8> {
        let shaders = [("CGIncludes/UnityCG.cginc", "new"), ("license.txt", "MIT")];
        let inner = zipped(&format!("{name}-inner"), &shaders);
        zipped(&format!("{name}-outer"), &[(INNER_ARCHIVE, inner)])
    }

    /// The address that `archive` can be downloaded from once.
    fn served(archive: &[u8]) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let pages = vec![("/shaders.zip", archive.to_vec())];
        std::thread::spawn(move || serve(pages, listener));
        format!("http://{address}/shaders.zip")
    }

    fn names(folder: &Path) -> Vec<String> {
        let entries = fs::read_dir(folder).unwrap();
        let name = |e: fs::DirEntry| e.file_name().into_string().unwrap();
        let mut names: Vec<String> = entries.map(|e| name(e.unwrap())).collect();
        names.sort();
        names
    }

    #[test]
    fn installs_where_nothing_is() {
        let archive = archive("shaders-first");
        let data = folder("shaders-first", &NO_FILES);
        let shaders = data.join("Unbound").join("builtin_shaders");
        install(&served(&archive), &sha256(&archive), &shaders).unwrap();
        assert!(has_builtin_shaders(&shaders));
        assert_eq!(names(&shaders), ["CGIncludes", "license.txt"]);
        assert_eq!(names(&data.join("Unbound")), ["builtin_shaders"]);
        fs::remove_dir_all(data).unwrap();
    }

    #[test]
    fn replaces_what_is_left_of_an_earlier_copy() {
        let archive = archive("shaders-again");
        let data = folder("shaders-again", &[("shaders/CGIncludes/Old.cginc", "old")]);
        let shaders = data.join("shaders");
        install(&served(&archive), &sha256(&archive), &shaders).unwrap();
        assert_eq!(names(&shaders.join("CGIncludes")), ["UnityCG.cginc"]);
        assert_eq!(names(&data), ["shaders"]);
        fs::remove_dir_all(data).unwrap();
    }

    #[test]
    fn a_download_that_fails_changes_nothing() {
        let archive = archive("shaders-damaged");
        let data = folder(
            "shaders-damaged",
            &[("shaders/CGIncludes/Old.cginc", "old")],
        );
        let shaders = data.join("shaders");
        let other = sha256(b"what Unity has");
        let damaged = install(&served(&archive), &other, &shaders);
        assert!(damaged.unwrap_err().contains("damaged"));

        let not_unitys = zipped("shaders-other", &[("readme.txt", "hi")]);
        let other = install(&served(&not_unitys), &sha256(&not_unitys), &shaders);
        assert!(other.unwrap_err().contains("unpacking"));

        assert_eq!(names(&shaders.join("CGIncludes")), ["Old.cginc"]);
        assert_eq!(names(&data), ["shaders"]);
        fs::remove_dir_all(data).unwrap();
    }

    #[test]
    #[ignore = "downloads from Unity's site"]
    fn unity_still_has_the_archive() {
        let data = folder("shaders-unity", &NO_FILES);
        let shaders = data.join("shaders");
        install(ARCHIVE, ARCHIVE_SHA256, &shaders).unwrap();
        assert!(has_builtin_shaders(&shaders));
        fs::remove_dir_all(data).unwrap();
    }
}
