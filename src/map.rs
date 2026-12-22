//! The whole project: its files and what joins them.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;

use rayon::prelude::*;

use crate::check::{hash, Proof};
use crate::lex::Family;
use crate::live::{Source, Stamp};
use crate::read::{is_note, is_test, read, Facts, Import, Side};

/// From here on, a text that is not code is read by pieces and only the files it names are kept.
const BIG: u64 = 2_000_000;

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
pub enum Join {
    /// Imports it or uses names it defines
    Code,
    /// Asks a server address the other one answers
    Route,
    /// Names the file
    File,
    /// Written about in Markdown
    Note,
}

impl Join {
    pub fn name(self) -> &'static str {
        match self {
            Join::Code => "code",
            Join::Route => "route",
            Join::File => "file",
            Join::Note => "note",
        }
    }
}

pub struct File {
    pub path: String,
    pub lines: u32,
    pub about: String,
    pub test: bool,
    pub note: bool,
    pub code: bool,
    pub language: &'static str,
    pub defs: Vec<(String, u32)>,
    /// What it uses comes from the compiler, and it had no errors
    pub proved: bool,
}

/// How the compiler's check of a map is going.
#[derive(Default, Clone)]
pub struct Compiler {
    pub on: bool,
    pub running: bool,
    /// The languages it could check, while the user has not said yes or no
    pub offer: Vec<String>,
    pub note: String,
}

/// `from` needs `to`: a change in `to` can reach `from`.
pub struct Edge {
    pub from: usize,
    pub to: usize,
    pub join: Join,
    /// What it uses of it and the line in `from` where it first does
    pub names: Vec<(String, u32)>,
}

#[derive(Default)]
pub struct Map {
    pub roots: Roots,
    pub files: Vec<File>,
    pub edges: Vec<Edge>,
    /// Edges by the file that uses, and by the file that is used
    pub uses: Vec<Vec<usize>>,
    pub used: Vec<Vec<usize>>,
    /// Commits where two files changed at once
    pub together: HashMap<(usize, usize), u32>,
    pub commits: Vec<u32>,
    /// What the last commits say, newest first: (day, title)
    pub recent: Vec<(String, String)>,
    /// What the project says of itself, and the packages it asks for
    pub intro: String,
    pub packages: Vec<String>,
    pub compiler: Compiler,
}

/// Markdown kept outside the project that also belongs in the map: (name shown, file).
pub type Notes = Vec<(String, PathBuf)>;

/// The folders of the map: (what their files' paths start with, folder).
pub type Roots = Vec<(String, PathBuf)>;

impl Map {
    /// Reads and joins files already in memory. `proofs`: what the compilers said, with where their files are in the map.
    pub fn build(roots: &Roots, sources: &[Source], commits: &[String], proofs: &[(String, Arc<Proof>)]) -> Map {
        let facts: Vec<Facts> = sources.par_iter().map(|(path, _, source)| read(path, source)).collect();
        let paths: Vec<&str> = sources.iter().map(|s| s.0.as_str()).collect();
        let edges = Resolver::new(&paths, &facts, roots.first().filter(|_| roots.len() == 1).and_then(|r| package(&r.1))).edges();
        let mut map = Map { roots: roots.clone(), ..Default::default() };
        for (path, fact) in paths.iter().zip(&facts) {
            let mut seen = HashSet::new();
            map.files.push(File {
                path: path.to_string(), lines: fact.lines, about: fact.about.clone(), test: is_test(path), note: is_note(path),
                code: fact.family.is_some(), language: fact.family.map_or("", Family::name),
                defs: fact.defs.iter().filter(|d| seen.insert(d.0)).map(|(n, l)| (n.to_string(), *l)).collect(), proved: false,
            });
        }
        let edges = map.prove(edges, sources, proofs);
        map.uses = vec![Vec::new(); map.files.len()];
        map.used = vec![Vec::new(); map.files.len()];
        for (n, edge) in edges.iter().enumerate() {
            map.uses[edge.from].push(n);
            map.used[edge.to].push(n);
        }
        map.edges = edges;
        map.count(commits);
        let text = |name: &str| sources.iter().find(|s| s.0.eq_ignore_ascii_case(name)).map(|s| &*s.2);
        map.intro = ["README.md", "README.rst", "README.txt", "README"].iter().find_map(|n| text(n)).map(intro).unwrap_or_default();
        map.packages = sources.iter().filter(|s| s.0.matches('/').count() <= 1).flat_map(|s| packages(&s.0, &s.2)).collect();
        map.packages.sort();
        map.packages.dedup();
        map
    }

    /// Puts what the compilers know in the place of what was read, in the files that are still the same.
    fn prove(&mut self, mut edges: Vec<Edge>, sources: &[Source], proofs: &[(String, Arc<Proof>)]) -> Vec<Edge> {
        if proofs.is_empty() {
            return edges;
        }
        let at: HashMap<&str, usize> = sources.iter().enumerate().map(|(i, s)| (s.0.as_str(), i)).collect();
        let mut same = HashSet::new();
        let mut known = HashSet::new();
        let mut used: BTreeMap<(usize, usize), BTreeMap<String, u32>> = BTreeMap::new();
        for (prefix, proof) in proofs {
            let find = |path: &str| at.get(format!("{prefix}{path}").as_str()).copied();
            for (path, &(text, clean)) in &proof.files {
                let Some(i) = find(path) else { continue };
                known.insert(i);
                if hash(&sources[i].2) == text {
                    same.insert(i);
                    self.files[i].proved = clean;
                }
            }
            for (from, line, name, to) in &proof.uses {
                if let (Some(from), Some(to)) = (find(from).filter(|f| same.contains(f)), find(to)) {
                    let first = used.entry((from, to)).or_default().entry(name.clone()).or_insert(*line);
                    *first = (*first).min(*line);
                }
            }
        }
        edges.retain_mut(|edge| {
            let pair = (edge.from, edge.to);
            if edge.join == Join::File {
                return !used.contains_key(&pair);
            }
            if edge.join != Join::Code {
                return true;
            }
            if self.files[edge.from].proved {
                // A file that nobody has checked is still what was read
                return !known.contains(&edge.to);
            }
            // The compiler did not see all of it: what was read stays, and it adds the rest
            if let Some(names) = used.get_mut(&pair) {
                for (name, line) in edge.names.drain(..) {
                    names.entry(name).or_insert(line);
                }
                return false;
            }
            true
        });
        edges.extend(used.into_iter().map(|((from, to), mut names)| {
            if names.len() > 1 {
                names.remove("");
            }
            let mut names: Vec<(String, u32)> = names.into_iter().collect();
            names.sort_by_key(|n| n.1);
            Edge { from, to, join: Join::Code, names }
        }));
        edges.sort_by_key(|e| (e.from, e.to, e.join));
        edges
    }

    fn count(&mut self, commits: &[String]) {
        let at: HashMap<&str, usize> = self.files.iter().enumerate().map(|(i, f)| (f.path.as_str(), i)).collect();
        self.commits = vec![0; self.files.len()];
        self.recent = commits.iter().filter_map(|c| c.lines().next()?.split_once(' '))
            .take(5).map(|(day, title)| (day.to_owned(), title.to_owned())).collect();
        for commit in commits {
            let mut touched: Vec<usize> = commit.lines().filter_map(|l| at.get(l.trim()).copied()).collect();
            touched.sort_unstable();
            touched.dedup();
            // A commit that touches everything says nothing about any two files
            if touched.is_empty() || touched.len() > 20 {
                continue;
            }
            for (n, &a) in touched.iter().enumerate() {
                self.commits[a] += 1;
                for &b in &touched[n + 1..] {
                    *self.together.entry((a, b)).or_default() += 1;
                }
            }
        }
    }

    /// Finds a file by its path, the end of its path or its name.
    pub fn find(&self, wanted: &str) -> Result<usize, String> {
        let mut clean = wanted.trim().replace('\\', "/");
        for (prefix, root) in &self.roots {
            let root = root.to_string_lossy().replace('\\', "/");
            let root = root.trim_start_matches("//?/").trim_end_matches('/').to_lowercase() + "/";
            if clean.to_lowercase().starts_with(&root) {
                clean = format!("{prefix}{}", &clean[root.len()..]);
                break;
            }
        }
        let clean = clean.trim_start_matches("./").to_lowercase();
        let paths: Vec<String> = self.files.iter().map(|f| f.path.to_lowercase()).collect();
        if let Some(i) = paths.iter().position(|p| *p == clean) {
            return Ok(i);
        }
        let tail = format!("/{clean}");
        let mut found: Vec<usize> = (0..paths.len()).filter(|&i| paths[i].ends_with(&tail)).collect();
        if found.is_empty() {
            found = (0..paths.len()).filter(|&i| {
                let name = paths[i].rsplit('/').next().unwrap_or("");
                name.split('.').next() == Some(&clean)
            }).collect();
        }
        match found.as_slice() {
            [one] => Ok(*one),
            [] => {
                let near: Vec<&str> = self.files.iter().map(|f| f.path.as_str())
                    .filter(|p| !clean.is_empty() && p.to_lowercase().contains(clean.rsplit('/').next().unwrap_or(&clean))).take(5).collect();
                Err(format!("{wanted} is not in the map{}", if near.is_empty() { String::new() }
                            else { format!("; similar: {}", near.join(", ")) }))
            }
            many => Err(format!("{wanted} could be: {}", many.iter().take(8).map(|&i| self.files[i].path.as_str())
                                .collect::<Vec<_>>().join(", "))),
        }
    }

    /// A folder of the map, as its files' paths start. An empty text is all of it.
    pub fn folder(&self, wanted: &str) -> Result<String, String> {
        let mut clean = wanted.trim().replace('\\', "/");
        for (prefix, root) in &self.roots {
            let root = root.to_string_lossy().replace('\\', "/");
            let root = root.trim_start_matches("//?/").trim_end_matches('/').to_lowercase();
            if clean.trim_end_matches('/').to_lowercase() == root {
                return Ok(prefix.clone());
            }
            if clean.to_lowercase().starts_with(&format!("{root}/")) {
                clean = format!("{prefix}{}", &clean[root.len() + 1..]);
                break;
            }
        }
        let clean = clean.trim_start_matches("./").trim_matches('/').to_lowercase();
        if clean.is_empty() || clean == "." {
            return Ok(String::new());
        }
        let (start, inside) = (format!("{clean}/"), format!("/{clean}/"));
        let mut found: Vec<&str> = Vec::new();
        for file in &self.files {
            let lower = file.path.to_lowercase();
            if lower.starts_with(&start) {
                return Ok(file.path[..start.len()].to_owned());
            }
            if let Some(at) = lower.find(&inside) {
                let whole = &file.path[..at + inside.len()];
                if !found.contains(&whole) {
                    found.push(whole);
                }
            }
        }
        match found.as_slice() {
            [one] => Ok(one.to_string()),
            [] => Err(format!("{wanted} is not a folder of the map")),
            many => Err(format!("{wanted} could be: {}", many[..many.len().min(8)].join(", "))),
        }
    }

    /// The files that use this one, straight or through others: (file, steps, through).
    pub fn reached(&self, start: usize) -> Vec<(usize, u32, usize)> {
        let mut seen = HashSet::from([start]);
        let (mut found, mut next) = (Vec::new(), vec![start]);
        let mut steps = 0;
        while !next.is_empty() {
            steps += 1;
            let mut level = BTreeMap::new();
            for &file in &next {
                for &e in &self.used[file] {
                    let edge = &self.edges[e];
                    // What is written about a file does not break with it, nor passes the change on
                    if edge.join != Join::Note && seen.insert(edge.from) {
                        level.insert(edge.from, file);
                    }
                }
            }
            next = level.keys().copied().filter(|&f| !self.files[f].test).collect();
            found.extend(level.into_iter().map(|(file, through)| (file, steps, through)));
        }
        found
    }

    /// Files that change in the same commits as this one: (file, commits at once).
    pub fn companions(&self, file: usize) -> Vec<(usize, u32)> {
        let own = self.commits[file];
        let mut found: Vec<(usize, u32)> = self.together.iter()
            .filter_map(|(&(a, b), &n)| if a == file { Some((b, n)) } else if b == file { Some((a, n)) } else { None })
            .filter(|&(_, n)| n >= 3 && n * 2 >= own).collect();
        found.sort_by_key(|&(f, n)| (std::cmp::Reverse(n), f));
        found
    }
}

pub(crate) fn load(path: &Path, code: bool) -> String {
    match std::fs::metadata(path) {
        Ok(data) if !data.is_file() => return String::new(),
        Ok(data) if data.len() > BIG && !code => return sift(path).unwrap_or_default(),
        Ok(_) => {}
        Err(_) => return String::new(),
    }
    let bytes = std::fs::read(path).unwrap_or_default();
    if bytes[..bytes.len().min(1024)].contains(&0) {
        return String::new();
    }
    match String::from_utf8(bytes) {
        Ok(text) => text,
        Err(error) => String::from_utf8_lossy(error.as_bytes()).into_owned(),
    }
}

/// A big text with only the words that can be files, each one where it first appears, and its lines.
fn sift(path: &Path) -> std::io::Result<String> {
    let mut file = std::fs::File::open(path)?;
    let mut piece = vec![0; 1 << 20];
    let mut seen: HashSet<Vec<u8>> = HashSet::new();
    let (mut kept, mut word, mut first) = (Vec::new(), Vec::new(), true);
    let mut end = |word: &mut Vec<u8>, kept: &mut Vec<u8>| {
        let dot = word.iter().rposition(|&b| b == b'.').filter(|&d| d > 0 && word.get(d + 1).is_some_and(u8::is_ascii_alphabetic));
        // Longer than any path: data written as text
        if dot.is_some() && word.len() <= 300 && !seen.contains(word) {
            seen.insert(word.clone());
            kept.extend_from_slice(word);
            kept.push(b' ');
        }
        word.clear();
    };
    loop {
        let size = file.read(&mut piece)?;
        if size == 0 || (first && piece[..size.min(1024)].contains(&0)) {
            break;
        }
        first = false;
        for &byte in &piece[..size] {
            if byte.is_ascii_alphanumeric() || byte >= 128 || b"_-./\\@".contains(&byte) {
                if word.len() <= 300 {
                    word.push(byte);
                }
            } else if !word.is_empty() {
                end(&mut word, &mut kept);
            }
            if byte == b'\n' {
                kept.push(byte);
            }
        }
    }
    end(&mut word, &mut kept);
    Ok(String::from_utf8_lossy(&kept).into_owned())
}

/// Every file git would keep, with / between folders.
pub(crate) fn list(root: &Path) -> Vec<(String, Stamp)> {
    let found = std::sync::Mutex::new(Vec::new());
    let mut walk = ignore::WalkBuilder::new(root);
    walk.hidden(false).require_git(false).filter_entry(|entry| {
        let name = entry.file_name().to_string_lossy();
        // Hidden ones are the business of other programs, except those that run the project's own files
        if entry.depth() > 0 && name.starts_with('.') && !matches!(name.as_ref(), ".github" | ".gitlab-ci.yml" | ".circleci" | ".husky" | ".vscode") {
            return false;
        }
        !(entry.file_type().is_some_and(|t| t.is_dir())
            && matches!(name.as_ref(), "node_modules" | "target" | "__pycache__" | "venv" | "bin" | "obj" | "dist" | "build")
            && entry.depth() > 0 && generated(entry.path(), &name))
    });
    walk.build_parallel().run(|| Box::new(|entry| {
        if let Ok(entry) = entry {
            if entry.file_type().is_some_and(|t| t.is_file()) {
                if let Ok(path) = entry.path().strip_prefix(root) {
                    let stamp = entry.metadata().map_or((None, 0), |d| (d.modified().ok(), d.len()));
                    found.lock().unwrap().push((path.to_string_lossy().replace('\\', "/"), stamp));
                }
            }
        }
        ignore::WalkState::Continue
    }));
    let mut found = found.into_inner().unwrap();
    found.sort();
    found
}

/// Folders made by tools, even where no .gitignore says so. src/bin is code, bin/ beside a project is not.
fn generated(path: &Path, name: &str) -> bool {
    match name {
        "bin" | "obj" => std::fs::read_dir(path.parent().unwrap_or(path)).into_iter().flatten().flatten()
            .any(|e| e.file_name().to_string_lossy().ends_with(".csproj")),
        "dist" | "build" => path.parent().is_some_and(|p| p.join("package.json").is_file() || p.join("setup.py").is_file()
            || p.join("pyproject.toml").is_file() || p.join("build.gradle").is_file()),
        _ => true,
    }
}

/// The files of each of the last commits.
pub(crate) fn history(root: &Path, prefix: &str) -> Vec<String> {
    if !root.ancestors().any(|folder| folder.join(".git").exists()) {
        return Vec::new();
    }
    let mut git = Command::new("git");
    git.arg("-C").arg(root).args(["-c", "core.quotepath=off", "log", "-n", "400", "--no-merges", "--no-renames", "--relative",
                                  "--name-only", "--format=%x01%as %s"]).stdin(Stdio::null()).stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        git.creation_flags(0x0800_0000); // no console window
    }
    let Ok(output) = git.output() else { return Vec::new() };
    String::from_utf8_lossy(&output.stdout).split('\u{1}').filter(|c| !c.is_empty()).map(|commit| {
        // The first line is its day and title; the rest, files
        commit.lines().filter(|l| !l.is_empty()).enumerate()
            .map(|(n, l)| if n == 0 { l.to_owned() } else { format!("{prefix}{l}") }).collect::<Vec<_>>().join("\n")
    }).collect()
}

/// The first paragraph of a readme that is a sentence.
fn intro(readme: &str) -> String {
    let mut text = String::new();
    for row in readme.lines().map(str::trim) {
        let plain = row.starts_with(|c: char| c.is_alphanumeric() || c == '*' || c == '`' || c == '_') && !row.contains("](http");
        if plain && !row.starts_with("---") {
            text += if text.is_empty() { "" } else { " " };
            text += row;
        } else if text.len() > 30 {
            break;
        } else {
            text.clear();
        }
    }
    text.chars().take(500).collect()
}

/// The packages a manifest asks for.
fn packages(path: &str, text: &str) -> Vec<String> {
    let name = path.rsplit('/').next().unwrap_or("");
    let word = |l: &str| l.trim().split(|c: char| !(c.is_alphanumeric() || "-_.@/".contains(c))).next().unwrap_or("").to_owned();
    let mut found = Vec::new();
    match name {
        "package.json" => {
            let data: serde_json::Value = serde_json::from_str(text).unwrap_or_default();
            for group in ["dependencies", "devDependencies"] {
                found.extend(data[group].as_object().into_iter().flat_map(|g| g.keys().cloned()));
            }
        }
        "Cargo.toml" | "pubspec.yaml" => {
            let mut inside = false;
            for row in text.lines() {
                let header = if name == "Cargo.toml" { row.starts_with('[') } else { row.ends_with(':') && !row.starts_with(' ') };
                if header {
                    inside = row.contains("dependencies");
                } else if inside && !row.trim().is_empty() && !row.trim().starts_with('#') && !row.starts_with("    ") {
                    found.push(word(row));
                }
            }
        }
        "go.mod" => found.extend(text.lines().map(|l| l.trim().trim_start_matches("require ")).filter(|l| l.contains(" v")).map(word)),
        _ if name.starts_with("requirements") && name.ends_with(".txt") => {
            found.extend(text.lines().filter(|l| l.starts_with(|c: char| c.is_alphabetic())).map(word));
        }
        _ if name.ends_with(".csproj") => {
            found.extend(text.split("<PackageReference Include=\"").skip(1).map(|p| p.split('"').next().unwrap_or("").to_owned()));
        }
        _ => {}
    }
    found.retain(|p| !p.is_empty());
    found
}

fn package(root: &Path) -> Option<String> {
    let manifest = std::fs::read_to_string(root.join("Cargo.toml")).ok()?;
    let name = manifest.lines().find_map(|l| l.strip_prefix("name")?.trim_start().strip_prefix('='))?;
    Some(name.trim().trim_matches('"').replace('-', "_"))
}

struct Resolver<'a> {
    paths: &'a [&'a str],
    facts: &'a [Facts<'a>],
    at: HashMap<String, usize>,
    by_name: HashMap<String, Vec<usize>>,
    /// Who defines each name, by language
    owners: HashMap<(Family, &'a str), Vec<usize>>,
    answers: HashMap<&'a str, Vec<usize>>,
    /// The Rust package at the root, as its code calls it
    package: Option<String>,
}

/// Names so usual that finding one says nothing about where it comes from.
fn telling(name: &str) -> bool {
    name.len() >= 4 && (name.trim_matches('_').contains('_') || name.chars().skip(1).any(char::is_uppercase)
        || (name.len() >= 5 && name.starts_with(char::is_uppercase)))
}

fn folder(path: &str) -> &str {
    path.rsplit_once('/').map_or("", |p| p.0)
}

/// Joins a relative path to a folder. None when it leaves the project.
fn join(base: &str, path: &str) -> Option<String> {
    let mut parts: Vec<&str> = base.split('/').filter(|p| !p.is_empty()).collect();
    for part in path.split(['/', '\\']) {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop()?;
            }
            _ => parts.push(part),
        }
    }
    Some(parts.join("/"))
}

type Found = Vec<(usize, Join, Vec<(String, u32)>)>;

impl<'a> Resolver<'a> {
    fn new(paths: &'a [&'a str], facts: &'a [Facts<'a>], package: Option<String>) -> Self {
        let mut made = Resolver { paths, facts, at: HashMap::new(), by_name: HashMap::new(), owners: HashMap::new(),
                                  answers: HashMap::new(), package };
        for (i, path) in paths.iter().enumerate() {
            let lower = path.to_lowercase();
            made.by_name.entry(lower.rsplit('/').next().unwrap_or("").to_owned()).or_default().push(i);
            made.at.insert(lower, i);
            for (name, _) in &facts[i].defs {
                if let Some(family) = facts[i].family {
                    let owners = made.owners.entry((family, name)).or_default();
                    if owners.last() != Some(&i) {
                        owners.push(i);
                    }
                }
            }
            for (route, _, side) in &facts[i].routes {
                if *side == Side::Answers && !is_test(path) {
                    let files = made.answers.entry(route).or_default();
                    if files.last() != Some(&i) {
                        files.push(i);
                    }
                }
            }
        }
        made
    }

    fn edges(&self) -> Vec<Edge> {
        (0..self.paths.len()).into_par_iter().flat_map_iter(|from| {
            let mut joined: BTreeMap<(usize, Join), BTreeMap<String, u32>> = BTreeMap::new();
            for (to, join, names) in self.from(from) {
                if to == from || (is_test(self.paths[to]) && !is_test(self.paths[from]) && join == Join::Code) {
                    continue;
                }
                let kept = joined.entry((to, join)).or_default();
                for (name, line) in names {
                    let old = kept.entry(name).or_insert(line);
                    *old = line.min(*old);
                }
            }
            let code: HashSet<usize> = joined.keys().filter(|k| k.1 == Join::Code).map(|k| k.0).collect();
            joined.retain(|k, _| k.1 != Join::File || !code.contains(&k.0));
            joined.into_iter().map(move |((to, join), names)| {
                let mut names: Vec<(String, u32)> = names.into_iter().collect();
                names.sort_by_key(|n| n.1);
                Edge { from, to, join, names }
            }).collect::<Vec<_>>()
        }).collect()
    }

    fn from(&self, i: usize) -> Found {
        let facts = &self.facts[i];
        let path = self.paths[i];
        let mut found: Found = Vec::new();
        for import in &facts.imports {
            self.import(i, import, &mut found);
        }
        if let Some(family) = facts.family {
            let modules = family == Family::Js && facts.imports.iter().any(|m| m.quoted);
            if family != Family::Python && !modules {
                self.shared(i, family, &mut found);
            }
        }
        for (route, line, side) in &facts.routes {
            if *side != Side::Answers || is_test(path) {
                for &to in self.answers.get(route).into_iter().flatten() {
                    // Two parts of one program do not call each other through an address
                    if *side == Side::Appended && self.facts[to].family == facts.family && !is_test(path) {
                        continue;
                    }
                    found.push((to, Join::Route, vec![(route.to_string(), *line)]));
                }
            }
        }
        // What a header promises is written in the source beside it
        if let Some((stem, "h" | "hpp" | "hh" | "hxx")) = path.rsplit_once('.') {
            let name = stem.rsplit('/').next().unwrap_or(stem).to_lowercase();
            for end in ["c", "cpp", "cc", "cxx", "m", "mm"] {
                let same = self.by_name.get(&format!("{name}.{end}")).map_or(&[][..], |f| f);
                let beside = same.iter().find(|&&f| folder(self.paths[f]) == folder(path)).or(same.first().filter(|_| same.len() == 1));
                if let Some(&to) = beside {
                    found.push((to, Join::Code, vec![(String::new(), 1)]));
                    break;
                }
            }
        }
        let join = if is_note(path) { Join::Note } else { Join::File };
        for (name, line) in &facts.files {
            if let Some(to) = self.file(path, name) {
                found.push((to, join, vec![(String::new(), *line)]));
            }
        }
        for (link, line) in &facts.links {
            let named = self.file(path, link).or_else(|| self.file(path, &format!("{link}.md")));
            if let Some(to) = named {
                found.push((to, Join::Note, vec![(String::new(), *line)]));
            }
        }
        found
    }

    /// Names that only one file of the project defines and this one uses.
    fn shared(&self, i: usize, family: Family, found: &mut Found) {
        let facts = &self.facts[i];
        // Label or Width can also come from a library: they count beside a type of the same file
        let mut known = HashSet::new();
        let mut doubtful = Vec::new();
        for (name, (line, _)) in &facts.words {
            if !telling(name) {
                continue;
            }
            let Some(owners) = self.owners.get(&(family, *name)) else { continue };
            if owners.contains(&i) {
                continue;
            }
            let owner = match owners.as_slice() {
                [one] => Some(*one),
                // A class in several files belongs to the one named after it
                many => many.iter().copied().find(|&o| {
                    let file = self.paths[o].rsplit('/').next().unwrap_or("");
                    file.split('.').next() == Some(name) && file.matches('.').count() == 1
                }),
            };
            if let Some(owner) = owner {
                let used = (owner, Join::Code, vec![(name.to_string(), *line)]);
                if self.facts[owner].types.contains(name) {
                    known.insert(owner);
                    found.push(used);
                } else if name.trim_matches('_').contains('_') || name.chars().filter(|c| c.is_uppercase()).count()
                    > name.starts_with(char::is_uppercase) as usize {
                    found.push(used);
                } else {
                    doubtful.push(used);
                }
            }
        }
        found.extend(doubtful.into_iter().filter(|d| known.contains(&d.0)));
    }

    /// What `i` uses of a file it imports.
    fn taken(&self, i: usize, to: usize, alias: &str, line: u32) -> Vec<(String, u32)> {
        let (own, other) = (&self.facts[i], &self.facts[to]);
        let python = own.family == Some(Family::Python);
        let mut names: Vec<(String, u32)> = other.defs.iter().filter_map(|(name, _)| {
            if python {
                return own.dotted.get(&(alias, *name)).map(|l| (name.to_string(), *l));
            }
            own.words.get(name).map(|w| (name.to_string(), w.0))
        }).collect();
        names.sort();
        names.dedup();
        if names.is_empty() {
            names.push((String::new(), line));
        }
        names
    }

    fn import(&self, i: usize, import: &Import, found: &mut Found) {
        let path = self.paths[i];
        let mut add = |to: usize, names: Vec<(String, u32)>| found.push((to, Join::Code, names));
        match self.facts[i].family {
            Some(Family::Python) => {
                let mut base = folder(path);
                for _ in 1..import.up {
                    base = folder(base);
                }
                let whole = import.path.join("/");
                if let Some(to) = self.python(base, &whole, import.up > 0) {
                    add(to, self.taken(i, to, import.alias, import.line));
                } else if let Some((name, module)) = import.path.split_last() {
                    let module = module.join("/");
                    let to = if module.is_empty() && import.up > 0 { self.exact(&format!("{base}/__init__.py")) }
                             else { self.python(base, &module, import.up > 0) };
                    if let Some(to) = to {
                        let line = self.facts[i].words.get(import.alias).map_or(import.line, |w| w.0.max(import.line));
                        let mut names = if *name == "*" { self.taken(i, to, "", import.line) } else { vec![(name.to_string(), line)] };
                        // Methods of what it takes from there: names no other file defines
                        for (method, _) in &self.facts[to].defs {
                            if telling(method) && self.owners.get(&(Family::Python, *method)).is_some_and(|o| o.len() == 1) {
                                if let Some((line, false)) = self.facts[i].words.get(method) {
                                    names.push((method.to_string(), *line));
                                }
                            }
                        }
                        add(to, names);
                    }
                }
            }
            Some(Family::Js) => {
                let wanted = import.path[0];
                let base = if wanted.starts_with('.') { join(folder(path), wanted) }
                           else { wanted.strip_prefix("@/").or(wanted.strip_prefix("~/")).map(|w| format!("src/{w}")) };
                let Some(base) = base else { return };
                let stem = base.rsplit_once('.').filter(|s| matches!(s.1, "js" | "jsx" | "mjs")).map(|s| s.0);
                let ends = ["", ".ts", ".tsx", ".js", ".jsx", ".mjs", ".vue", ".svelte", ".d.ts", "/index.ts", "/index.tsx", "/index.js"];
                let to = ends.iter().find_map(|end| self.exact(&format!("{base}{end}")))
                    .or_else(|| stem.and_then(|s| self.exact(&format!("{s}.ts")).or_else(|| self.exact(&format!("{s}.tsx")))));
                if let Some(to) = to {
                    add(to, self.taken(i, to, "", import.line));
                }
            }
            Some(Family::Rust) => {
                if let Some((to, name)) = self.rust(path, &import.path) {
                    let mut names = self.taken(i, to, "", import.line);
                    let module = import.path.last().copied().unwrap_or("");
                    names.retain(|n| name == Some(n.0.as_str()) || telling(&n.0)
                        || self.facts[i].dotted.contains_key(&(module, n.0.as_str())));
                    if names.is_empty() {
                        names.push((String::new(), import.line));
                    }
                    if let Some(name) = name {
                        if !names.iter().any(|n| n.0 == name) {
                            names.push((name.to_owned(), import.line));
                        }
                    }
                    add(to, names);
                }
            }
            Some(Family::Java) => {
                // com.x.Thing, or a static member of it
                for keep in [import.path.len(), import.path.len().saturating_sub(1)] {
                    let Some(name) = import.path[..keep].last() else { continue };
                    let inside = import.path[..keep].join("/").to_lowercase();
                    let to = [".java", ".kt"].iter().flat_map(|end| self.by_name.get(&format!("{}{end}", name.to_lowercase())))
                        .flatten().copied().find(|&f| self.paths[f].to_lowercase().contains(&format!("{inside}.")));
                    if let Some(to) = to {
                        add(to, self.taken(i, to, "", import.line));
                        break;
                    }
                }
            }
            Some(Family::C) => {
                if let Some(to) = self.file(path, import.path[0]) {
                    add(to, self.taken(i, to, "", import.line));
                }
            }
            Some(family) if !import.path.is_empty() => {
                let written = import.path.join("/");
                let ends: &[&str] = match family {
                    Family::Ruby => &[".rb"],
                    Family::Lua => &[".lua", ".luau", "/init.lua"],
                    Family::Haskell => &[".hs"],
                    Family::Perl => &[".pm"],
                    _ => &[],
                };
                // require "game.player" and package:app/player.dart
                let dotted = written.replace('.', "/");
                let short = written.split_once(':').and_then(|p| p.1.split_once('/')).map_or(written.as_str(), |p| p.1);
                let to = self.file(path, short).filter(|_| short.contains('.')).or_else(|| ends.iter().find_map(|end| {
                    self.file(path, &format!("{written}{end}")).or_else(|| self.file(path, &format!("{dotted}{end}")))
                }));
                if let Some(to) = to {
                    let mut names = self.taken(i, to, "", import.line);
                    names.retain(|n| telling(&n.0));
                    if names.is_empty() {
                        names.push((String::new(), import.line));
                    }
                    add(to, names);
                }
            }
            _ => {}
        }
    }

    fn exact(&self, path: &str) -> Option<usize> {
        self.at.get(&path.trim_start_matches('/').to_lowercase()).copied()
    }

    fn python(&self, base: &str, module: &str, relative: bool) -> Option<usize> {
        if module.is_empty() {
            return None;
        }
        let ends = [".py", "/__init__.py", ".pyw"];
        let near = || ends.iter().find_map(|end| self.exact(&format!("{base}/{module}{end}")));
        if relative {
            return near();
        }
        // From this folder up: a program is run from its own, and a repository can hold several
        let mut up = base;
        let above = std::iter::from_fn(|| {
            let now = up;
            up = folder(up);
            Some(now)
        }).take(base.matches('/').count() + 2);
        for at in above {
            if let Some(to) = ends.iter().find_map(|end| self.exact(&format!("{at}/{module}{end}"))) {
                return Some(to);
            }
        }
        None.or_else(|| {
            // src/package/module.py, imported from the package down
            let tail = format!("/{}", module.to_lowercase());
            if !module.contains('/') {
                return ends.iter().find_map(|end| self.exact(&format!("src/{module}{end}")));
            }
            let name = tail.rsplit('/').next()?;
            self.by_name.get(&format!("{name}.py"))?.iter().copied()
                .find(|&f| self.paths[f].to_lowercase().ends_with(&format!("{tail}.py")))
        })
    }

    /// The file a Rust path leads to, and the name it takes from it.
    fn rust<'p>(&self, path: &str, parts: &[&'p str]) -> Option<(usize, Option<&'p str>)> {
        let name = path.rsplit('/').next()?;
        // Where the children of this file live
        let own = if matches!(name, "mod.rs" | "lib.rs" | "main.rs") { folder(path).to_owned() }
                  else { path.trim_end_matches(".rs").to_owned() };
        let (mut at, mut rest) = match *parts.first()? {
            "crate" => {
                let mut root = folder(path);
                while !root.is_empty() && self.exact(&format!("{root}/lib.rs")).is_none()
                    && self.exact(&format!("{root}/main.rs")).is_none() {
                    root = folder(root);
                }
                (root.to_owned(), &parts[1..])
            }
            "self" => (own, &parts[1..]),
            "super" => {
                let mut at = folder(&own).to_owned();
                let mut rest = &parts[1..];
                while rest.first() == Some(&"super") {
                    at = folder(&at).to_owned();
                    rest = &rest[1..];
                }
                (at, rest)
            }
            // Another package of the same repository, or this one's library
            package => {
                let lib = self.by_name.get("lib.rs")?.iter().copied().find(|&f| {
                    let home = folder(folder(self.paths[f]));
                    let home = if home.is_empty() { return self.package.as_deref() == Some(package) } else { home };
                    home.rsplit('/').next().is_some_and(|h| h.replace('-', "_") == package)
                })?;
                (folder(self.paths[lib]).to_owned(), &parts[1..])
            }
        };
        let mut file = None;
        while let Some(part) = rest.first() {
            let next = if at.is_empty() { part.to_string() } else { format!("{at}/{part}") };
            let Some(found) = self.exact(&format!("{next}.rs")).or_else(|| self.exact(&format!("{next}/mod.rs"))) else { break };
            file = Some(found);
            at = next;
            rest = &rest[1..];
        }
        let file = file.or_else(|| self.exact(&format!("{at}/lib.rs"))).or_else(|| self.exact(&format!("{at}/main.rs")))
            .or_else(|| self.exact(&format!("{at}.rs"))).or_else(|| self.exact(&format!("{at}/mod.rs")))?;
        Some((file, rest.first().copied()))
    }

    /// The file a text names: beside this one, from the project's folder, or the only one that ends like that.
    fn file(&self, from: &str, name: &str) -> Option<usize> {
        let name = name.trim_start_matches('@');
        let base = name.rsplit(['/', '\\']).next()?.to_lowercase();
        let same = self.by_name.get(&base)?;
        if let Some(to) = join(folder(from), name).and_then(|p| self.exact(&p)) {
            return Some(to);
        }
        let whole = join("", name.trim_start_matches(['.', '/', '\\']))?.to_lowercase();
        if let Some(to) = self.exact(&whole).filter(|_| whole.contains('/')) {
            return Some(to);
        }
        let usual = matches!(base.as_str(), "readme.md" | "index.html" | "index.js" | "main.py" | "main.rs" | "mod.rs" | "lib.rs"
            | "__init__.py" | "__main__.py" | "package.json" | "config.json" | "settings.json" | "cargo.toml" | "license.txt");
        if !whole.contains('/') {
            return same.first().copied().filter(|_| same.len() == 1 && !usual);
        }
        let tail = format!("/{whole}");
        let mut ends = same.iter().copied().filter(|&f| format!("/{}", self.paths[f].to_lowercase()).ends_with(&tail));
        ends.next().filter(|_| ends.next().is_none())
    }
}
