//! Runs Unity editor tools (shader lock-in, and other packages that work on an avatar as it is
//! built) in a worker process, `dotnet/Worker`. Nothing goes through the disk: the worker asks
//! for the assets a tool reads over its standard input and output, and sends back what changed.

use std::borrow::Cow;
use std::io::{self, BufReader, BufWriter, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

/// The worker's file name, beside the program that runs it or in [`FOLDER`] there.
const WORKER: &str = "unbound-tools.dll";
const FOLDER: &str = "tools-host";
/// Names another worker, for development.
const WORKER_VARIABLE: &str = "UNBOUND_TOOLS_HOST";
/// Names a file to add what the tools said to, for finding out what went wrong.
const LOG_VARIABLE: &str = "UNBOUND_TOOLS_LOG";
/// Tools can loop forever, and their first run compiles them.
const TIME_LIMIT: Duration = Duration::from_secs(15 * 60);
/// 6 GiB, in the hexadecimal .NET reads.
const HEAP_LIMIT: &str = "180000000";
/// No single asset or answer comes near this; a broken worker might claim to.
const MAX_FRAME: usize = 1 << 30;

/// Where tools come from and how they are run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Host {
    pub worker: PathBuf,
    /// Packages, Unity projects or plain folders of tools the user has.
    pub tools: Vec<PathBuf>,
    /// Where compiled tools are kept.
    pub cache: PathBuf,
}

/// What a texture is once imported.
#[derive(Debug, Default, Clone, Copy)]
pub struct TextureInfo {
    pub size: (u32, u32),
    pub mipmaps: bool,
    pub srgb: bool,
    pub filter: u32,
    pub wrap: [i32; 2],
    pub aniso: i32,
    pub mip_bias: f32,
    pub readable: bool,
    pub streaming: bool,
}

impl TextureInfo {
    fn encode(&self) -> Vec<u8> {
        let numbers = [
            self.size.0,
            self.size.1,
            u32::from(self.mipmaps),
            u32::from(self.srgb),
            self.filter,
            self.wrap[0] as u32,
            self.wrap[1] as u32,
            self.aniso as u32,
            self.mip_bias.to_bits(),
            u32::from(self.readable),
            u32::from(self.streaming),
        ];
        numbers.map(u32::to_le_bytes).concat()
    }
}

/// What a tool can ask of the avatar's project.
pub trait Assets {
    /// GUIDs and paths of every asset with content.
    fn list(&self) -> Vec<(&str, &str)>;
    fn content(&self, guid: &str) -> Cow<'_, [u8]>;
    fn meta(&self, guid: &str) -> Cow<'_, [u8]>;
    fn texture_info(&self, guid: &str) -> TextureInfo;
    /// An asset's mesh as `import::mesh_cache` encodes it; empty when it has none.
    fn mesh(&self, guid: &str) -> Vec<u8>;
    /// The RGBA pixels of an imported texture, bottom row first; empty when it can't be read.
    fn texture_pixels(&self, guid: &str) -> Vec<u8>;
    /// Does what tools need a graphics card for: a command in JSON after its length, then bytes.
    fn graphics(&self, command: &[u8]) -> Result<Vec<u8>, String>;
}

/// An asset a tool made or changed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Changed {
    pub guid: String,
    pub path: String,
    pub data: Vec<u8>,
    /// The `.meta` file of a new asset.
    pub meta: Option<String>,
}

#[derive(Debug, Default)]
pub struct Outcome {
    pub changed: Vec<Changed>,
    /// What went wrong, tool by tool; the others still did their work.
    pub failures: Vec<String>,
    /// What the tools and the worker said on the way.
    pub log: Vec<String>,
}

#[derive(Serialize)]
struct Job<'a> {
    prefab: &'a str,
    assets: Vec<Entry<'a>>,
    tools: &'a [PathBuf],
    cache: &'a Path,
    applied: &'a [&'a str],
}

/// A package's `package.json`.
#[derive(Deserialize)]
struct Manifest {
    name: String,
}

#[derive(Serialize)]
struct Entry<'a> {
    guid: &'a str,
    path: &'a str,
}

#[derive(Deserialize)]
struct Report {
    changed: Vec<ChangedEntry>,
    failures: Vec<String>,
    log: Vec<String>,
}

#[derive(Deserialize)]
struct ChangedEntry {
    guid: String,
    path: String,
    size: usize,
    meta: Option<String>,
}

/// The worker that belongs to this program, if it was built.
pub fn find_worker() -> Option<PathBuf> {
    let named = std::env::var_os(WORKER_VARIABLE).map(PathBuf::from);
    let exe = std::env::current_exe().ok()?;
    let folder = exe.parent()?;
    let beside = [folder.join(FOLDER).join(WORKER), folder.join(WORKER)];
    named.into_iter().chain(beside).find(|p| p.is_file())
}

impl Host {
    /// A host for these folders of tools; `None` when there are none or no worker was built.
    pub fn new(tools: Vec<PathBuf>, cache: PathBuf) -> Option<Self> {
        let worker = find_worker().filter(|_| !tools.is_empty())?;
        Some(Host {
            worker,
            tools,
            cache,
        })
    }

    /// Names of the packages in the tool folders. The worker finds them the same way.
    pub fn packages(&self) -> Vec<String> {
        let name = |folder: &Path| {
            let manifest = std::fs::read(folder.join("package.json")).ok()?;
            let manifest: Manifest = serde_json::from_slice(&manifest).ok()?;
            Some(manifest.name)
        };
        let mut found = Vec::new();
        for folder in &self.tools {
            if let Some(own) = name(folder) {
                found.push(own);
                continue;
            }
            let of_project = folder.join("Packages");
            let holder = if of_project.is_dir() {
                &of_project
            } else {
                folder
            };
            let inside = std::fs::read_dir(holder).into_iter().flatten().flatten();
            found.extend(inside.filter_map(|e| name(&e.path())));
        }
        found
    }

    /// Runs every tool that wants to see an avatar before it is built on the prefab `prefab`, but
    /// for the packages `applied` already.
    pub fn run(
        &self,
        prefab: &str,
        assets: &dyn Assets,
        applied: &[&str],
    ) -> Result<Outcome, String> {
        let mut child = self
            .start()
            .map_err(|e| format!("starting .NET (is it installed?): {e}"))?;
        let done = Arc::new(AtomicBool::new(false));
        let input = child.stdin.take().expect("piped");
        let output = child.stdout.take().expect("piped");
        let errors = child.stderr.take().expect("piped");
        let watch = watch(child, done.clone());
        // Left unread, a full pipe would stop the worker.
        let errors = std::thread::spawn(move || beginning(errors));

        let job = Job {
            prefab,
            assets: assets
                .list()
                .into_iter()
                .map(|(guid, path)| Entry { guid, path })
                .collect(),
            tools: &self.tools,
            cache: &self.cache,
            applied,
        };
        let talked = talk(BufReader::new(output), BufWriter::new(input), &job, assets);
        done.store(true, Ordering::Relaxed);
        let ran_out = watch.join().unwrap_or(false);
        let said = errors.join().unwrap_or_default();
        if let (Some(file), Ok(outcome)) = (std::env::var_os(LOG_VARIABLE), &talked) {
            let text = [&outcome.failures[..], &outcome.log[..]]
                .concat()
                .join("\n");
            std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(&file)
                .and_then(|mut log| writeln!(log, "{text}"))
                .map_err(|e| format!("{}: {e}", file.display()))?;
        }
        talked.map_err(|e| match (ran_out, said.is_empty()) {
            (true, _) => format!(
                "the tools took longer than {} minutes",
                TIME_LIMIT.as_secs() / 60
            ),
            (false, true) => format!("the tools stopped: {e}"),
            (false, false) => format!("the tools stopped: {said}"),
        })
    }

    fn start(&self) -> io::Result<Child> {
        let mut command = Command::new("dotnet");
        command
            .arg(&self.worker)
            .env("DOTNET_GCHeapHardLimit", HEAP_LIMIT)
            .env("DOTNET_CLI_TELEMETRY_OPTOUT", "1")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            const BELOW_NORMAL_PRIORITY_CLASS: u32 = 0x0000_4000;
            command.creation_flags(CREATE_NO_WINDOW | BELOW_NORMAL_PRIORITY_CLASS);
        }
        command.spawn()
    }
}

/// Ends the worker when it is done or its time is up; tells whether that was it.
fn watch(mut child: Child, done: Arc<AtomicBool>) -> std::thread::JoinHandle<bool> {
    std::thread::spawn(move || {
        let start = Instant::now();
        while !done.load(Ordering::Relaxed) && start.elapsed() < TIME_LIMIT {
            std::thread::sleep(Duration::from_millis(20));
        }
        let ran_out = !done.load(Ordering::Relaxed);
        let _ = child.kill();
        let _ = child.wait();
        ran_out
    })
}

/// The start of what a crashing worker prints, which has the reason.
fn beginning(errors: impl Read) -> String {
    const KEPT: usize = 2000;
    let mut text = Vec::new();
    let mut errors = errors;
    let mut chunk = [0; 4096];
    while let Ok(n @ 1..) = errors.read(&mut chunk) {
        let room = KEPT - text.len();
        text.extend_from_slice(&chunk[..n.min(room)]);
    }
    String::from_utf8_lossy(&text).trim().to_string()
}

fn talk(
    mut from: impl Read,
    mut to: impl Write,
    job: &Job<'_>,
    assets: &dyn Assets,
) -> io::Result<Outcome> {
    write_frame(&mut to, &serde_json::to_vec(job)?)?;
    loop {
        let mut ask = [0];
        from.read_exact(&mut ask)?;
        let body = read_frame(&mut from)?;
        let guid = || {
            std::str::from_utf8(&body).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))
        };
        match ask[0] {
            1 => write_frame(&mut to, &assets.content(guid()?))?,
            2 => write_frame(&mut to, &assets.meta(guid()?))?,
            3 => write_frame(&mut to, &assets.texture_info(guid()?).encode())?,
            4 => return finish(&mut from, serde_json::from_slice(&body)?),
            5 => write_frame(&mut to, &assets.mesh(guid()?))?,
            6 => write_frame(&mut to, &assets.texture_pixels(guid()?))?,
            7 => {
                let mut answer = vec![1];
                match assets.graphics(&body) {
                    Ok(made) => answer.extend(made),
                    Err(why) => answer = [&[0], why.as_bytes()].concat(),
                }
                write_frame(&mut to, &answer)?;
            }
            other => {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!("unknown question {other}"),
                ));
            }
        }
    }
}

fn finish(from: &mut impl Read, report: Report) -> io::Result<Outcome> {
    let mut changed = Vec::with_capacity(report.changed.len());
    for c in report.changed {
        changed.push(Changed {
            data: read_bytes(from, c.size)?,
            guid: c.guid,
            path: c.path,
            meta: c.meta,
        });
    }
    Ok(Outcome {
        changed,
        failures: report.failures,
        log: report.log,
    })
}

fn write_frame(to: &mut impl Write, body: &[u8]) -> io::Result<()> {
    let length = u32::try_from(body.len())
        .ok()
        .filter(|&n| n as usize <= MAX_FRAME);
    let length =
        length.ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "asset too large"))?;
    to.write_all(&length.to_le_bytes())?;
    to.write_all(body)?;
    to.flush()
}

fn read_frame(from: &mut impl Read) -> io::Result<Vec<u8>> {
    let mut length = [0; 4];
    from.read_exact(&mut length)?;
    read_bytes(from, u32::from_le_bytes(length) as usize)
}

fn read_bytes(from: &mut impl Read, length: usize) -> io::Result<Vec<u8>> {
    if length > MAX_FRAME {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "frame too large",
        ));
    }
    let mut body = vec![0; length];
    from.read_exact(&mut body)?;
    Ok(body)
}
