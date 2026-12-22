//! The same answers as data, and the formats they can be written in.

use std::collections::{BTreeMap, HashMap};
use std::fmt::Write;

use serde_json::{json, Value};

use crate::map::{Edge, Join, Map};

pub const FORMATS: [&str; 7] = ["text", "json", "yaml", "markdown", "csv", "mermaid", "dot"];

/// One question about the project.
#[derive(Clone, Debug)]
pub enum Ask {
    /// What the project, or one folder of it, is about
    Summary(Option<String>),
    /// Every folder and file, of the project or of one folder
    Overview(Option<String>),
    /// One file and only what touches it
    File(String),
    Impact(String, Option<String>),
    Brief(String),
    Find(String),
    Path(String, String),
    /// Every link, or those of one file or folder
    Links(Option<String>),
}

/// How much each language, or each part of the project, adds up to.
pub(crate) struct Part {
    pub name: String,
    pub files: usize,
    pub lines: u64,
}

impl Map {
    pub fn answer(&self, ask: &Ask, format: &str) -> Result<String, String> {
        let format = match format.trim().to_ascii_lowercase().as_str() {
            "" | "txt" => "text".to_owned(),
            "md" => "markdown".to_owned(),
            "yml" => "yaml".to_owned(),
            other => other.to_owned(),
        };
        match format.as_str() {
            "text" => self.text(ask),
            "json" => serde_json::to_string_pretty(&self.data(ask)?).map_err(|e| e.to_string()),
            "yaml" => {
                let mut out = String::new();
                yaml(&self.data(ask)?, 0, &mut out);
                Ok(out.trim_end().to_owned())
            }
            "markdown" => Ok(markdown(&self.data(ask)?)),
            "csv" => Ok(csv(&self.data(ask)?)),
            "mermaid" => Ok(self.mermaid(&self.links(ask)?)),
            "dot" => Ok(self.dot(&self.links(ask)?)),
            other => Err(format!("{other} is not a format: {}", FORMATS.join(", "))),
        }
    }

    fn text(&self, ask: &Ask) -> Result<String, String> {
        Ok(match ask {
            Ask::Summary(part) => self.summary(&self.within(part)?),
            Ask::Overview(part) => self.overview(&self.within(part)?, 9000),
            Ask::File(file) => self.card(self.find(file)?),
            Ask::Impact(file, name) => self.impact(self.find(file)?, name.as_deref())?,
            Ask::Brief(file) => self.brief(self.find(file)?),
            Ask::Find(text) => self.search(text),
            Ask::Path(a, b) => self.path(self.find(a)?, self.find(b)?),
            Ask::Links(_) => {
                let mut text = String::new();
                for &e in &self.links(ask)? {
                    let edge = &self.edges[e];
                    let _ = writeln!(text, "{} -> {}  [{}] {}", self.files[edge.from].path, self.files[edge.to].path,
                                     edge.join.name(), Map::names(edge, 6));
                }
                text.trim_end().to_owned()
            }
        })
    }

    pub fn data(&self, ask: &Ask) -> Result<Value, String> {
        let path = |f: usize| &self.files[f].path;
        Ok(match ask {
            Ask::Summary(part) => {
                let part = &self.within(part)?;
                let whole = part.is_empty();
                let inside = || self.files.iter().filter(|f| f.path.starts_with(part.as_str()));
                json!({
                "project": self.name(), "folder": part, "about": if whole { &self.intro } else { "" }, "files": inside().count(),
                "kinds": self.kinds(part).into_iter().map(|(kind, files)| json!({"kind": kind, "files": files})).collect::<Vec<_>>(),
                "languages": self.languages(part).iter().map(|p| json!({"language": p.name, "files": p.files, "lines": p.lines})).collect::<Vec<_>>(),
                "starts_at": self.starts(part).into_iter().map(path).collect::<Vec<_>>(),
                "parts": self.parts(part).iter().map(|(p, uses)| json!({"folder": p.name, "files": p.files, "lines": p.lines, "uses": uses})).collect::<Vec<_>>(),
                "most_used": self.most_used(part, 10).into_iter().map(|f| json!({"file": path(f), "used_by": self.using(f),
                    "about": self.files[f].about})).collect::<Vec<_>>(),
                "packages": if whole { self.packages.as_slice() } else { &[] }, "tests": inside().filter(|f| f.test && f.code).count(),
                "compiler": if whole { &self.compiler.note } else { "" },
                "recent": self.recent.iter().map(|(day, title)| json!({"day": day, "change": title})).collect::<Vec<_>>(),
                })
            }
            Ask::Overview(part) => json!({"project": self.name(), "files": self.inside(&self.within(part)?).map(|f| {
                let file = &self.files[f];
                json!({"file": file.path, "language": file.language, "lines": file.lines, "used_by": self.using(f), "about": file.about})
            }).collect::<Vec<_>>()}),
            Ask::File(file) => self.file_data(self.find(file)?),
            Ask::Impact(file, None) => {
                let file = self.find(file)?;
                let mut data = self.file_data(file);
                let reached = self.reached(file);
                let list = |test: bool| reached.iter().filter(|r| self.files[r.0].test == test)
                    .map(|&(f, steps, through)| json!({"file": path(f), "steps": steps, "through": path(through)})).collect::<Vec<_>>();
                data["reached"] = json!(list(false));
                data["tests"] = json!(list(true));
                data["changes_with"] = self.companions(file).into_iter()
                    .map(|(f, n)| json!({"file": path(f), "commits": n})).collect();
                data
            }
            Ask::Impact(file, Some(name)) => {
                let file = self.find(file)?;
                self.impact(file, Some(name))?; // says what is wrong with the name
                json!({"file": path(file), "name": name, "line": self.files[file].defs.iter().find(|d| d.0 == *name).map(|d| d.1),
                       "used_by": self.used[file].iter().filter_map(|&e| {
                           let edge = &self.edges[e];
                           let line = edge.names.iter().find(|n| n.0 == *name)?.1;
                           Some(json!({"file": path(edge.from), "line": line}))
                       }).collect::<Vec<_>>()})
            }
            Ask::Brief(file) => {
                let file = self.find(file)?;
                json!({"file": path(file), "brief": self.brief(file)})
            }
            Ask::Find(text) => json!({"text": text, "found": self.matches(text).into_iter().map(|(f, def)| match def {
                None => json!({"file": path(f), "used_by": self.using(f)}),
                Some((name, line, users)) => json!({"file": path(f), "name": name, "line": line, "used_by": users}),
            }).collect::<Vec<_>>()}),
            Ask::Path(a, b) => json!({"steps": self.steps(self.find(a)?, self.find(b)?).iter().map(|&e| self.edge_data(e)).collect::<Vec<_>>()}),
            Ask::Links(_) => json!({"links": self.links(ask)?.into_iter().map(|e| self.edge_data(e)).collect::<Vec<_>>()}),
        })
    }

    fn edge_data(&self, e: usize) -> Value {
        let edge = &self.edges[e];
        json!({"from": self.files[edge.from].path, "to": self.files[edge.to].path, "how": edge.join.name(), "names": names(edge)})
    }

    fn file_data(&self, file: usize) -> Value {
        let own = &self.files[file];
        let side = |list: &[usize], incoming: bool, notes: bool| list.iter().map(|&e| &self.edges[e])
            .filter(|e| (e.join == Join::Note) == notes)
            .map(|e| json!({"file": self.files[if incoming { e.from } else { e.to }].path, "how": e.join.name(), "names": names(e)}))
            .collect::<Vec<_>>();
        json!({
            "file": own.path, "language": own.language, "lines": own.lines, "about": own.about, "test": own.test, "proved": own.proved,
            "defines": own.defs.iter().map(|(name, line)| json!({"name": name, "line": line, "used_by": self.users(file, name)})).collect::<Vec<_>>(),
            "uses": side(&self.uses[file], false, false), "used_by": side(&self.used[file], true, false),
            "notes": side(&self.used[file], true, true),
        })
    }

    pub(crate) fn name(&self) -> String {
        self.roots.iter().map(|r| r.1.file_name().map_or(String::new(), |n| n.to_string_lossy().into_owned()))
            .collect::<Vec<_>>().join(" + ")
    }

    fn within(&self, part: &Option<String>) -> Result<String, String> {
        part.as_deref().map_or(Ok(String::new()), |p| self.folder(p))
    }

    /// The files whose path starts like this.
    pub(crate) fn inside<'a>(&'a self, part: &'a str) -> impl Iterator<Item = usize> + 'a {
        (0..self.files.len()).filter(move |&f| self.files[f].path.starts_with(part))
    }

    /// What there is besides code, by its ending.
    pub(crate) fn kinds(&self, part: &str) -> Vec<(String, usize)> {
        let mut found: BTreeMap<String, usize> = BTreeMap::new();
        for f in self.inside(part).filter(|&f| !self.files[f].code) {
            let name = self.files[f].path.rsplit('/').next().unwrap_or("");
            *found.entry(name.rsplit_once('.').map_or("no extension".into(), |n| n.1.to_lowercase())).or_default() += 1;
        }
        let mut kinds: Vec<_> = found.into_iter().collect();
        kinds.sort_by_key(|k| std::cmp::Reverse(k.1));
        kinds
    }

    pub(crate) fn languages(&self, part: &str) -> Vec<Part> {
        let mut found: BTreeMap<&str, (usize, u64)> = BTreeMap::new();
        for file in self.inside(part).map(|f| &self.files[f]).filter(|f| f.code) {
            let entry = found.entry(file.language).or_default();
            *entry = (entry.0 + 1, entry.1 + file.lines as u64);
        }
        let mut parts: Vec<Part> = found.into_iter().map(|(name, (files, lines))| Part { name: name.to_owned(), files, lines }).collect();
        parts.sort_by_key(|p| std::cmp::Reverse(p.lines));
        parts
    }

    /// The folders with code, biggest first, and which others each one uses.
    pub(crate) fn parts(&self, part: &str) -> Vec<(Part, Vec<String>)> {
        let folder = |f: usize| self.files[f].path.rsplit_once('/').map_or(".", |p| p.0);
        let mut found: BTreeMap<&str, (Part, Vec<String>)> = BTreeMap::new();
        for f in self.inside(part).filter(|&f| self.files[f].code) {
            let (part, uses) = found.entry(folder(f))
                .or_insert_with(|| (Part { name: folder(f).to_owned(), files: 0, lines: 0 }, Vec::new()));
            part.files += 1;
            part.lines += self.files[f].lines as u64;
            for &e in &self.uses[f] {
                let other = folder(self.edges[e].to);
                if other != folder(f) && self.files[self.edges[e].to].code && !uses.iter().any(|u| u == other) {
                    uses.push(other.to_owned());
                }
            }
        }
        let mut parts: Vec<_> = found.into_values().collect();
        parts.sort_by_key(|p| std::cmp::Reverse(p.0.lines));
        parts
    }

    /// Where the program starts: files with a starting name that no other code uses, or that define main.
    pub(crate) fn starts(&self, part: &str) -> Vec<usize> {
        let mut found: Vec<usize> = self.inside(part).filter(|&f| {
            let file = &self.files[f];
            let name = file.path.rsplit('/').next().unwrap_or("").to_ascii_lowercase();
            let stem = name.split('.').next().unwrap_or("");
            let begins = file.defs.iter().any(|d| d.0 == "main" || d.0 == "Main")
                && !matches!(file.language, "Python" | "JavaScript / TypeScript") && stem != "build";
            let used = self.used[f].iter().any(|&e| self.edges[e].join == Join::Code && !self.files[self.edges[e].from].test);
            !file.test && ((file.code && (begins || !used && matches!(stem, "main" | "__main__" | "index" | "app" | "cli" | "program" | "manage")))
                || name == "index.html" || name == "project.godot")
        }).collect();
        found.sort_by_key(|&f| (self.files[f].path.matches('/').count(), f));
        found.truncate(8);
        found
    }

    pub(crate) fn most_used(&self, part: &str, limit: usize) -> Vec<usize> {
        let mut order: Vec<usize> = self.inside(part).filter(|&f| self.files[f].code && self.using(f) > 0).collect();
        order.sort_by_key(|&f| (std::cmp::Reverse(self.using(f)), f));
        order.truncate(limit);
        order
    }

    /// The links to draw for a question.
    fn links(&self, ask: &Ask) -> Result<Vec<usize>, String> {
        let around = |file: &str| -> Result<Vec<usize>, String> {
            let file = self.find(file)?;
            Ok(self.uses[file].iter().chain(&self.used[file]).copied().collect())
        };
        match ask {
            Ask::File(file) | Ask::Brief(file) => around(file),
            Ask::Links(Some(place)) => around(place).or_else(|wrong| self.folder(place).map(|p| self.touching(&p)).map_err(|_| wrong)),
            Ask::Impact(file, _) => {
                let start = self.find(file)?;
                let mut inside: Vec<usize> = self.reached(start).into_iter().map(|r| r.0).collect();
                inside.push(start);
                Ok((0..self.edges.len()).filter(|&e| self.edges[e].join != Join::Note
                    && inside.contains(&self.edges[e].from) && inside.contains(&self.edges[e].to)).collect())
            }
            Ask::Path(a, b) => Ok(self.steps(self.find(a)?, self.find(b)?)),
            Ask::Find(_) => Err("What was found is a list, not a drawing: ask for it as text, json, yaml, markdown or csv".into()),
            Ask::Summary(part) | Ask::Overview(part) => Ok(self.touching(&self.within(part)?)),
            Ask::Links(None) => Ok(self.touching("")),
        }
    }

    /// The links with an end in a folder.
    fn touching(&self, part: &str) -> Vec<usize> {
        (0..self.edges.len()).filter(|&e| {
            let edge = &self.edges[e];
            edge.join != Join::Note && [edge.from, edge.to].iter().any(|&f| self.files[f].path.starts_with(part))
        }).collect()
    }

    fn numbered(&self, links: &[usize]) -> (Vec<usize>, HashMap<usize, usize>) {
        let mut files: Vec<usize> = links.iter().flat_map(|&e| [self.edges[e].from, self.edges[e].to]).collect();
        files.sort_unstable();
        files.dedup();
        let at = files.iter().enumerate().map(|(n, &f)| (f, n)).collect();
        (files, at)
    }

    fn mermaid(&self, links: &[usize]) -> String {
        let (files, at) = self.numbered(links);
        let mut text = "flowchart LR\n".to_owned();
        for (n, &f) in files.iter().enumerate() {
            let _ = writeln!(text, "  f{n}[\"{}\"]", self.files[f].path.replace('"', "#quot;"));
        }
        for &e in links {
            let edge = &self.edges[e];
            let arrow = if edge.join == Join::Code { "-->" } else { "-.->" };
            let _ = writeln!(text, "  f{} {arrow} f{}", at[&edge.from], at[&edge.to]);
        }
        text.trim_end().to_owned()
    }

    fn dot(&self, links: &[usize]) -> String {
        let (files, at) = self.numbered(links);
        let mut text = "digraph ripplemap {\n  rankdir=LR;\n  node [shape=box, style=rounded];\n".to_owned();
        for (n, &f) in files.iter().enumerate() {
            let _ = writeln!(text, "  f{n} [label={}];", json!(self.files[f].path));
        }
        for &e in links {
            let edge = &self.edges[e];
            let style = if edge.join == Join::Code { "" } else { " [style=dashed]" };
            let _ = writeln!(text, "  f{} -> f{}{style};", at[&edge.from], at[&edge.to]);
        }
        text + "}"
    }
}

fn names(edge: &Edge) -> Vec<Value> {
    edge.names.iter().map(|(name, line)| json!({"name": name, "line": line})).collect()
}

/// A value in one cell or one line.
fn flat(value: &Value) -> String {
    match value {
        Value::Null => String::new(),
        Value::String(text) => text.clone(),
        Value::Array(items) => items.iter().map(flat).collect::<Vec<_>>().join(", "),
        // {"name": "read", "line": 12} → read:12
        Value::Object(fields) => match (fields.get("name"), fields.get("line")) {
            (Some(name), Some(line)) if flat(name).is_empty() => format!("line {line}"),
            (Some(name), Some(line)) => format!("{}:{line}", flat(name)),
            _ => fields.values().map(flat).collect::<Vec<_>>().join(" "),
        },
        other => other.to_string(),
    }
}

fn yaml(value: &Value, depth: usize, out: &mut String) {
    let pad = "  ".repeat(depth);
    let empty = |v: &Value| v.as_array().is_some_and(Vec::is_empty) || v.as_object().is_some_and(|o| o.is_empty());
    match value {
        Value::Object(fields) => {
            for (key, item) in fields {
                if (item.is_array() || item.is_object()) && !empty(item) {
                    let _ = writeln!(out, "{pad}{key}:");
                    yaml(item, depth + 1, out);
                } else {
                    // A JSON text is also a YAML one, whatever it holds
                    let _ = writeln!(out, "{pad}{key}: {item}");
                }
            }
        }
        Value::Array(items) => {
            for item in items {
                if item.is_object() && !empty(item) {
                    let mut inside = String::new();
                    yaml(item, depth + 1, &mut inside);
                    let _ = write!(out, "{pad}- {}", inside.trim_start());
                } else {
                    let _ = writeln!(out, "{pad}- {item}");
                }
            }
        }
        other => {
            let _ = writeln!(out, "{pad}{other}");
        }
    }
}

fn columns(rows: &[Value]) -> Vec<&String> {
    let mut found: Vec<&String> = Vec::new();
    for key in rows.iter().filter_map(Value::as_object).flat_map(|r| r.keys()) {
        if !found.contains(&key) {
            found.push(key);
        }
    }
    found
}

fn title(key: &str) -> String {
    let text = key.replace('_', " ");
    text.chars().take(1).flat_map(char::to_uppercase).chain(text.chars().skip(1)).collect()
}

fn markdown(data: &Value) -> String {
    let mut text = String::new();
    let mut tables = String::new();
    let cell = |v: &Value| flat(v).replace('|', "\\|").replace('\n', " ");
    for (key, value) in data.as_object().into_iter().flatten() {
        match value.as_array() {
            Some(rows) if rows.iter().any(Value::is_object) => {
                let keys = columns(rows);
                let _ = writeln!(tables, "\n## {}\n\n| {} |\n|{}", title(key), keys.iter().map(|k| title(k)).collect::<Vec<_>>().join(" | "),
                                 " --- |".repeat(keys.len()));
                for row in rows {
                    let _ = writeln!(tables, "| {} |", keys.iter().map(|k| cell(&row[k.as_str()])).collect::<Vec<_>>().join(" | "));
                }
            }
            _ if flat(value).is_empty() => {}
            _ => {
                let _ = writeln!(text, "- **{}**: {}", title(key), flat(value));
            }
        }
    }
    (text + &tables).trim().to_owned()
}

/// Every list of the answer as rows of one table; which list each row is from goes first when there are several.
fn csv(data: &Value) -> String {
    let lists: Vec<(&String, &Vec<Value>)> = data.as_object().into_iter().flatten()
        .filter_map(|(k, v)| Some((k, v.as_array()?))).filter(|(_, v)| v.iter().any(Value::is_object)).collect();
    let quote = |text: String| if text.contains([',', '"', '\n', '\r']) { format!("\"{}\"", text.replace('"', "\"\"")) } else { text };
    let all: Vec<Value> = lists.iter().flat_map(|l| l.1.iter().cloned()).collect();
    let keys = columns(&all);
    let many = lists.len() > 1;
    if keys.is_empty() {
        let fields: Vec<(&String, &Value)> = data.as_object().into_iter().flatten().collect();
        return format!("{}\n{}", fields.iter().map(|f| f.0.clone()).collect::<Vec<_>>().join(","),
                       fields.iter().map(|f| quote(flat(f.1))).collect::<Vec<_>>().join(","));
    }
    let mut rows = vec![many.then(|| "list".to_owned()).into_iter().chain(keys.iter().map(|k| k.to_string())).collect::<Vec<_>>().join(",")];
    for (name, list) in lists {
        for row in list {
            rows.push(many.then(|| name.clone()).into_iter().chain(keys.iter().map(|k| quote(flat(&row[k.as_str()]))))
                .collect::<Vec<_>>().join(","));
        }
    }
    rows.join("\n")
}
