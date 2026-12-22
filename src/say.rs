//! The map in words: short, exact answers for a coding agent or a terminal.

use std::collections::{BTreeMap, VecDeque};
use std::fmt::Write;

use crate::map::{Edge, Join, Map};

impl Map {
    pub(crate) fn using(&self, file: usize) -> usize {
        self.used[file].iter().filter(|&&e| self.edges[e].join != Join::Note).count()
    }

    pub(crate) fn names(edge: &Edge, limit: usize) -> String {
        let named: Vec<String> = edge.names.iter().filter(|n| !n.0.is_empty()).map(|(n, l)| format!("{n}:{l}")).collect();
        if named.is_empty() {
            return edge.names.first().map_or(String::new(), |n| format!("line {}", n.1));
        }
        let more = named.len().saturating_sub(limit);
        named[..named.len().min(limit)].join(", ") + &if more > 0 { format!(" and {more} more") } else { String::new() }
    }

    /// The project, or one folder of it, at a glance: the files others lean on first.
    pub fn overview(&self, part: &str, limit: usize) -> String {
        let lines: u64 = self.inside(part).map(|f| &self.files[f]).filter(|f| f.code).map(|f| f.lines as u64).sum();
        let mut text = format!("{} files, {} lines of code. After each file: its lines, and ← how many files use it.\n",
                               self.inside(part).count(), lines);
        let mut folders: BTreeMap<&str, Vec<usize>> = BTreeMap::new();
        for i in self.inside(part) {
            folders.entry(self.files[i].path.rsplit_once('/').map_or("", |p| p.0)).or_default().push(i);
        }
        let mut order: Vec<_> = folders.into_iter().collect();
        order.sort_by_key(|(_, files)| std::cmp::Reverse(files.iter().map(|&f| self.using(f)).sum::<usize>()));
        for (n, (folder, mut files)) in order.iter().cloned().enumerate() {
            if text.len() > limit {
                let left: Vec<String> = order[n..].iter().map(|(f, files)| format!("{}/ ({})", f, files.len())).take(30).collect();
                let _ = write!(text, "\nMore folders: {}", left.join(", "));
                break;
            }
            files.sort_by_key(|&f| (std::cmp::Reverse(self.using(f)), !self.files[f].code, f));
            let _ = writeln!(text, "\n{}", if folder.is_empty() { "(top)".to_owned() } else { format!("{folder}/") });
            let mut rest = Vec::new();
            for f in files {
                let (file, using) = (&self.files[f], self.using(f));
                let name = file.path.rsplit('/').next().unwrap_or("");
                if (!file.code && using == 0) || text.len() > limit {
                    rest.push(name);
                    continue;
                }
                let _ = write!(text, "  {name} {}", file.lines);
                if using > 0 {
                    let _ = write!(text, " ←{using}");
                }
                let _ = writeln!(text, "{}", if file.about.is_empty() { String::new() }
                                 else { format!("  {}", file.about.chars().take(90).collect::<String>()) });
            }
            if !rest.is_empty() {
                let more = rest.len().saturating_sub(12);
                let _ = writeln!(text, "  also: {}{}", rest[..rest.len().min(12)].join(", "),
                                 if more > 0 { format!(" and {more} more") } else { String::new() });
            }
        }
        text.trim_end().to_owned()
    }

    /// What a change in a file, or in one name it defines, can reach.
    pub fn impact(&self, file: usize, name: Option<&str>) -> Result<String, String> {
        let own = &self.files[file];
        let mut text = format!("{} ({} lines){}\n", own.path, own.lines,
                               if own.about.is_empty() { String::new() } else { format!(": {}", own.about) });
        if let Some(name) = name {
            let Some(line) = own.defs.iter().find(|d| d.0 == name).map(|d| d.1) else {
                let near: Vec<&str> = own.defs.iter().map(|d| d.0.as_str())
                    .filter(|d| d.to_lowercase().contains(&name.to_lowercase())).take(8).collect();
                return Err(format!("{} does not define {name}{}", own.path, if near.is_empty() { String::new() }
                                   else { format!("; it defines {}", near.join(", ")) }));
            };
            let users: Vec<&Edge> = self.used[file].iter().map(|&e| &self.edges[e])
                .filter(|e| e.names.iter().any(|n| n.0 == name)).collect();
            let _ = writeln!(text, "{name} is defined at line {line}. {}", if users.is_empty() { "No other file uses it by name.".into() }
                             else { format!("Used by {}:", users.len()) });
            for edge in users {
                let at = edge.names.iter().find(|n| n.0 == name).map_or(0, |n| n.1);
                let _ = writeln!(text, "  {}:{at}", self.files[edge.from].path);
            }
            return Ok(text.trim_end().to_owned());
        }
        let edges = |list: &[usize], join: fn(Join) -> bool| -> Vec<usize> {
            list.iter().copied().filter(|&e| join(self.edges[e].join)).collect()
        };
        let direct = edges(&self.used[file], |j| j != Join::Note);
        let (tests, direct): (Vec<usize>, Vec<usize>) = direct.into_iter().partition(|&e| self.files[self.edges[e].from].test);
        if direct.is_empty() {
            text += "No other file uses it.\n";
        } else {
            text += "Used by (what it uses, and the line):\n";
        }
        for &e in direct.iter().take(40) {
            let edge = &self.edges[e];
            let how = if edge.join == Join::Code { String::new() } else { format!("[{}] ", edge.join.name()) };
            let _ = writeln!(text, "  {}  {how}{}", self.files[edge.from].path, Map::names(edge, 8));
        }
        if direct.len() > 40 {
            let _ = writeln!(text, "  and {} more", direct.len() - 40);
        }
        if self.compiler.on && own.code {
            let read: Vec<String> = direct.iter().chain(&tests).map(|&e| &self.edges[e]).filter(|e| e.join == Join::Code)
                .map(|e| &self.files[e.from]).filter(|f| !f.proved).map(|f| f.path.clone()).collect();
            if read.is_empty() && own.proved {
                text += "Checked by the compiler.\n";
            } else {
                self.row(&mut text, "Read, not proved by the compiler", &read, 6);
            }
        }
        let far: Vec<_> = self.reached(file).into_iter().filter(|r| r.1 > 1).collect();
        let through: Vec<String> = far.iter().filter(|r| !self.files[r.0].test)
            .map(|r| format!("{} (via {})", self.files[r.0].path, self.files[r.2].path.rsplit('/').next().unwrap_or(""))).collect();
        self.row(&mut text, "Reached through them", &through, 12);
        let mut run: Vec<String> = tests.iter().map(|&e| self.files[self.edges[e].from].path.clone()).collect();
        run.dedup();
        if run.is_empty() {
            run = far.iter().filter(|r| self.files[r.0].test).map(|r| self.files[r.0].path.clone()).collect();
        }
        self.row(&mut text, "Tests to run", &run, 10);
        let mut needs: Vec<String> = self.uses[file].iter().map(|&e| self.files[self.edges[e].to].path.clone()).collect();
        needs.dedup();
        self.row(&mut text, "It uses", &needs, 25);
        let joined: Vec<usize> = self.uses[file].iter().map(|&e| self.edges[e].to)
            .chain(self.used[file].iter().map(|&e| self.edges[e].from)).collect();
        let along: Vec<String> = self.companions(file).into_iter().filter(|c| !joined.contains(&c.0))
            .map(|(f, n)| format!("{} ({n} of {} commits)", self.files[f].path, self.commits[file])).collect();
        self.row(&mut text, "Not linked, but usually changed with it", &along, 6);
        let notes: Vec<String> = edges(&self.used[file], |j| j == Join::Note).iter()
            .map(|&e| format!("{}:{}", self.files[self.edges[e].from].path, self.edges[e].names.first().map_or(1, |n| n.1))).collect();
        self.row(&mut text, "Written about in", &notes, 8);
        Ok(text.trim_end().to_owned())
    }

    fn row(&self, text: &mut String, title: &str, items: &[String], limit: usize) {
        if !items.is_empty() {
            let more = items.len().saturating_sub(limit);
            let _ = writeln!(text, "{title}: {}{}", items[..items.len().min(limit)].join(", "),
                             if more > 0 { format!(" and {more} more") } else { String::new() });
        }
    }

    /// One line, for right after an edit. Empty when nothing depends on the file.
    pub fn brief(&self, file: usize) -> String {
        let mut users: Vec<&str> = Vec::new();
        let mut tests: Vec<&str> = Vec::new();
        for &e in &self.used[file] {
            let from = &self.files[self.edges[e].from];
            let list = if from.test { &mut tests } else { &mut users };
            if self.edges[e].join != Join::Note && !list.contains(&from.path.as_str()) {
                list.push(&from.path);
            }
        }
        let short = |list: &[&str]| list[..list.len().min(6)].join(", ")
            + &if list.len() > 6 { format!(" and {} more", list.len() - 6) } else { String::new() };
        let mut parts = Vec::new();
        if !users.is_empty() {
            parts.push(format!("used by {}", short(&users)));
        }
        if !tests.is_empty() {
            parts.push(format!("tested in {}", short(&tests)));
        }
        if parts.is_empty() { String::new() } else { format!("{} is {}", self.files[file].path, parts.join("; ")) }
    }

    /// How many files use a name this one defines.
    pub(crate) fn users(&self, file: usize, name: &str) -> usize {
        self.used[file].iter().filter(|&&e| self.edges[e].names.iter().any(|n| n.0 == name)).count()
    }

    /// Files and definitions whose name has this text, the exact ones first.
    pub(crate) fn matches(&self, wanted: &str) -> Vec<(usize, Option<(String, u32, usize)>)> {
        let wanted = wanted.trim().to_lowercase();
        let mut found = Vec::new();
        for (i, file) in self.files.iter().enumerate() {
            if file.path.to_lowercase().contains(&wanted) {
                found.push((1, i, None));
            }
            for (name, line) in &file.defs {
                let lower = name.to_lowercase();
                if lower.contains(&wanted) {
                    found.push((if lower == wanted { 0 } else { 2 }, i, Some((name.clone(), *line, self.users(i, name)))));
                }
            }
        }
        found.sort_by_key(|f| f.0);
        found.into_iter().map(|f| (f.1, f.2)).collect()
    }

    pub fn search(&self, wanted: &str) -> String {
        let found = self.matches(wanted);
        if found.is_empty() {
            return format!("Nothing is called like {}", wanted.trim());
        }
        let users = |n: usize| if n > 0 { format!(" ←{n}") } else { String::new() };
        let mut text: Vec<String> = found.iter().take(40).map(|(f, def)| match def {
            None => format!("{} ({} lines){}", self.files[*f].path, self.files[*f].lines, users(self.using(*f))),
            Some((name, line, n)) => format!("{}:{line} {name}{}", self.files[*f].path, users(*n)),
        }).collect();
        if found.len() > 40 {
            text.push(format!("and {} more", found.len() - 40));
        }
        text.join("\n")
    }

    /// The links that lead from one file to another, in either direction.
    pub(crate) fn steps(&self, a: usize, b: usize) -> Vec<usize> {
        for (from, to) in [(a, b), (b, a)] {
            let mut back: Vec<Option<usize>> = vec![None; self.files.len()];
            let mut queue = VecDeque::from([from]);
            while let Some(file) = queue.pop_front() {
                if file == to {
                    let (mut steps, mut at) = (Vec::new(), to);
                    while let Some(edge) = back[at] {
                        steps.push(edge);
                        at = self.edges[edge].from;
                    }
                    steps.reverse();
                    return steps;
                }
                for &e in &self.uses[file] {
                    let next = self.edges[e].to;
                    if next != from && back[next].is_none() && self.edges[e].join != Join::Note {
                        back[next] = Some(e);
                        queue.push_back(next);
                    }
                }
            }
        }
        Vec::new()
    }

    /// How one file leads to another.
    pub fn path(&self, a: usize, b: usize) -> String {
        let steps = self.steps(a, b);
        let Some(&first) = steps.first() else {
            return format!("Nothing joins {} and {}", self.files[a].path, self.files[b].path);
        };
        let mut text = self.files[self.edges[first].from].path.clone();
        for e in steps {
            let edge = &self.edges[e];
            let _ = write!(text, "\n  uses {}  {}", self.files[edge.to].path, Map::names(edge, 5));
        }
        text
    }

    /// One file and only what touches it.
    pub fn card(&self, file: usize) -> String {
        let own = &self.files[file];
        let mut text = format!("{} ({}{} lines){}\n", own.path, if own.code { format!("{}, ", own.language) } else { String::new() },
                               own.lines, if own.about.is_empty() { String::new() } else { format!(": {}", own.about) });
        let defs: Vec<String> = own.defs.iter().map(|(name, line)| {
            let users = self.users(file, name);
            format!("{name}:{line}{}", if users > 0 { format!(" ←{users}") } else { String::new() })
        }).collect();
        self.row(&mut text, "Defines (name:line, ← files that use it)", &defs, 80);
        for (title, list, incoming) in [("Uses", &self.uses[file], false), ("Used by", &self.used[file], true)] {
            if !list.is_empty() {
                let _ = writeln!(text, "{title}:");
            }
            for &e in list.iter().take(40) {
                let edge = &self.edges[e];
                let how = if edge.join == Join::Code { String::new() } else { format!("[{}] ", edge.join.name()) };
                let _ = writeln!(text, "  {}  {how}{}", self.files[if incoming { edge.from } else { edge.to }].path, Map::names(edge, 8));
            }
            if list.len() > 40 {
                let _ = writeln!(text, "  and {} more", list.len() - 40);
            }
        }
        text.trim_end().to_owned()
    }

    /// What the project, or one folder of it, is about, for someone who has never seen it.
    pub fn summary(&self, part: &str) -> String {
        let whole = part.is_empty();
        let name = if whole { self.name() } else { format!("{part} of {}", self.name()) };
        let mut text = format!("{name}{}\n", if self.intro.is_empty() || !whole { String::new() } else { format!(": {}", self.intro) });
        let languages: Vec<String> = self.languages(part).iter().map(|p| format!("{} ({} files, {} lines)", p.name, p.files, p.lines)).collect();
        self.row(&mut text, "Written in", &languages, 8);
        let kinds: Vec<String> = self.kinds(part).into_iter().map(|(kind, n)| format!("{n} {kind}")).collect();
        self.row(&mut text, "Other files", &kinds, 12);
        let starts: Vec<String> = self.starts(part).into_iter().map(|f| self.files[f].path.clone()).collect();
        self.row(&mut text, "Starts at", &starts, 8);
        let parts = self.parts(part);
        if !parts.is_empty() {
            text += "Parts:\n";
        }
        for (own, uses) in parts.iter().take(14) {
            let uses = if uses.is_empty() { String::new() } else { format!("; uses {}", uses[..uses.len().min(5)].join(", ")) };
            let _ = writeln!(text, "  {}  {} files, {} lines{uses}", own.name, own.files, own.lines);
        }
        if parts.len() > 14 {
            let _ = writeln!(text, "  and {} smaller folders", parts.len() - 14);
        }
        let most = self.most_used(part, 10);
        if !most.is_empty() {
            text += "What the rest leans on:\n";
        }
        for f in most {
            let about = &self.files[f].about;
            let _ = writeln!(text, "  {} ←{}{}", self.files[f].path, self.using(f),
                             if about.is_empty() { String::new() } else { format!("  {about}") });
        }
        if whole {
            self.row(&mut text, "Packages", &self.packages, 25);
        }
        let tests = self.inside(part).map(|f| &self.files[f]).filter(|f| f.test && f.code).count();
        if tests > 0 {
            let _ = writeln!(text, "Test files: {tests}");
        }
        let recent: Vec<String> = self.recent.iter().map(|(day, title)| format!("\n  {day} {title}")).collect();
        if whole && !self.compiler.note.is_empty() {
            let _ = writeln!(text, "Compiler: {}", self.compiler.note);
        } else if whole && !self.compiler.offer.is_empty() {
            let _ = writeln!(text, "The links are read, not compiled. The user can turn on the compiler check ({}), in the map's window or with: ripplemap check on",
                             self.compiler.offer.join(", "));
        }
        if whole && !recent.is_empty() {
            let _ = writeln!(text, "Last changes:{}", recent.concat());
        }
        text.trim_end().to_owned()
    }
}
