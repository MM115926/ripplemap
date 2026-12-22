//! Asks each language's own compiler who uses what. It takes seconds or minutes, so it runs beside the
//! map, only in the projects it was turned on for, and only when their code changed since the last time.
//!
//! A file is trusted to its last check while its text is the same. The ones that changed since are read,
//! as without a compiler, until the next check ends.

use std::collections::{HashMap, HashSet};
use std::fmt::Write as _;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use crate::live::{stamp, Live, Source, Stamp};

/// How a program that ends after each answer runs a check that outlives it: its own arguments before
/// `check`. Without it the check runs in a thread.
pub static LAUNCH: OnceLock<Vec<String>> = OnceLock::new();

const LONGEST: Duration = Duration::from_secs(15 * 60);

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Tool {
    CSharp,
    Script,
    Rust,
    Python,
}

pub const TOOLS: [Tool; 4] = [Tool::CSharp, Tool::Script, Tool::Rust, Tool::Python];

impl Tool {
    pub fn name(self) -> &'static str {
        match self {
            Tool::CSharp => "C#",
            Tool::Script => "TypeScript",
            Tool::Rust => "Rust",
            Tool::Python => "Python",
        }
    }

    fn code(self, path: &str) -> bool {
        let end = path.rsplit('.').next().unwrap_or("");
        match self {
            Tool::CSharp => end == "cs",
            Tool::Script => matches!(end, "ts" | "tsx" | "mts" | "cts" | "js" | "jsx" | "mjs"),
            Tool::Rust => end == "rs",
            Tool::Python => matches!(end, "py" | "pyw"),
        }
    }

    /// The files that say how the code is compiled.
    fn plan(self, path: &str) -> bool {
        let name = path.rsplit('/').next().unwrap_or("");
        match self {
            Tool::CSharp => name.ends_with(".csproj") || name.ends_with(".props") || name.ends_with(".targets") || name == "global.json",
            Tool::Script => name.starts_with("tsconfig") || name == "package.json",
            Tool::Rust => name == "Cargo.toml" || name == "Cargo.lock",
            Tool::Python => false,
        }
    }

    /// What it is started with in this project; nothing when the project has no such thing.
    fn starts(self, root: &Path, files: &[&str]) -> Vec<PathBuf> {
        let named = |name: &str| files.iter().filter(|f| f.rsplit('/').next() == Some(name)).map(|f| root.join(f)).collect::<Vec<_>>();
        match self {
            Tool::CSharp => files.iter().filter(|f| f.ends_with(".csproj")).map(|f| root.join(f)).collect(),
            Tool::Script => named("tsconfig.json").into_iter().filter(|c| typescript(c).is_some()).collect(),
            Tool::Rust => {
                let mut made: Vec<PathBuf> = named("Cargo.toml").into_iter().filter_map(|c| Some(c.parent()?.to_owned())).collect();
                made.sort();
                // The packages inside another one are its own
                let all = made.clone();
                made.retain(|m| !all.iter().any(|o| o != m && m.starts_with(o)));
                made
            }
            Tool::Python => files.iter().filter(|f| self.code(f)).map(|f| root.join(f)).collect(),
        }
    }
}

/// The TypeScript a project has installed.
fn typescript(config: &Path) -> Option<PathBuf> {
    config.ancestors().skip(1).map(|f| f.join("node_modules/typescript/lib/typescript.js")).find(|f| f.is_file())
}

/// What the compiler said the last time.
#[derive(Default)]
pub struct Proof {
    fingerprint: u64,
    pub seconds: f32,
    pub error: String,
    /// The text each file had, and whether it had no errors: then nothing is missing from it
    pub files: HashMap<String, (u64, bool)>,
    /// (from, line, name, to)
    pub uses: Vec<(String, u32, String, String)>,
}

/// The same in every version and on every machine, unlike the standard one.
pub fn hash(text: &str) -> u64 {
    text.bytes().fold(0xcbf2_9ce4_8422_2325, |h, b| (h ^ b as u64).wrapping_mul(0x0100_0000_01b3))
}

fn home() -> PathBuf {
    let set = |name: &str| std::env::var_os(name).filter(|v| !v.is_empty()).map(PathBuf::from);
    set("RIPPLEMAP_HOME").unwrap_or_else(|| {
        set("LOCALAPPDATA").or_else(|| set("XDG_CACHE_HOME")).or_else(|| set("HOME").map(|h| h.join(".cache")))
            .unwrap_or_else(std::env::temp_dir).join("ripplemap")
    })
}

/// Windows' long form confuses most programs.
fn plain(path: &Path) -> PathBuf {
    let text = path.to_string_lossy();
    text.strip_prefix(r"\\?\").filter(|t| !t.starts_with("UNC")).map_or_else(|| path.to_owned(), PathBuf::from)
}

/// Where what is known of a project is kept. Nothing is written in the project itself.
fn place(root: &Path) -> PathBuf {
    let root = plain(root);
    let name = root.file_name().map_or("disk".into(), |n| n.to_string_lossy().into_owned());
    let whole = root.to_string_lossy().replace('\\', "/");
    let whole = if cfg!(windows) { whole.to_lowercase() } else { whole };
    home().join("projects").join(format!("{name}-{:016x}", hash(whole.trim_end_matches('/'))))
}

/// Turns the check on or off for a project.
pub fn choose(root: &Path, on: bool) -> Result<(), String> {
    let folder = place(root);
    std::fs::create_dir_all(&folder).and_then(|_| std::fs::write(folder.join("choice"), if on { "on" } else { "off" }))
        .map_err(|e| format!("{}: {e}", folder.display()))
}

/// The checks of one folder of a map.
pub struct Checks {
    pub prefix: String,
    root: PathBuf,
    folder: PathBuf,
    /// What the user said, if they were asked
    pub choice: Option<bool>,
    pub running: bool,
    pub proofs: [Option<Arc<Proof>>; 4],
    stamps: [Stamp; 6],
}

impl Checks {
    pub fn new(prefix: &str, root: &Path) -> Checks {
        Checks { prefix: prefix.to_owned(), root: root.to_owned(), folder: place(root), choice: None, running: false,
                 proofs: Default::default(), stamps: [(None, 0); 6] }
    }

    /// True when there is something new: another choice, or a check that ended.
    pub fn reload(&mut self) -> bool {
        let mut news = false;
        let names = ["choice".to_owned(), "busy".to_owned()].into_iter().chain(TOOLS.iter().map(|t| format!("{t:?}")));
        for (n, name) in names.enumerate() {
            let path = self.folder.join(name);
            let now = stamp(&path);
            if now == self.stamps[n] {
                continue;
            }
            self.stamps[n] = now;
            news = true;
            match n {
                0 => self.choice = std::fs::read_to_string(&path).ok().map(|t| t.trim() == "on"),
                1 => self.running = busy(&path),
                _ => self.proofs[n - 2] = std::fs::read_to_string(&path).ok().and_then(|t| parse(&t)).map(Arc::new),
            }
        }
        news
    }

    fn own<'a>(&'a self, sources: &'a [Source]) -> impl Iterator<Item = (&'a str, &'a Source)> {
        sources.iter().filter_map(|s| Some((s.0.strip_prefix(self.prefix.as_str())?, s)))
    }

    fn fingerprint(&self, tool: Tool, sources: &[Source]) -> u64 {
        self.own(sources).filter(|(path, _)| tool.code(path) || tool.plan(path)).fold(1, |sum: u64, (path, source)| {
            // The ones that are not read (Cargo.lock) are told apart by when they were written
            let told = if source.2.is_empty() { format!("{:?}", source.1) } else { String::new() };
            (sum ^ hash(path) ^ hash(&source.2).rotate_left(17) ^ hash(&told).rotate_left(31)).wrapping_mul(0x0100_0000_01b3)
        })
    }

    /// The languages of this folder that can be checked.
    pub fn tools(&self, sources: &[Source]) -> Vec<Tool> {
        let files: Vec<&str> = self.own(sources).map(|f| f.0).collect();
        TOOLS.into_iter().filter(|t| !t.starts(&self.root, &files).is_empty()).collect()
    }

    fn stale(&self, sources: &[Source]) -> Vec<Tool> {
        self.tools(sources).into_iter().filter(|&t| {
            self.proofs[t as usize].as_ref().is_none_or(|p| p.fingerprint != self.fingerprint(t, sources))
        }).collect()
    }

    /// Starts a check beside this program if the code is not the one that was checked.
    pub fn keep_up(&mut self, sources: &[Source]) {
        if self.choice != Some(true) || busy(&self.folder.join("busy")) || self.stale(sources).is_empty() {
            return;
        }
        self.running = true;
        launch(&self.root);
    }

    pub fn note(&self, sources: &[Source]) -> String {
        if self.choice != Some(true) {
            return String::new();
        }
        let mut parts = Vec::new();
        for tool in self.tools(sources) {
            parts.push(match &self.proofs[tool as usize] {
                None => format!("{} not checked yet", tool.name()),
                Some(p) if !p.error.is_empty() => format!("{} could not be checked: {}", tool.name(), p.error),
                Some(p) => {
                    let changed = self.own(sources).filter(|(path, s)| tool.code(path)
                        && p.files.get(*path).is_some_and(|f| f.0 != hash(&s.2))).count();
                    let wrong = p.files.values().filter(|f| !f.1).count();
                    format!("{} checked: {} files in {:.0} s{}{}", tool.name(), p.files.len(), p.seconds.max(1.0),
                            if wrong > 0 && matches!(tool, Tool::CSharp | Tool::Script) { format!(", {wrong} with errors") } else { String::new() },
                            if changed > 0 { format!(", {changed} changed since") } else { String::new() })
                }
            });
        }
        if self.running {
            parts.push("checking now".into());
        }
        parts.join("; ")
    }
}

fn parse(text: &str) -> Option<Proof> {
    let mut rows = text.lines();
    let mut first = rows.next()?.split('\t');
    if first.next()? != "ripplemap 1" {
        return None;
    }
    let mut proof = Proof { fingerprint: first.next()?.parse().ok()?, seconds: first.next()?.parse().ok()?,
                            error: first.next()?.to_owned(), ..Default::default() };
    let mut names: Vec<&str> = Vec::new();
    for row in rows {
        let cells: Vec<&str> = row.split('\t').collect();
        match cells.as_slice() {
            ["f", text, clean, path] => {
                names.push(path);
                proof.files.insert(path.to_string(), (text.parse().ok()?, *clean == "1"));
            }
            ["u", from, line, name, to] => {
                let at = |n: &str| names.get(n.parse::<usize>().ok()?).map(|p| p.to_string());
                proof.uses.push((at(from)?, line.parse().ok()?, name.to_string(), at(to)?));
            }
            _ => return None,
        }
    }
    Some(proof)
}

fn write(path: &Path, proof: &Proof) -> std::io::Result<()> {
    let mut names: Vec<&String> = proof.files.keys().collect();
    names.sort();
    let at: HashMap<&str, usize> = names.iter().enumerate().map(|(n, p)| (p.as_str(), n)).collect();
    let mut text = format!("ripplemap 1\t{}\t{}\t{}\n", proof.fingerprint, proof.seconds, proof.error.replace(['\t', '\n', '\r'], " "));
    for name in &names {
        let (hash, clean) = proof.files[*name];
        let _ = writeln!(text, "f\t{hash}\t{}\t{name}", clean as u8);
    }
    for (from, line, name, to) in &proof.uses {
        if let (Some(from), Some(to)) = (at.get(from.as_str()), at.get(to.as_str())) {
            let _ = writeln!(text, "u\t{from}\t{line}\t{}\t{to}", name.replace(['\t', '\n', '\r'], " "));
        }
    }
    // Whoever reads it sees the old one or the new one, never half
    let half = path.with_extension("new");
    std::fs::write(&half, text)?;
    std::fs::rename(half, path)
}

fn busy(path: &Path) -> bool {
    // One that stopped halfway does not block the next ones for ever
    std::fs::metadata(path).and_then(|d| d.modified()).is_ok_and(|at| at.elapsed().is_ok_and(|t| t < LONGEST + Duration::from_secs(60)))
}

fn launch(root: &Path) {
    let Some(before) = LAUNCH.get() else {
        let root = root.to_owned();
        std::thread::spawn(move || run(&root));
        return;
    };
    let Ok(own) = std::env::current_exe() else { return };
    let mut command = Command::new(own);
    command.args(before).arg("-C").arg(root).args(["check", "quietly"]).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    hide(&mut command);
    #[cfg(windows)]
    keep_output();
    let _ = command.spawn();
}

fn hide(command: &mut Command) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000); // no console window
    }
    #[cfg(not(windows))]
    let _ = command;
}

/// Whoever reads this program's output waits until nobody holds it, and on Windows a child would.
#[cfg(windows)]
fn keep_output() {
    use std::os::windows::io::AsRawHandle;
    extern "system" {
        fn SetHandleInformation(handle: *mut std::ffi::c_void, mask: u32, flags: u32) -> i32;
    }
    for handle in [std::io::stdout().as_raw_handle(), std::io::stderr().as_raw_handle(), std::io::stdin().as_raw_handle()] {
        // SAFETY: they are this process's own handles, and a missing one only makes the call fail
        unsafe { SetHandleInformation(handle.cast(), 1, 0) };
    }
}

struct Lock(PathBuf);

impl Lock {
    fn take(folder: &Path) -> Option<Lock> {
        let path = folder.join("busy");
        if path.exists() && !busy(&path) {
            let _ = std::fs::remove_file(&path);
        }
        std::fs::create_dir_all(folder).ok()?;
        std::fs::OpenOptions::new().write(true).create_new(true).open(&path).ok().map(|_| Lock(path))
    }
}

impl Drop for Lock {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

/// Checks what changed since the last time and waits for it.
pub fn run(root: &Path) -> Result<(), String> {
    let mut checks = Checks::new("", root);
    let Some(_lock) = Lock::take(&checks.folder) else { return Err("It is already being checked".into()) };
    // What changes while it is checked is checked again, but not for ever
    for _ in 0..3 {
        let mut live = Live::read_only(root);
        live.refresh()?;
        // Someone may be halfway through several files
        loop {
            std::thread::sleep(Duration::from_millis(1200));
            if !live.refresh()? {
                break;
            }
        }
        checks.reload();
        let stale = checks.stale(live.sources());
        if stale.is_empty() {
            break;
        }
        for tool in stale {
            let start = Instant::now();
            let fingerprint = checks.fingerprint(tool, live.sources());
            let temp = checks.folder.join("temp");
            let _ = std::fs::remove_dir_all(&temp);
            std::fs::create_dir_all(&temp).map_err(|e| e.to_string())?;
            let files: Vec<&str> = checks.own(live.sources()).map(|f| f.0).collect();
            let told = ask(tool, &tool.starts(root, &files), &plain(root), &temp);
            let _ = std::fs::remove_dir_all(&temp);
            let proof = match told {
                Ok(told) => understand(&told, root, live.sources(), fingerprint, start),
                // What was known still holds for the files that did not change
                Err(error) => {
                    let old = checks.proofs[tool as usize].as_deref();
                    Proof { fingerprint, seconds: start.elapsed().as_secs_f32(), error: error.trim().chars().take(400).collect(),
                            files: old.map_or_else(HashMap::new, |o| o.files.clone()), uses: old.map_or_else(Vec::new, |o| o.uses.clone()) }
                }
            };
            write(&checks.folder.join(format!("{tool:?}")), &proof).map_err(|e| e.to_string())?;
        }
    }
    Ok(())
}

/// The lines of the helpers, with the paths and the texts of the map.
fn understand(told: &str, root: &Path, sources: &[Source], fingerprint: u64, start: Instant) -> Proof {
    let clean = |path: &str| path.replace('\\', "/").trim_start_matches("//?/").to_lowercase();
    let base = clean(&root.to_string_lossy()).trim_end_matches('/').to_owned() + "/";
    let known: HashMap<String, &Source> = sources.iter().map(|s| (s.0.to_lowercase(), s)).collect();
    let find = |path: &str| known.get(clean(path).strip_prefix(&base)?).copied();
    let mut proof = Proof { fingerprint, ..Default::default() };
    let mut from: Option<&Source> = None;
    let mut seen = HashSet::new();
    for row in told.lines() {
        match row.split('\t').collect::<Vec<_>>().as_slice() {
            ["f", clean, path] => {
                from = find(path);
                if let Some(from) = from {
                    proof.files.insert(from.0.clone(), (hash(&from.2), *clean == "1"));
                }
            }
            ["u", line, name, to] => {
                if let (Some(from), Some(to), Ok(line)) = (from, find(to), line.parse()) {
                    if from.0 != to.0 && seen.insert((&from.0, *name, &to.0)) {
                        proof.uses.push((from.0.clone(), line, name.to_string(), to.0.clone()));
                    }
                }
            }
            _ => {}
        }
    }
    // Something used can be out of what was checked: a script without types, a file of another project
    for n in 0..proof.uses.len() {
        let to = proof.uses[n].3.clone();
        proof.files.entry(to).or_insert((0, false));
    }
    proof.seconds = start.elapsed().as_secs_f32();
    proof
}

fn ask(tool: Tool, starts: &[PathBuf], root: &Path, temp: &Path) -> Result<String, String> {
    let starts: Vec<PathBuf> = starts.iter().map(|s| plain(s)).collect();
    match tool {
        Tool::CSharp => {
            let (compiler, helper) = csharp()?;
            let mut command = Command::new("dotnet");
            command.arg(helper).arg(compiler).arg(temp).args(starts);
            finish(command, root, "", "the .NET SDK")
        }
        Tool::Script => {
            let mut command = Command::new("node");
            command.arg(helper("check.js", include_str!("helpers/check.js"))?);
            for config in starts {
                if let Some(typescript) = typescript(&config) {
                    command.arg(typescript).arg(config);
                }
            }
            finish(command, root, "", "Node.js")
        }
        Tool::Python => {
            let mut command = Command::new(if cfg!(windows) { "python" } else { "python3" });
            command.arg(helper("check.py", include_str!("helpers/check.py"))?).arg(root);
            let list: Vec<String> = starts.iter().map(|s| s.to_string_lossy().into_owned()).collect();
            finish(command, root, &list.join("\n"), "Python")
        }
        Tool::Rust => {
            let mut told = String::new();
            for (n, package) in starts.iter().enumerate() {
                let index = temp.join(format!("{n}.scip"));
                let mut command = Command::new("rust-analyzer");
                command.arg("scip").arg(package).arg("--output").arg(&index);
                finish(command, package, "", "rust-analyzer (rustup component add rust-analyzer)")?;
                told += &scip(&std::fs::read(&index).map_err(|e| format!("rust-analyzer: {e}"))?, package);
            }
            Ok(told)
        }
    }
}

/// Runs a helper to its end and returns what it printed.
fn finish(mut command: Command, folder: &Path, input: &str, needs: &str) -> Result<String, String> {
    command.current_dir(folder).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
    hide(&mut command);
    let mut child = command.spawn().map_err(|e| if e.kind() == std::io::ErrorKind::NotFound { format!("it needs {needs}") } else { e.to_string() })?;
    let mut stdin = child.stdin.take();
    let input = input.to_owned();
    std::thread::spawn(move || stdin.as_mut().map(|s| s.write_all(input.as_bytes())));
    fn all(mut from: impl Read + Send + 'static) -> std::thread::JoinHandle<Vec<u8>> {
        std::thread::spawn(move || {
            let mut text = Vec::new();
            let _ = from.read_to_end(&mut text);
            text
        })
    }
    let (out, err) = (all(child.stdout.take().unwrap()), all(child.stderr.take().unwrap()));
    let start = Instant::now();
    let status = loop {
        if let Some(status) = child.try_wait().map_err(|e| e.to_string())? {
            break status;
        }
        if start.elapsed() > LONGEST {
            let _ = child.kill();
            return Err("it took more than 15 minutes".into());
        }
        std::thread::sleep(Duration::from_millis(50));
    };
    let text = |t: std::thread::JoinHandle<Vec<u8>>| String::from_utf8_lossy(&t.join().unwrap_or_default()).into_owned();
    if status.success() {
        return Ok(text(out));
    }
    let wrong = text(err);
    let wrong: Vec<&str> = wrong.lines().filter(|l| !l.trim().is_empty()).collect();
    // The reason is in the last lines
    Err(if wrong.is_empty() { format!("it ended with {status}") } else { wrong[wrong.len().saturating_sub(3)..].join(" ") })
}

fn tools(name: &str, source: &str) -> PathBuf {
    home().join("tools").join(format!("{name}-{:016x}", hash(source)))
}

fn helper(name: &str, source: &str) -> Result<PathBuf, String> {
    let path = tools(name, source).join(name);
    if std::fs::read_to_string(&path).ok().as_deref() != Some(source) {
        path.parent().map_or(Ok(()), std::fs::create_dir_all).and_then(|_| std::fs::write(&path, source)).map_err(|e| e.to_string())?;
    }
    Ok(path)
}

/// The folder of the SDK's compiler, and the helper, compiled with it the first time.
fn csharp() -> Result<(PathBuf, PathBuf), String> {
    let here = home();
    std::fs::create_dir_all(&here).map_err(|e| e.to_string())?;
    let mut list = Command::new("dotnet");
    list.arg("--list-sdks");
    let list = finish(list, &here, "", "the .NET SDK")?;
    // 9.0.316 [C:\Program Files\dotnet\sdk]
    let (version, sdks) = list.lines().rev().find_map(|l| l.trim_end().trim_end_matches(']').split_once(" ["))
        .ok_or("it needs the .NET SDK")?;
    let compiler = Path::new(sdks).join(version).join("Roslyn/bincore");
    let major = version.split('.').next().unwrap_or("");
    let number = |name: &str| name.split(['.', '-']).filter_map(|p| p.parse().ok()).collect::<Vec<u32>>();
    let runtime = std::fs::read_dir(Path::new(sdks).with_file_name("shared").join("Microsoft.NETCore.App")).map_err(|e| e.to_string())?
        .flatten().map(|e| e.path()).filter(|p| p.file_name().is_some_and(|n| n.to_string_lossy().split('.').next() == Some(major)))
        .max_by_key(|p| number(&p.file_name().unwrap().to_string_lossy())).ok_or(format!("it needs the .NET {major} runtime"))?;
    let source = include_str!("helpers/check.cs");
    let folder = tools(&format!("check.cs-{version}"), source);
    let made = folder.join("Check.dll");
    if made.is_file() && folder.join("Check.runtimeconfig.json").is_file() {
        return Ok((compiler, made));
    }
    let code = helper("check.cs", source)?;
    std::fs::create_dir_all(&folder).map_err(|e| e.to_string())?;
    let mut options = format!("-nologo -utf8output -preferreduilang:en -nostdlib -optimize -langversion:latest -out:\"{}\"\n\"{}\"\n", made.display(), code.display());
    let libraries = std::fs::read_dir(&runtime).map_err(|e| e.to_string())?.flatten().map(|e| e.path()).filter(|p| {
        let name = p.file_name().unwrap_or_default().to_string_lossy().into_owned();
        name.ends_with(".dll") && !name.contains(".Native.") && (name.starts_with("System") || name == "netstandard.dll" || name == "mscorlib.dll")
    });
    for library in libraries.chain(["Microsoft.CodeAnalysis.dll", "Microsoft.CodeAnalysis.CSharp.dll"].map(|n| compiler.join(n))) {
        let _ = writeln!(options, "-r:\"{}\"", library.display());
    }
    let answers = folder.join("check.rsp");
    std::fs::write(&answers, options).map_err(|e| e.to_string())?;
    let mut compile = Command::new("dotnet");
    compile.arg(compiler.join("csc.dll")).arg("-noconfig").arg(format!("@{}", answers.display()));
    finish(compile, &folder, "", "the .NET SDK").map_err(|e| format!("the helper could not be compiled: {e}"))?;
    std::fs::write(folder.join("Check.runtimeconfig.json"),
                   format!("{{\"runtimeOptions\":{{\"framework\":{{\"name\":\"Microsoft.NETCore.App\",\"version\":\"{major}.0.0\"}}}}}}"))
        .map_err(|e| e.to_string())?;
    Ok((compiler, made))
}

/// One field of a protobuf message: its number, and a whole number or some bytes.
fn field<'a>(data: &mut &'a [u8]) -> Option<(u64, u64, &'a [u8])> {
    fn number(data: &mut &[u8]) -> Option<u64> {
        let mut value = 0;
        for shift in (0..64).step_by(7) {
            let (&byte, rest) = data.split_first()?;
            *data = rest;
            value |= ((byte & 127) as u64) << shift;
            if byte < 128 {
                return Some(value);
            }
        }
        None
    }
    let key = number(data)?;
    let size = match key & 7 {
        0 => return Some((key >> 3, number(data)?, &[])),
        1 => 8,
        2 => number(data)? as usize,
        5 => 4,
        _ => return None,
    };
    let bytes = data.get(..size)?;
    *data = &data[size..];
    Some((key >> 3, 0, bytes))
}

/// The lines of the helpers from an index in SCIP (https://github.com/sourcegraph/scip).
fn scip(index: &[u8], base: &Path) -> String {
    struct Document<'a> {
        path: &'a str,
        /// (line, symbol, whether it is defined there)
        words: Vec<(u32, &'a str, bool)>,
    }
    let mut documents = Vec::new();
    let mut data = index;
    while let Some((n, _, mut bytes)) = field(&mut data) {
        if n != 2 {
            continue;
        }
        let mut document = Document { path: "", words: Vec::new() };
        while let Some((n, _, mut bytes)) = field(&mut bytes) {
            match n {
                1 => document.path = std::str::from_utf8(bytes).unwrap_or(""),
                2 => {
                    let (mut line, mut symbol, mut roles) = (0, "", 0);
                    while let Some((n, value, mut inside)) = field(&mut bytes) {
                        match n {
                            // [line, column, …], packed: the first number is read as if it were a key's
                            1 => {
                                let mut shift = 0;
                                while let Some((&byte, rest)) = inside.split_first() {
                                    line |= ((byte & 127) as u32) << shift;
                                    shift += 7;
                                    inside = if byte < 128 || shift > 28 { &[] } else { rest };
                                }
                            }
                            2 => symbol = std::str::from_utf8(inside).unwrap_or(""),
                            3 => roles = value,
                            _ => {}
                        }
                    }
                    if !symbol.is_empty() && !symbol.starts_with("local ") {
                        document.words.push((line + 1, symbol, roles & 1 == 1));
                    }
                }
                _ => {}
            }
        }
        documents.push(document);
    }
    // Where each one is defined; nowhere when several files do, such as the main of each program.
    // Modules are left to the reading: every `crate::` names the root of the package
    let mut home: HashMap<&str, Option<&str>> = HashMap::new();
    for document in &documents {
        for (_, symbol, _) in document.words.iter().filter(|w| w.2 && !w.1.ends_with('/')) {
            let kept = home.entry(symbol).or_insert(Some(document.path));
            *kept = kept.filter(|p| *p == document.path);
        }
    }
    let full = |path: &str| base.join(path).to_string_lossy().into_owned();
    let mut told = String::new();
    for document in &documents {
        let _ = writeln!(told, "f\t0\t{}", full(document.path));
        for (line, symbol, _) in document.words.iter().filter(|w| !w.2) {
            if let Some(to) = home.get(symbol).copied().flatten().filter(|to| *to != document.path) {
                let _ = writeln!(told, "u\t{line}\t{}\t{}", last(symbol), full(to));
            }
        }
    }
    told
}

/// rust-analyzer cargo app 1.0.0 store/impl#[Store]load(). → load
fn last(symbol: &str) -> &str {
    let bare = symbol.trim_end_matches(['.', '#', '!', '(', ')', ']', ':']);
    bare.rsplit(|c: char| !(c.is_alphanumeric() || c == '_')).next().unwrap_or(bare)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bytes(number: u8, inside: &[u8]) -> Vec<u8> {
        [&[number << 3 | 2, inside.len() as u8], inside].concat()
    }

    #[test]
    fn an_index_becomes_links() {
        let word = |line: u8, symbol: &str, defined: bool| {
            bytes(2, &[bytes(1, &[line, 0, 4]), bytes(2, symbol.as_bytes()), vec![3 << 3, defined as u8]].concat())
        };
        let symbol = "rust-analyzer cargo app 1.0.0 store/impl#[Store]load().";
        let store = [bytes(1, b"src/store.rs"), word(4, symbol, true), word(5, "local 1", true)].concat();
        let main = [bytes(1, b"src/main.rs"), word(9, symbol, false), word(9, "local 1", false)].concat();
        let index = [bytes(1, b"xx"), bytes(2, &store), bytes(2, &main)].concat();
        let told = scip(&index, Path::new("/p")).replace('\\', "/");
        assert_eq!(told, "f\t0\t/p/src/store.rs\nf\t0\t/p/src/main.rs\nu\t10\tload\t/p/src/store.rs\n");
        assert_eq!(scip(&index[..index.len() / 2], Path::new("/p")).matches('u').count(), 0, "a cut index is not a crash");
        let twice = [&index[..], &bytes(2, &[bytes(1, b"tests/other.rs"), word(1, symbol, true)].concat())].concat();
        assert!(!scip(&twice, Path::new("/p")).contains("u\t"), "defined in two files: it cannot tell which");
    }

    #[test]
    fn a_proof_is_kept_and_read_back() {
        let folder = std::env::temp_dir().join(format!("ripplemap-proof-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let path = folder.join("CSharp");
        let proof = Proof { fingerprint: 7, seconds: 1.5, error: "two\nlines".into(),
                            files: [("a.cs".into(), (1, true)), ("b.cs".into(), (2, false))].into(),
                            uses: vec![("a.cs".into(), 3, "Go".into(), "b.cs".into())] };
        write(&path, &proof).unwrap();
        let back = parse(&std::fs::read_to_string(&path).unwrap()).unwrap();
        std::fs::remove_dir_all(&folder).unwrap();
        assert_eq!((back.fingerprint, back.error.as_str(), &back.files, &back.uses), (7, "two lines", &proof.files, &proof.uses));
        assert!(parse("something else\n").is_none() && parse("").is_none());
    }

    #[test]
    fn the_compiler_corrects_what_was_read_until_the_file_changes() {
        let base = std::env::temp_dir().join(format!("ripplemap-check-{}", std::process::id()));
        std::env::set_var("RIPPLEMAP_HOME", base.join("home"));
        let root = base.join("project");
        std::fs::create_dir_all(&root).unwrap();
        let write = |name: &str, text: &str| std::fs::write(root.join(name), text).unwrap();
        write("app.csproj", "<Project/>");
        // By its text it uses Tool.cs; the compiler knows that this ToolKit is another one, and that Go is in Base.cs
        write("Main.cs", "class Main { ToolKit kit; void M() { kit.Go(); } }\n");
        write("Tool.cs", "public class ToolKit { }\n");
        write("Base.cs", "public class Base { public void Go() { } }\n");
        let links = |live: &Live| live.map().edges.iter().map(|e| {
            let map = live.map();
            format!("{} > {}", map.files[e.from].path, map.files[e.to].path)
        }).collect::<Vec<_>>();
        let mut live = Live::new(&root, Vec::new(), false);
        live.refresh().unwrap();
        assert_eq!(live.map().compiler.offer, ["C#"], "it asks before the first time");
        assert_eq!(links(&live), ["Main.cs > Tool.cs"]);

        // As if it were already being checked, so that the test does not start a real one
        let checks = Checks::new("", &root);
        let _lock = Lock::take(&checks.folder).unwrap();
        assert!(Lock::take(&checks.folder).is_none(), "one at a time");
        live.check(true).unwrap();
        let full = |name: &str| root.join(name).display().to_string();
        let told = format!("f\t1\t{}\nu\t1\tGo\t{}\nf\t1\t{}\nf\t1\t{}\n", full("Main.cs"), full("Base.cs"), full("Base.cs"), full("Tool.cs"));
        let mark = checks.fingerprint(Tool::CSharp, live.sources());
        write_proof(&checks, &understand(&told, &root, live.sources(), mark, Instant::now()));
        assert!(live.refresh().unwrap());
        assert_eq!(links(&live), ["Main.cs > Base.cs"]);
        let map = live.map();
        assert!(map.compiler.offer.is_empty() && map.compiler.on && map.compiler.note.starts_with("C# checked: 3 files"), "{}", map.compiler.note);
        assert!(map.impact(map.find("Base.cs").unwrap(), None).unwrap().contains("Checked by the compiler"));
        assert!(checks_stale(&root, &live).is_empty(), "it is not compiled again while nothing changes");

        write("notes.md", "Not code\n");
        live.refresh().unwrap();
        assert!(checks_stale(&root, &live).is_empty(), "nor when something else changes");
        write("Main.cs", "class Main { ToolKit kit = new ToolKit(); }\n");
        live.refresh().unwrap();
        assert_eq!(links(&live), ["Main.cs > Tool.cs"], "what changed is read until the next check");
        assert_eq!(checks_stale(&root, &live), [Tool::CSharp]);
        assert!(live.map().compiler.note.contains("1 changed since"));

        live.check(false).unwrap();
        live.refresh().unwrap();
        assert!(!live.map().compiler.on && live.map().compiler.offer.is_empty(), "a no is remembered");
        std::fs::remove_dir_all(&base).unwrap();
    }

    fn write_proof(checks: &Checks, proof: &Proof) {
        write(&checks.folder.join("CSharp"), proof).unwrap();
    }

    fn checks_stale(root: &Path, live: &Live) -> Vec<Tool> {
        let mut checks = Checks::new("", root);
        checks.reload();
        checks.stale(live.sources())
    }
}
