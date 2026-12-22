//! What one file says about others: the names it defines and uses, what it imports, the files and
//! server addresses it writes down.

use std::collections::{HashMap, HashSet};

use crate::lex::{lex, Family, Kind, Token};

#[derive(Default)]
pub struct Import<'a> {
    /// a.b.c as its parts, or a quoted path as a single one
    pub path: Vec<&'a str>,
    /// Python's leading dots
    pub up: usize,
    pub quoted: bool,
    /// The name it goes by in this file
    pub alias: &'a str,
    pub line: u32,
}

/// Which side of a server address a file is on.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Side {
    Answers,
    Asks,
    /// base + "/api/x": the server could be anyone's
    Appended,
}

#[derive(Default)]
pub struct Facts<'a> {
    pub family: Option<Family>,
    pub defs: Vec<(&'a str, u32)>,
    /// Those that are a class or another type
    pub types: HashSet<&'a str>,
    /// First line of each word, and whether it ever stands alone, not after a dot
    pub words: HashMap<&'a str, (u32, bool)>,
    /// module.name in Python, module::name in Rust
    pub dotted: HashMap<(&'a str, &'a str), u32>,
    pub imports: Vec<Import<'a>>,
    /// Address, line, and what this file does with it
    pub routes: Vec<(&'a str, u32, Side)>,
    pub files: Vec<(&'a str, u32)>,
    pub links: Vec<(&'a str, u32)>,
    pub lines: u32,
    pub about: String,
}

/// Other files worth reading, for the files they name.
pub fn is_text(path: &str) -> bool {
    let name = path.rsplit('/').next().unwrap_or(path).to_ascii_lowercase();
    if name.ends_with(".lock") || name.contains("-lock.") {
        return false;
    }
    let end = name.rsplit_once('.').map_or("", |n| n.1);
    matches!(end, "md" | "html" | "htm" | "css" | "scss" | "json" | "toml" | "yml" | "yaml" | "bat" | "cmd"
        | "tscn" | "tres" | "godot" | "csproj" | "sln" | "gradle" | "xml" | "cfg" | "ini" | "txt" | "rst" | "adoc" | "tf"
        | "proto" | "graphql" | "sql" | "properties" | "cmake" | "mk" | "ipynb" | "plist" | "storyboard" | "vcxproj" | "uproject")
        || matches!(name.as_str(), "dockerfile" | "makefile" | "justfile" | "gemfile" | "procfile")
}

pub fn is_note(path: &str) -> bool {
    path.to_ascii_lowercase().ends_with(".md")
}

pub fn is_test(path: &str) -> bool {
    let lower = path.to_ascii_lowercase();
    let mut parts = lower.rsplit('/');
    let name = parts.next().unwrap_or("");
    let stem = name.split('.').next().unwrap_or("");
    parts.any(|p| matches!(p, "test" | "tests" | "__tests__" | "spec" | "specs"))
        || stem.starts_with("test_") || stem.ends_with("_test") || stem.ends_with("_spec")
        || name.contains(".test.") || name.contains(".spec.")
}

pub fn read<'a>(path: &str, source: &'a str) -> Facts<'a> {
    let mut facts = Facts { family: Family::of(path), lines: source.lines().count() as u32, ..Default::default() };
    match facts.family {
        Some(family) => code(source, path, family, &mut facts),
        None => plain(source, path, &mut facts),
    }
    facts
}

/// One line that says what a file is for, without the comment's own signs.
fn clean(comment: &str) -> String {
    comment.lines().map(|l| l.trim_matches(|c: char| c.is_whitespace() || "/*!#-=".contains(c)))
        .find(|l| l.chars().any(char::is_alphabetic)).unwrap_or("").chars().take(160).collect()
}

fn code<'a>(source: &'a str, path: &str, family: Family, facts: &mut Facts<'a>) {
    let lexed = lex(source, family);
    let t = &lexed.tokens;
    facts.about = clean(lexed.opening);
    if family == Family::Python {
        if let Some(first) = t.first().filter(|f| f.kind == Kind::Text) {
            facts.about = clean(first.text);
        }
    }
    let header = path.ends_with(".h") || path.ends_with(".hpp");
    let mut decorated = false;
    for (i, token) in t.iter().enumerate() {
        let before = |n: usize| i.checked_sub(n).map(|j| &t[j]);
        let after = |n: usize| t.get(i + n);
        if token.first {
            decorated = token.sign(b'@') || (token.sign(b'[') && family == Family::CSharp);
        }
        match token.kind {
            Kind::Word => {
                let member = before(1).is_some_and(|p| p.sign(b'.'));
                let entry = facts.words.entry(token.text).or_insert((token.line, !member));
                entry.1 |= !member;
                if member && family == Family::Python {
                    if let Some(base) = before(2).filter(|b| b.kind == Kind::Word) {
                        facts.dotted.entry((base.text, token.text)).or_insert(token.line);
                    }
                }
                if family == Family::Rust && before(1).is_some_and(|p| p.sign(b':')) && before(2).is_some_and(|p| p.sign(b':')) {
                    if let Some(base) = before(3).filter(|b| b.kind == Kind::Word) {
                        facts.dotted.entry((base.text, token.text)).or_insert(token.line);
                    }
                }
                if before(1).is_some_and(|p| matches!(p.text, "class" | "struct" | "enum" | "interface" | "trait" | "record" | "union"
                    | "type" | "object" | "protocol" | "actor" | "module" | "mixin" | "class_name" | "defmodule" | "typealias")) {
                    facts.types.insert(token.text);
                }
                define(t, i, family, header, facts);
                import(t, i, family, facts);
            }
            Kind::Text => {
                let compared = before(1).is_some_and(|p| p.sign(b'=')) && before(2).is_some_and(|p| p.sign(b'='));
                let matched = after(1).is_some_and(|n| n.sign(b'=')) && after(2).is_some_and(|n| n.sign(b'>'));
                let keyed = family == Family::Python && after(1).is_some_and(|n| n.sign(b':'));
                let called = before(1).is_some_and(|p| p.sign(b'(')) && before(2).is_some_and(|p| {
                    matches!(p.text, "startswith" | "startsWith" | "starts_with" | "route" | "add_url_rule" | "HandleFunc"
                        | "MapGet" | "MapPost" | "MapPut" | "MapDelete")
                        // app.get("/x", handler) answers; http.get("/x") asks
                        || (matches!(p.text, "get" | "post" | "put" | "delete" | "patch" | "use")
                            && before(4).is_some_and(|b| matches!(b.text, "app" | "router" | "server")))
                });
                let case = before(1).is_some_and(|p| p.is("case") || p.is("in"));
                let side = if compared || matched || keyed || called || case || decorated { Side::Answers }
                           else if before(1).is_some_and(|p| p.sign(b'+')) { Side::Appended } else { Side::Asks };
                written(token.text, token.line, side, facts);
                if matches!(family, Family::Python | Family::Rust | Family::CSharp) && token.text.len() < 4000 {
                    embedded(token.text, token.line, facts);
                }
            }
            Kind::Sign(_) => {}
        }
    }
    // Here files are named without quotes
    if matches!(family, Family::Shell | Family::PowerShell) {
        for (n, row) in source.lines().enumerate().filter(|r| !r.1.trim_start().starts_with('#') && r.1.len() < 5000) {
            paths(row, n as u32 + 1, facts);
        }
    }
}

/// The names inside the braces of a formatted text.
fn embedded<'a>(text: &'a str, line: u32, facts: &mut Facts<'a>) {
    for piece in text.split('{').skip(1) {
        let end = piece.find(|c: char| !(c.is_alphanumeric() || c == '_')).unwrap_or(piece.len());
        if end > 2 {
            facts.words.entry(&piece[..end]).or_insert((line, true));
            if let Some(member) = piece[end..].strip_prefix('.') {
                let stop = member.find(|c: char| !(c.is_alphanumeric() || c == '_')).unwrap_or(member.len());
                facts.dotted.entry((&piece[..end], &member[..stop])).or_insert(line);
            }
        }
    }
}

fn define<'a>(t: &[Token<'a>], i: usize, family: Family, header: bool, facts: &mut Facts<'a>) {
    let token = &t[i];
    let next = t.get(i + 1);
    let named = |offset: usize| t.get(i + offset).filter(|n| n.kind == Kind::Word);
    let mut add = |name: Option<&Token<'a>>| {
        if let Some(name) = name {
            facts.defs.push((name.text, name.line));
        }
    };
    let own = i == 0 || !t[i - 1].sign(b'.');
    match family {
        Family::Python => match token.text {
            "def" | "class" if token.first || t[i - 1].is("async") => add(named(1)),
            _ if token.first && token.indent == 0 => {
                let assigned = next.is_some_and(|n| n.sign(b'=')) && !t.get(i + 2).is_some_and(|n| n.sign(b'='));
                let typed = next.is_some_and(|n| n.sign(b':')) && !matches!(token.text, "else" | "try" | "finally");
                if assigned || typed {
                    add(Some(token));
                }
            }
            _ => {}
        },
        Family::Js => match token.text {
            "function" if own => add(if next.is_some_and(|n| n.sign(b'*')) { named(2) } else { named(1) }),
            "class" | "interface" | "enum" if own => add(named(1)),
            "const" | "let" | "var" | "type" => {
                let mut start = i;
                while start > 0 && !t[start].first && matches!(t[start - 1].text, "export" | "declare" | "default") {
                    start -= 1;
                }
                if t[start].first && t[start].indent == 0 {
                    add(named(1).filter(|n| !matches!(n.text, "enum" | "function")));
                }
            }
            _ => {}
        },
        Family::Rust => match token.text {
            "fn" | "struct" | "enum" | "trait" | "union" | "type" => add(named(1)),
            "const" | "static" => add(named(1).filter(|n| !matches!(n.text, "fn" | "unsafe" | "mut" | "async" | "_"))),
            "macro_rules" => add(named(2)),
            _ => {}
        },
        Family::Go => match token.text {
            "func" if token.first && next.is_some_and(|n| n.sign(b'(')) => add(close(t, i + 1).and_then(|c| t.get(c + 1))),
            "func" | "type" if token.first => add(named(1)),
            _ => {}
        },
        Family::Godot => match token.text {
            "func" | "class_name" | "signal" | "class" => add(named(1)),
            "var" | "const" if token.indent == 0 => add(named(1)),
            _ => {}
        },
        Family::Php | Family::Ruby | Family::Swift | Family::Lua | Family::Scala | Family::PowerShell | Family::Perl
        | Family::Julia | Family::Elixir | Family::Zig | Family::Basic | Family::Haskell => {
            let word = token.text.to_ascii_lowercase();
            let defines = own && match family {
                Family::Php => matches!(token.text, "function" | "class" | "interface" | "trait" | "enum"),
                Family::Ruby => matches!(token.text, "def" | "class" | "module"),
                Family::Swift => matches!(token.text, "func" | "class" | "struct" | "enum" | "protocol" | "actor" | "typealias"),
                Family::Lua => token.text == "function",
                Family::Scala => matches!(token.text, "def" | "class" | "object" | "trait" | "enum"),
                Family::PowerShell => matches!(word.as_str(), "function" | "class" | "enum" | "filter"),
                Family::Perl => matches!(token.text, "sub" | "package"),
                Family::Julia => matches!(token.text, "function" | "macro" | "struct" | "module"),
                Family::Elixir => matches!(token.text, "def" | "defp" | "defmodule" | "defmacro"),
                Family::Zig => token.text == "fn" || (token.text == "const" && token.indent <= 4),
                Family::Basic => matches!(word.as_str(), "sub" | "function" | "class" | "module" | "structure" | "interface" | "enum")
                    && !(i > 0 && t[i - 1].text.eq_ignore_ascii_case("end")),
                _ => token.first && token.indent == 0 && matches!(token.text, "data" | "newtype" | "class" | "type"),
            };
            if defines {
                // self.name, Module:name, A.B.C: the last one is its name
                let mut j = i + 1;
                while t.get(j + 1).is_some_and(|n| n.sign(b'.') || (n.sign(b':') && family == Family::Lua))
                    && t.get(j + 2).is_some_and(|n| n.kind == Kind::Word) {
                    j += 2;
                }
                add(t.get(j).filter(|n| n.kind == Kind::Word && !n.first));
            } else if family == Family::Haskell && token.first && token.indent == 0
                && next.is_some_and(|n| n.sign(b':')) && t.get(i + 2).is_some_and(|n| n.sign(b':')) {
                add(Some(token));
            }
        }
        Family::Shell => {
            let bare = token.first && next.is_some_and(|n| n.sign(b'(')) && t.get(i + 2).is_some_and(|n| n.sign(b')'));
            add(if token.first && token.text == "function" { named(1) } else { Some(token).filter(|_| bare) });
        }
        Family::R => {
            // name <- function(…)
            let arrow = next.is_some_and(|n| n.sign(b'<')) && t.get(i + 2).is_some_and(|n| n.sign(b'-'));
            let at = if arrow { 3 } else { 2 };
            if t.get(i + at).is_some_and(|n| n.is("function")) && (arrow || next.is_some_and(|n| n.sign(b'='))) {
                add(Some(token));
            }
        }
        Family::CSharp | Family::Java | Family::C | Family::Dart | Family::Shader => {
            if matches!(token.text, "class" | "mixin" | "struct" | "interface" | "enum" | "record" | "object") {
                let name = named(1).filter(|n| !matches!(n.text, "class" | "struct"));
                // struct Point p = … only uses it
                if t.get(i + 2).is_some_and(|n| matches!(n.kind, Kind::Sign(b'{' | b':' | b'<' | b'(')) || n.is("extends")
                    || n.is("implements") || n.first || n.is("final")) {
                    add(name);
                }
            } else if token.text == "fun" {
                add(named(1));
            } else if token.text == "define" && i > 0 && t[i - 1].sign(b'#') {
                add(named(1));
            } else if next.is_some_and(|n| n.sign(b'(')) && i > 0 && !token.first {
                let typed = match t[i - 1].kind {
                    Kind::Word => !matches!(t[i - 1].text, "new" | "return" | "else" | "await" | "throw" | "in" | "is" | "as"
                        | "and" | "or" | "not" | "case" | "goto" | "yield" | "using" | "fun" | "when"),
                    Kind::Sign(s) => matches!(s, b'>' | b']' | b'*' | b'&' | b'?'),
                    Kind::Text => false,
                };
                if typed && !matches!(token.text, "if" | "for" | "while" | "switch" | "catch" | "lock" | "foreach" | "using") {
                    let body = close(t, i + 1).and_then(|c| t.get(c + 1));
                    if body.is_some_and(|b| b.sign(b'{') || b.sign(b'=') || b.is("where") || b.is("throws") || b.is("const")
                        || b.is("override") || b.is("noexcept") || b.is("async") || (header && b.sign(b';'))) {
                        add(Some(token));
                    }
                }
            } else if family == Family::CSharp && i > 0 && !token.first && t[i - 1].kind != Kind::Sign(b'.')
                && next.is_some_and(|n| matches!(n.kind, Kind::Sign(b'{' | b'=' | b';'))) {
                // public float Thrust { get; } — a member others can reach
                let start = t[..i].iter().rposition(|p| p.first).unwrap_or(0);
                if matches!(t[start].text, "public" | "internal") && t[start].line == token.line
                    && !t[start..i].iter().any(|p| matches!(p.kind, Kind::Sign(b'=' | b'(' | b'{'))) {
                    add(Some(token));
                }
            }
        }
    }
}

/// The bracket that closes the one at `i`.
fn close(t: &[Token], i: usize) -> Option<usize> {
    let mut depth = 0;
    for (n, token) in t[i..].iter().enumerate().take(400) {
        match token.kind {
            Kind::Sign(b'(') => depth += 1,
            Kind::Sign(b')') => {
                depth -= 1;
                if depth == 0 {
                    return Some(i + n);
                }
            }
            _ => {}
        }
    }
    None
}

fn import<'a>(t: &[Token<'a>], i: usize, family: Family, facts: &mut Facts<'a>) {
    let token = &t[i];
    let word = |i: usize| t.get(i).filter(|n| n.kind == Kind::Word);
    match family {
        Family::Python if token.first && (token.text == "import" || token.text == "from") => {
            let mut j = i + 1;
            let mut up = 0;
            while t.get(j).is_some_and(|n| n.sign(b'.')) {
                up += 1;
                j += 1;
            }
            let dotted = |mut j: usize| {
                let mut path = Vec::new();
                while let Some(part) = word(j).filter(|p| !(p.is("import") && path.is_empty())) {
                    path.push(part.text);
                    j += 1;
                    if !t.get(j).is_some_and(|n| n.sign(b'.')) {
                        break;
                    }
                    j += 1;
                }
                (path, j)
            };
            let (base, next) = dotted(j);
            j = next;
            if token.text == "import" {
                let mut path = base;
                loop {
                    let mut alias = if path.len() == 1 { path[0] } else { path.last().copied().unwrap_or("") };
                    if word(j).is_some_and(|w| w.is("as")) {
                        alias = word(j + 1).map_or("", |a| a.text);
                        j += 2;
                    }
                    facts.imports.push(Import { path, alias, line: token.line, ..Default::default() });
                    if !t.get(j).is_some_and(|n| n.sign(b',')) {
                        break;
                    }
                    (path, j) = dotted(j + 1);
                }
                return;
            }
            j += 1; // import
            let bracket = t.get(j).is_some_and(|n| n.sign(b'('));
            if bracket {
                j += 1;
            }
            while let Some(name) = t.get(j) {
                if (!bracket && name.first) || !(name.kind == Kind::Word || name.sign(b'*')) {
                    break;
                }
                let mut path = base.clone();
                path.push(name.text);
                let mut alias = name.text;
                j += 1;
                if word(j).is_some_and(|w| w.is("as") && !(w.first && !bracket)) {
                    alias = word(j + 1).map_or("", |a| a.text);
                    j += 2;
                }
                facts.imports.push(Import { path, up, alias, line: token.line, ..Default::default() });
                if !t.get(j).is_some_and(|n| n.sign(b',')) {
                    break;
                }
                j += 1;
            }
        }
        Family::Js => {
            let source = match token.text {
                "from" | "import" if t.get(i + 1).is_some_and(|n| n.kind == Kind::Text) => t.get(i + 1),
                "require" | "import" if t.get(i + 1).is_some_and(|n| n.sign(b'(')) => t.get(i + 2),
                _ => None,
            };
            if let Some(path) = source.filter(|s| s.kind == Kind::Text && !s.text.is_empty()) {
                facts.imports.push(Import { path: vec![path.text], quoted: true, line: token.line, ..Default::default() });
            }
        }
        Family::Rust => {
            if token.text == "mod" && t.get(i + 2).is_some_and(|n| n.sign(b';')) {
                if let Some(name) = word(i + 1) {
                    facts.imports.push(Import { path: vec!["self", name.text], line: token.line, ..Default::default() });
                }
            } else if token.text == "use" || (matches!(token.text, "crate" | "super")
                && !(i > 0 && (t[i - 1].is("use") || t[i - 1].sign(b':') || t[i - 1].sign(b'(')))) {
                let start = if token.text == "use" { i + 1 } else { i };
                rust_path(t, start, &mut Vec::new(), token.line, facts, 0);
            }
        }
        Family::Java if token.text == "import" && token.first => {
            let (mut path, mut j) = (Vec::new(), i + 1);
            if word(j).is_some_and(|w| w.is("static")) {
                j += 1;
            }
            while let Some(part) = word(j) {
                path.push(part.text);
                if !t.get(j + 1).is_some_and(|n| n.sign(b'.')) {
                    break;
                }
                j += 2;
            }
            facts.imports.push(Import { path, line: token.line, ..Default::default() });
        }
        Family::C if token.text == "include" && i > 0 && t[i - 1].sign(b'#') => {
            if let Some(path) = t.get(i + 1).filter(|n| n.kind == Kind::Text) {
                facts.imports.push(Import { path: vec![path.text], quoted: true, line: token.line, ..Default::default() });
            }
        }
        Family::Haskell if token.text == "import" && token.first => {
            let start = i + 1 + t.get(i + 1).is_some_and(|n| n.is("qualified")) as usize;
            facts.imports.push(Import { path: names(t, start, b'.'), line: token.line, ..Default::default() });
        }
        Family::Perl if matches!(token.text, "use" | "require") && token.first && word(i + 1).is_some() => {
            facts.imports.push(Import { path: names(t, i + 1, b':'), line: token.line, ..Default::default() });
        }
        Family::Python | Family::Java | Family::C | Family::CSharp | Family::Go => {}
        _ if matches!(token.text, "require" | "require_relative" | "require_once" | "include" | "include_once" | "import"
            | "part" | "export" | "source" | "load" | "dofile" | "preload") => {
            // The path can come after a bracket or a folder: require(__DIR__ . "/x.php")
            let path = t[i + 1..].iter().take(6).take_while(|n| n.line == token.line).find(|n| n.kind == Kind::Text);
            if let Some(path) = path.filter(|p| !p.text.is_empty()) {
                facts.imports.push(Import { path: vec![path.text], quoted: true, line: token.line, ..Default::default() });
            }
        }
        _ => {}
    }
}

/// The words from `i` on, joined by a sign: A.B.C, A::B.
fn names<'a>(t: &[Token<'a>], mut i: usize, sign: u8) -> Vec<&'a str> {
    let mut path = Vec::new();
    while let Some(part) = t.get(i).filter(|n| n.kind == Kind::Word) {
        path.push(part.text);
        i += 1;
        if !t.get(i).is_some_and(|n| n.sign(sign)) {
            break;
        }
        while t.get(i).is_some_and(|n| n.sign(sign)) {
            i += 1;
        }
    }
    path
}

/// a::{b, c::d} → a::b, a::c::d. Returns where it stops.
fn rust_path<'a>(t: &[Token<'a>], mut i: usize, path: &mut Vec<&'a str>, line: u32, facts: &mut Facts<'a>, depth: u32) -> usize {
    let own = path.len();
    loop {
        match t.get(i) {
            Some(n) if n.kind == Kind::Word => {
                path.push(n.text);
                i += 1;
            }
            Some(n) if n.sign(b'{') && depth < 8 => {
                i += 1;
                while t.get(i).is_some_and(|n| !n.sign(b'}')) {
                    let before = i;
                    i = rust_path(t, i, path, line, facts, depth + 1);
                    if t.get(i).is_some_and(|n| n.sign(b',')) {
                        i += 1;
                    } else if i == before {
                        break;
                    }
                }
                path.truncate(own);
                return i + 1;
            }
            _ => break,
        }
        if t.get(i).is_some_and(|n| n.sign(b':')) && t.get(i + 1).is_some_and(|n| n.sign(b':')) {
            i += 2;
        } else {
            break;
        }
    }
    // store::{self, …} is store itself
    if path.len() > 1 && path.last() == Some(&"self") {
        path.pop();
    }
    if path.len() >= own.max(1) {
        facts.imports.push(Import { path: path.clone(), line, ..Default::default() });
    }
    path.truncate(own);
    if t.get(i).is_some_and(|n| n.sign(b'*')) {
        i += 1;
    }
    if t.get(i).is_some_and(|n| n.is("as")) {
        i += 2;
    }
    i
}

/// A quoted text can be a server's address or the name of a file.
fn written<'a>(text: &'a str, line: u32, side: Side, facts: &mut Facts<'a>) {
    if text.len() < 3 || text.len() > 300 || text.contains('\n') {
        return;
    }
    let address = text.split(['?', '#']).next().unwrap_or("").trim_end_matches('/');
    if address.starts_with('/') && address[1..].contains('/') && !address.contains("//")
        && address.bytes().all(|b| b.is_ascii_alphanumeric() || b"/-_{}:<>.$".contains(&b)) {
        facts.routes.push((address, line, side));
    }
    paths(text, line, facts);
}

/// Everything in a line that looks like a file name.
fn paths<'a>(text: &'a str, line: u32, facts: &mut Facts<'a>) {
    let part = |c: char| c.is_alphanumeric() || "_-./\\@".contains(c);
    for piece in text.split(|c| !part(c)) {
        let piece = piece.trim_end_matches(['.', '/', '\\']);
        let name = piece.rsplit(['/', '\\']).next().unwrap_or("");
        if let Some((stem, end)) = name.rsplit_once('.') {
            if !stem.is_empty() && (1..=10).contains(&end.len()) && end.starts_with(|c: char| c.is_ascii_alphabetic()) {
                facts.files.push((piece, line));
            }
        }
    }
}

fn plain<'a>(source: &'a str, path: &str, facts: &mut Facts<'a>) {
    if source.len() > 600_000 {
        return;
    }
    let note = is_note(path);
    for (n, row) in source.lines().enumerate() {
        let line = n as u32 + 1;
        if row.len() > 5000 {
            continue;
        }
        if note && facts.about.is_empty() {
            if let Some(title) = row.strip_prefix("# ") {
                facts.about = title.trim().chars().take(160).collect();
            }
        }
        for piece in row.split("[[").skip(1) {
            if let Some(end) = piece.find("]]") {
                let link = piece[..end].split(['|', '#']).next().unwrap_or("").trim();
                if !link.is_empty() {
                    facts.links.push((link, line));
                }
            }
        }
        paths(row, line, facts);
    }
}
