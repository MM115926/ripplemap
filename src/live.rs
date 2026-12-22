//! A map that keeps up with the disk. Looking for changes only lists the folder, so asking before
//! every answer is cheap; what did not change is not read again.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Instant, SystemTime};

use rayon::prelude::*;

use crate::lex::Family;
use crate::map::{history, list, load, Map, Notes, Roots};
use crate::read::is_text;

pub type Stamp = (Option<SystemTime>, u64);

pub struct Live {
    roots: Roots,
    notes: Notes,
    with_history: bool,
    sources: Vec<(String, Stamp, Arc<str>)>,
    commits: Vec<String>,
    head: Option<Option<SystemTime>>,
    map: Arc<Map>,
    /// Files that changed while it was looking, and when it noticed
    pub changed: HashMap<String, Instant>,
}

fn stamp(path: &Path) -> Stamp {
    std::fs::metadata(path).map_or((None, 0), |d| (d.modified().ok(), d.len()))
}

impl Live {
    /// `with_history` also reads which files change together, from git: about 50 ms more the first time.
    pub fn new(root: &Path, notes: Notes, with_history: bool) -> Live {
        Live::of(&[root.to_owned()], notes, with_history)
    }

    /// One map of several folders. Each one's files go under its name.
    pub fn of(folders: &[PathBuf], notes: Notes, with_history: bool) -> Live {
        let mut roots = Roots::new();
        for folder in folders {
            let name = folder.file_name().map_or("disk".to_owned(), |n| n.to_string_lossy().into_owned());
            let mut prefix = if folders.len() == 1 { String::new() } else { format!("{name}/") };
            let mut n = 2;
            while roots.iter().any(|r| r.0 == prefix) {
                prefix = format!("{name}-{n}/");
                n += 1;
            }
            roots.push((prefix, folder.clone()));
        }
        Live { roots, notes, with_history, sources: Vec::new(), commits: Vec::new(), head: None,
               map: Arc::default(), changed: HashMap::new() }
    }

    pub fn map(&self) -> Arc<Map> {
        self.map.clone()
    }

    /// Looks at the disk. True when the map is a new one.
    pub fn refresh(&mut self) -> Result<bool, String> {
        if let Some((_, gone)) = self.roots.iter().find(|r| !r.1.is_dir()) {
            return Err(format!("{} is not a folder", gone.display()));
        }
        let head = self.with_history.then(|| {
            self.roots.iter().filter_map(|r| r.1.ancestors().map(|f| f.join(".git")).find(|g| g.exists()))
                .filter_map(|g| stamp(&g.join("logs/HEAD")).0.or(stamp(&g).0)).max()
        });
        let commits = (head.is_some() && head != self.head).then(|| {
            let roots = self.roots.clone();
            std::thread::spawn(move || roots.iter().flat_map(|(prefix, root)| history(root, prefix)).collect())
        });
        let mut found: Vec<(String, Stamp, PathBuf)> = self.roots.iter().flat_map(|(prefix, root)| {
            list(root).into_iter().map(move |(path, stamp)| (format!("{prefix}{path}"), stamp, root.join(&path)))
        }).collect();
        found.sort();
        found.extend(self.notes.iter().filter(|n| n.1.is_file()).map(|(name, file)| (name.clone(), stamp(file), file.clone())));
        let first = self.head.is_none() && self.map.files.is_empty();
        let same = found.len() == self.sources.len()
            && found.iter().zip(&self.sources).all(|(new, old)| new.0 == old.0 && new.1 == old.1);
        if same && commits.is_none() && !first {
            return Ok(false);
        }
        if !same {
            let old: HashMap<&str, (&Stamp, &Arc<str>)> = self.sources.iter().map(|(p, s, t)| (p.as_str(), (s, t))).collect();
            let sources: Vec<(String, Stamp, Arc<str>)> = found.into_par_iter().map(|(path, stamp, full)| {
                let text = match old.get(path.as_str()) {
                    Some((before, text)) if **before == stamp => (*text).clone(),
                    _ if Family::of(&path).is_some() || is_text(&path) => load(&full).into(),
                    _ => "".into(),
                };
                (path, stamp, text)
            }).collect();
            if !first {
                for (path, stamp, _) in &sources {
                    if old.get(path.as_str()).is_none_or(|o| o.0 != stamp) {
                        self.changed.insert(path.clone(), Instant::now());
                    }
                }
            }
            self.sources = sources;
        }
        if let Some(commits) = commits {
            self.commits = commits.join().unwrap_or_default();
            self.head = head;
        }
        self.map = Arc::new(Map::build(&self.roots, &self.sources, &self.commits));
        Ok(true)
    }
}
