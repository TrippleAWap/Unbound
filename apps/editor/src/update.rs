//! Finds newer releases on GitHub and installs them over the folder the editor runs from.

use std::fs;
use std::path::{Path, PathBuf};

use serde_json::Value;

use crate::download::{Task, finished, get, get_file, in_file, spawn, unpack};

const RELEASES: &str = "https://api.github.com/repos/TrippleAWap/unbound/releases?per_page=30";
const ZIP_ENDING: &str = "-windows-x64.zip";
/// Only the folder of a release has it, so a developer's build is never replaced.
const RELEASE_FILE: &str = "THIRD-PARTY.txt";
const NEW_FOLDER: &str = ".unbound-new";
const OLD_FOLDER: &str = ".unbound-old";

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Version([u32; 3]);

impl Version {
    pub fn current() -> Version {
        Version::parse(env!("CARGO_PKG_VERSION")).expect("the workspace has a plain version")
    }

    fn parse(text: &str) -> Option<Version> {
        let mut parts = text.trim_start_matches('v').split('.');
        let version = [parts.next()?, parts.next()?, parts.next()?].map(|p| p.parse().ok());
        let [Some(major), Some(minor), Some(patch)] = version else {
            return None;
        };
        parts
            .next()
            .is_none()
            .then_some(Version([major, minor, patch]))
    }
}

impl std::fmt::Display for Version {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let [major, minor, patch] = self.0;
        write!(f, "{major}.{minor}.{patch}")
    }
}

/// The newest release, and what changed since this one.
#[derive(Clone, Debug, PartialEq)]
pub struct Release {
    pub version: Version,
    /// Where to read about it and download it by hand.
    pub page: String,
    /// The notes of every release since this one, the newest first.
    pub changes: Vec<(Version, String)>,
    pub bytes: u64,
    zip: String,
    /// In hex, as GitHub says it.
    sha256: String,
}

#[derive(Default)]
pub enum State {
    #[default]
    Unknown,
    Checking(Task<Option<Release>>),
    Latest,
    Available(Release),
    Installing(Release, Task<()>),
    /// In place; it runs from the next start on.
    Installed(Release),
}

#[derive(Default)]
pub struct Updater {
    pub state: State,
    pub problem: Option<String>,
    pub is_dialog_open: bool,
}

impl Updater {
    pub fn check(&mut self, ctx: &egui::Context) {
        if !matches!(self.state, State::Unknown | State::Latest) {
            return;
        }
        self.problem = None;
        self.state = State::Checking(spawn(ctx, || find(RELEASES, Version::current())));
    }

    pub fn install(&mut self, ctx: &egui::Context) {
        let State::Available(release) = &self.state else {
            return;
        };
        let release = release.clone();
        self.problem = None;
        let wanted = release.clone();
        let task = spawn(ctx, move || {
            let folder = own_folder().ok_or("this copy wasn't unpacked from a release")?;
            install(&wanted, &folder)
        });
        self.state = State::Installing(release, task);
    }

    pub fn poll(&mut self) {
        match &self.state {
            State::Checking(task) => match finished(task) {
                Some(Ok(Some(release))) => self.state = State::Available(release),
                Some(Ok(None)) => self.state = State::Latest,
                Some(Err(e)) => self.fail(State::Unknown, e),
                None => {}
            },
            State::Installing(release, task) => match finished(task) {
                Some(Ok(())) => self.state = State::Installed(release.clone()),
                Some(Err(e)) => self.fail(State::Available(release.clone()), e),
                None => {}
            },
            _ => {}
        }
    }

    fn fail(&mut self, state: State, problem: String) {
        self.state = state;
        self.problem = Some(problem);
    }

    /// The release there is to tell about.
    pub fn release(&self) -> Option<&Release> {
        match &self.state {
            State::Available(r) | State::Installing(r, _) | State::Installed(r) => Some(r),
            State::Unknown | State::Checking(_) | State::Latest => None,
        }
    }
}

fn find(url: &str, current: Version) -> Result<Option<Release>, String> {
    let list: Value = serde_json::from_slice(&get(url, "application/vnd.github+json")?)
        .map_err(|e| format!("GitHub: {e}"))?;
    Ok(newest(&list, current))
}

fn newest(list: &Value, current: Version) -> Option<Release> {
    let is_out = |r: &&Value| r["draft"] == false && r["prerelease"] == false;
    fn versioned(release: &Value) -> Option<(Version, &Value)> {
        Some((Version::parse(release["tag_name"].as_str()?)?, release))
    }
    let mut newer: Vec<(Version, &Value)> = (list.as_array()?.iter().filter(is_out))
        .filter_map(versioned)
        .filter(|(version, _)| *version > current)
        .collect();
    newer.sort_by_key(|(version, _)| std::cmp::Reverse(*version));
    let &(version, release) = newer.first()?;
    let zip = release["assets"].as_array()?.iter().find(|a| {
        let name = a["name"].as_str();
        name.is_some_and(|n| n.ends_with(ZIP_ENDING))
    })?;
    let notes = |r: &Value| r["body"].as_str().unwrap_or_default().trim().to_string();
    Some(Release {
        version,
        page: release["html_url"].as_str()?.to_string(),
        changes: newer.iter().map(|(v, r)| (*v, notes(r))).collect(),
        bytes: zip["size"].as_u64()?,
        zip: zip["browser_download_url"].as_str()?.to_string(),
        sha256: zip["digest"].as_str()?.strip_prefix("sha256:")?.to_string(),
    })
}

/// The folder of the release this runs from.
pub fn own_folder() -> Option<PathBuf> {
    let folder = std::env::current_exe().ok()?.parent()?.to_path_buf();
    folder.join(RELEASE_FILE).is_file().then_some(folder)
}

fn install(release: &Release, folder: &Path) -> Result<(), String> {
    let new = folder.join(NEW_FOLDER);
    let result = download(release, &new).and_then(|unpacked| {
        let old = folder.join(format!("{OLD_FOLDER}-{}", std::process::id()));
        replace(&unpacked, folder, &old)
    });
    let _ = fs::remove_dir_all(&new);
    result
}

/// Unpacks a release into `new`. Returns the folder with its files.
fn download(release: &Release, new: &Path) -> Result<PathBuf, String> {
    let bytes = get_file(&release.zip, &release.sha256)?;
    if new.exists() {
        fs::remove_dir_all(new).map_err(|e| in_file(new, &e))?;
    }
    fs::create_dir(new).map_err(|e| in_file(new, &e))?;
    let zip = new.join("release.zip");
    fs::write(&zip, bytes).map_err(|e| in_file(&zip, &e))?;
    let files = new.join("files");
    fs::create_dir(&files).map_err(|e| in_file(&files, &e))?;
    unpack(&zip, &files)?;
    let mut folders = fs::read_dir(&files).map_err(|e| in_file(&files, &e))?;
    match (folders.next(), folders.next()) {
        (Some(Ok(only)), None) if only.path().join(RELEASE_FILE).is_file() => Ok(only.path()),
        _ => Err("the download isn't a release of Unbound".into()),
    }
}

/// Moves every file of `new` into `folder` and those in its way to `old`. Windows lets programs
/// that run be moved, but not overwritten. Puts everything back if one can't be moved.
fn replace(new: &Path, folder: &Path, old: &Path) -> Result<(), String> {
    let mut files = Vec::new();
    list_files(new, Path::new(""), &mut files).map_err(|e| in_file(new, &e))?;
    let mut moves: Vec<(PathBuf, PathBuf)> = Vec::new();
    for file in &files {
        let target = folder.join(file);
        let mut steps = vec![(new.join(file), target.clone())];
        if target.exists() {
            steps.insert(0, (target, old.join(file)));
        }
        for (from, to) in steps {
            if let Err(e) = move_file(&from, &to) {
                let problem = in_file(&from, &e);
                for (from, to) in moves.iter().rev() {
                    move_file(to, from).map_err(|e| {
                        format!("{problem}; and couldn't undo it: {}", in_file(to, &e))
                    })?;
                }
                let _ = fs::remove_dir_all(old);
                return Err(problem);
            }
            moves.push((from, to));
        }
    }
    Ok(())
}

fn move_file(from: &Path, to: &Path) -> std::io::Result<()> {
    if let Some(folder) = to.parent() {
        fs::create_dir_all(folder)?;
    }
    fs::rename(from, to)
}

fn list_files(root: &Path, below: &Path, files: &mut Vec<PathBuf>) -> std::io::Result<()> {
    for entry in fs::read_dir(root.join(below))? {
        let entry = entry?;
        let path = below.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            list_files(root, &path, files)?;
        } else {
            files.push(path);
        }
    }
    Ok(())
}

/// Deletes what an update replaced. What still runs, such as the MCP server, stays for next time.
pub fn remove_replaced() {
    let Some(folders) = own_folder().and_then(|f| fs::read_dir(f).ok()) else {
        return;
    };
    for folder in folders.flatten() {
        let name = folder.file_name();
        if name.to_string_lossy().starts_with(OLD_FOLDER) {
            let _ = fs::remove_dir_all(folder.path());
        }
    }
}

#[cfg(test)]
mod tests {
    use std::net::TcpListener;

    use serde_json::json;

    use super::*;
    use crate::download::testing::{folder, serve, sha256, zipped};

    fn read(root: &Path, file: &str) -> String {
        fs::read_to_string(root.join(file)).unwrap()
    }

    fn release(tag: &str, notes: &str, zip: Value) -> Value {
        json!({ "tag_name": tag, "draft": false, "prerelease": false, "body": notes,
            "html_url": format!("https://example.com/{tag}"), "assets": [zip] })
    }

    fn zip(url: &str, digest: &str) -> Value {
        json!({ "name": "unbound-1-windows-x64.zip", "size": 5, "digest": format!("sha256:{digest}"),
            "browser_download_url": url })
    }

    #[test]
    fn finds_the_newest_release_and_everything_new() {
        let mut beta = release("v0.3.0", "beta", zip("b", "00"));
        beta["prerelease"] = true.into();
        let list = json!([
            release("v0.0.9", "nine", zip("nine", "09")),
            beta,
            release("v0.0.10", "ten\r\n", zip("ten", "10")),
            release("v0.0.8", "eight", zip("eight", "08")),
            release("nightly", "", zip("n", "00")),
        ]);
        let found = newest(&list, Version([0, 0, 8])).unwrap();
        assert_eq!(
            (found.version, found.zip.as_str()),
            (Version([0, 0, 10]), "ten")
        );
        let changes: Vec<String> = (found.changes.iter())
            .map(|(version, notes)| format!("{version} {notes}"))
            .collect();
        assert_eq!(changes, ["0.0.10 ten", "0.0.9 nine"]);
        assert_eq!(newest(&list, Version([0, 0, 10])), None);
    }

    /// The bytes of a zip with `files` in the one folder that releases have.
    fn release_zip(name: &str, files: &[(&str, &str)]) -> Vec<u8> {
        let inside: Vec<(String, &str)> = (files.iter())
            .map(|(file, text)| (format!("unbound-9/{file}"), *text))
            .collect();
        let inside: Vec<(&str, &str)> = inside.iter().map(|(f, t)| (f.as_str(), *t)).collect();
        zipped(name, &inside)
    }

    #[test]
    fn downloads_and_replaces_a_release() {
        let files = [
            ("unbound.exe", "new"),
            (RELEASE_FILE, "x"),
            ("tools-host/a.dll", "new"),
        ];
        let bytes = release_zip("zip", &files);
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let list = |digest: &str| {
            let zip = zip(&format!("{base}/zip"), digest);
            json!([release("v9.0.0", "notes", zip)])
                .to_string()
                .into_bytes()
        };
        let pages = vec![
            ("/list", list(&sha256(&bytes))),
            ("/damaged", list(&"0".repeat(64))),
            ("/zip", bytes),
            ("/unused", Vec::new()),
        ];
        std::thread::spawn(move || serve(pages, listener));
        let installed = folder("installed", &[("unbound.exe", "old"), ("mine.txt", "mine")]);

        let found = |page: &str| find(&format!("{base}/{page}"), Version::current());
        let damaged = install(&found("damaged").unwrap().unwrap(), &installed);
        assert!(damaged.unwrap_err().contains("damaged"));
        assert_eq!(read(&installed, "unbound.exe"), "old");

        install(&found("list").unwrap().unwrap(), &installed).unwrap();
        assert_eq!(read(&installed, "unbound.exe"), "new");
        assert_eq!(read(&installed, "tools-host/a.dll"), "new");
        assert_eq!(read(&installed, "mine.txt"), "mine");
        assert!(!installed.join(NEW_FOLDER).exists());
        fs::remove_dir_all(installed).unwrap();
    }

    #[test]
    fn a_file_that_cannot_be_moved_undoes_the_rest() {
        use std::os::windows::fs::OpenOptionsExt;

        let new = folder("undo-new", &[("a", "new"), ("b", "new"), ("c", "new")]);
        let installed = folder("undo", &[("a", "old"), ("c", "old")]);
        let locked = installed.join("c");
        let lock = fs::OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(&locked);
        let old = installed.join(OLD_FOLDER);
        assert!(replace(&new, &installed, &old).is_err());
        drop(lock);
        assert_eq!(read(&installed, "a"), "old");
        assert_eq!(read(&installed, "c"), "old");
        assert!(!installed.join("b").exists() && !old.exists());
        assert_eq!(read(&new, "b"), "new");
        for folder in [new, installed] {
            fs::remove_dir_all(folder).unwrap();
        }
    }
}
