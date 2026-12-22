//! Splits source code into words, texts and signs in one pass, skipping the comments.
//! One small table per language is all it needs to know.

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Word,
    Text,
    Sign(u8),
}

#[derive(Clone, Copy, Debug)]
pub struct Token<'a> {
    pub kind: Kind,
    pub text: &'a str,
    pub line: u32,
    /// The first of its line, and how far in it starts
    pub first: bool,
    pub indent: u32,
}

impl Token<'_> {
    pub fn is(&self, word: &str) -> bool {
        self.kind == Kind::Word && self.text == word
    }
    pub fn sign(&self, sign: u8) -> bool {
        self.kind == Kind::Sign(sign)
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub enum Family {
    Python,
    Js,
    Rust,
    CSharp,
    Java,
    Go,
    C,
    Godot,
    Php,
    Ruby,
    Swift,
    Dart,
    Lua,
    Scala,
    Shell,
    PowerShell,
    Perl,
    R,
    Julia,
    Elixir,
    Zig,
    Basic,
    Haskell,
    Shader,
}

impl Family {
    pub fn of(path: &str) -> Option<Family> {
        let name = path.rsplit('/').next()?;
        Some(match name.rsplit_once('.')?.1.to_ascii_lowercase().as_str() {
            "py" | "pyw" => Family::Python,
            "js" | "mjs" | "cjs" | "jsx" | "ts" | "tsx" | "mts" | "cts" | "vue" | "svelte" => Family::Js,
            "rs" => Family::Rust,
            "cs" => Family::CSharp,
            "java" | "kt" | "kts" | "groovy" => Family::Java,
            "go" => Family::Go,
            "c" | "h" | "cc" | "cpp" | "cxx" | "hpp" | "hh" | "hxx" | "ino" | "m" | "mm" => Family::C,
            "gd" => Family::Godot,
            "php" => Family::Php,
            "rb" | "rake" => Family::Ruby,
            "swift" => Family::Swift,
            "dart" => Family::Dart,
            "lua" | "luau" => Family::Lua,
            "scala" | "sc" => Family::Scala,
            "sh" | "bash" | "zsh" => Family::Shell,
            "ps1" | "psm1" => Family::PowerShell,
            "pl" | "pm" => Family::Perl,
            "r" => Family::R,
            "jl" => Family::Julia,
            "ex" | "exs" => Family::Elixir,
            "zig" => Family::Zig,
            "vb" | "bas" => Family::Basic,
            "hs" => Family::Haskell,
            "glsl" | "hlsl" | "wgsl" | "vert" | "frag" | "comp" | "gdshader" | "shader" | "fx" => Family::Shader,
            _ => return None,
        })
    }

    pub fn name(self) -> &'static str {
        match self {
            Family::Python => "Python",
            Family::Js => "JavaScript / TypeScript",
            Family::Rust => "Rust",
            Family::CSharp => "C#",
            Family::Java => "Java / Kotlin",
            Family::Go => "Go",
            Family::C => "C / C++",
            Family::Godot => "GDScript",
            Family::Php => "PHP",
            Family::Ruby => "Ruby",
            Family::Swift => "Swift",
            Family::Dart => "Dart",
            Family::Lua => "Lua",
            Family::Scala => "Scala",
            Family::Shell => "Shell",
            Family::PowerShell => "PowerShell",
            Family::Perl => "Perl",
            Family::R => "R",
            Family::Julia => "Julia",
            Family::Elixir => "Elixir",
            Family::Zig => "Zig",
            Family::Basic => "Visual Basic",
            Family::Haskell => "Haskell",
            Family::Shader => "Shaders",
        }
    }

    fn hash_comments(self) -> bool {
        matches!(self, Family::Python | Family::Godot | Family::Php) || self.script()
    }

    /// In these # only opens a comment after a space: $# and ${x#y} are code
    fn script(self) -> bool {
        matches!(self, Family::Ruby | Family::Shell | Family::PowerShell | Family::Perl | Family::R | Family::Julia | Family::Elixir)
    }

    fn slash_comments(self) -> bool {
        !matches!(self, Family::Python | Family::Godot | Family::Lua | Family::Haskell | Family::Basic) && !self.script()
    }

    fn dash_comments(self) -> bool {
        matches!(self, Family::Lua | Family::Haskell)
    }

    fn triple_quotes(self) -> bool {
        matches!(self, Family::Python | Family::Godot | Family::Julia | Family::Elixir | Family::Swift | Family::Dart
            | Family::Scala | Family::Java)
    }
}

pub struct Lexed<'a> {
    pub tokens: Vec<Token<'a>>,
    /// The comment the file opens with
    pub opening: &'a str,
}

fn word_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_' || b >= 0x80
}

pub fn lex(source: &str, family: Family) -> Lexed<'_> {
    let bytes = source.as_bytes();
    let mut tokens: Vec<Token> = Vec::with_capacity(bytes.len() / 5);
    let mut opening = "";
    let (mut i, mut line, mut line_start, mut fresh) = (0, 1u32, 0, true);
    // Braces open inside each `${` of a JavaScript template
    let mut templates: Vec<u32> = Vec::new();
    let at = |i: usize| bytes.get(i).copied().unwrap_or(0);
    macro_rules! push {
        ($kind:expr, $from:expr, $to:expr, $line:expr) => {{
            tokens.push(Token { kind: $kind, text: source.get($from..$to).unwrap_or(""), line: $line, first: fresh,
                                indent: ($from - line_start.min($from)) as u32 });
            fresh = false;
        }};
    }
    while i < bytes.len() {
        let b = bytes[i];
        match b {
            b'\n' => {
                line += 1;
                i += 1;
                line_start = i;
                fresh = true;
            }
            b' ' | b'\t' | b'\r' => i += 1,
            b'#' if (family.hash_comments() && !(family == Family::Php && at(i + 1) == b'[')
                && (!family.script() || i == 0 || bytes[i - 1].is_ascii_whitespace() || bytes[i - 1] == b';'))
                || (i == 0 && at(1) == b'!') => {
                let end = until_line(bytes, i);
                if tokens.is_empty() && opening.is_empty() && at(1) != b'!' {
                    opening = &source[i..end];
                }
                i = end;
            }
            b'-' if family.dash_comments() && at(i + 1) == b'-' => {
                let end = if at(i + 2) == b'[' && at(i + 3) == b'[' {
                    bytes[i..].windows(2).position(|w| w == b"]]").map_or(bytes.len(), |n| i + n + 2)
                } else {
                    until_line(bytes, i)
                };
                line += bytes[i..end].iter().filter(|&&b| b == b'\n').count() as u32;
                if tokens.is_empty() && opening.is_empty() {
                    opening = source.get(i..end).unwrap_or("");
                }
                i = end;
            }
            b'<' if family == Family::PowerShell && at(i + 1) == b'#' => {
                let end = bytes[i..].windows(2).position(|w| w == b"#>").map_or(bytes.len(), |n| i + n + 2);
                line += bytes[i..end].iter().filter(|&&b| b == b'\n').count() as u32;
                if tokens.is_empty() && opening.is_empty() {
                    opening = source.get(i..end).unwrap_or("");
                }
                i = end;
            }
            b'\'' if family == Family::Basic => i = until_line(bytes, i),
            // A character, or a mark after a name: x'
            b'\'' if matches!(family, Family::Haskell | Family::Julia | Family::Zig) => {
                i += if at(i + 1) == b'\\' { 4 } else if at(i + 2) == b'\'' { 3 } else { 1 };
            }
            b'`' if matches!(family, Family::Shell | Family::PowerShell | Family::Ruby | Family::Php | Family::Haskell) => i += 1,
            b'/' if at(i + 1) == b'/' && family.slash_comments() => {
                let end = until_line(bytes, i);
                if tokens.is_empty() && opening.is_empty() {
                    opening = &source[i..end];
                }
                i = end;
            }
            b'/' if at(i + 1) == b'*' && family.slash_comments() => {
                let start = i;
                let mut depth = 1;
                i += 2;
                while i < bytes.len() && depth > 0 {
                    if bytes[i] == b'*' && at(i + 1) == b'/' {
                        depth -= 1;
                        i += 2;
                    } else if family == Family::Rust && bytes[i] == b'/' && at(i + 1) == b'*' {
                        depth += 1;
                        i += 2;
                    } else {
                        if bytes[i] == b'\n' {
                            line += 1;
                            line_start = i + 1;
                            fresh = true;
                        }
                        i += 1;
                    }
                }
                if tokens.is_empty() && opening.is_empty() {
                    opening = source.get(start..i).unwrap_or("");
                }
            }
            b'/' if family == Family::Js && regex_here(&tokens) => {
                let (mut j, mut class) = (i + 1, false);
                while j < bytes.len() && bytes[j] != b'\n' && (class || bytes[j] != b'/') {
                    match bytes[j] {
                        b'\\' => j += 1,
                        b'[' => class = true,
                        b']' => class = false,
                        _ => {}
                    }
                    j += 1;
                }
                if at(j) == b'/' {
                    push!(Kind::Text, i, i, line);
                    i = j + 1;
                } else {
                    push!(Kind::Sign(b'/'), i, i + 1, line);
                    i += 1;
                }
            }
            b'"' | b'\'' | b'`' => {
                let from = line;
                if family == Family::Rust && b == b'\'' {
                    // 'a' is a character, 'a a lifetime
                    let next = source[i + 1..].chars().next().map_or(1, char::len_utf8);
                    if at(i + 1) == b'\\' {
                        i += 3;
                        while i < bytes.len() && bytes[i] != b'\'' && bytes[i] != b'\n' {
                            i += 1;
                        }
                        i += 1;
                    } else if at(i + 1 + next) == b'\'' {
                        i += next + 2;
                    } else {
                        i += 1;
                        while word_byte(at(i)) {
                            i += 1;
                        }
                    }
                    continue;
                }
                let triple = family.triple_quotes() && at(i + 1) == b && at(i + 2) == b;
                if b == b'`' && family == Family::Js {
                    let (end, inside) = template(bytes, i + 1, &mut line);
                    push!(Kind::Text, i + 1, end, from);
                    if inside {
                        templates.push(0);
                        i = end + 2;
                    } else {
                        i = end + 1;
                    }
                    continue;
                }
                let start = i + if triple { 3 } else { 1 };
                let many = triple || b == b'`' || family == Family::Rust;
                let mut j = start;
                while j < bytes.len() {
                    if bytes[j] == b'\\' && b != b'`' {
                        j += 1;
                        if at(j) == b'\n' {
                            line += 1;
                        }
                    } else if bytes[j] == b && (!triple || (at(j + 1) == b && at(j + 2) == b)) {
                        break;
                    } else if bytes[j] == b'\n' {
                        if !many {
                            break;
                        }
                        line += 1;
                    }
                    j += 1;
                }
                let end = j.min(bytes.len());
                push!(Kind::Text, start, end, from);
                i = if at(end) == b'\n' && !many { end } else { end + if triple { 3 } else { 1 } };
            }
            b'@' if family == Family::CSharp && (at(i + 1) == b'"' || (at(i + 1) == b'$' && at(i + 2) == b'"')) => {
                let from = line;
                let start = i + if at(i + 1) == b'$' { 3 } else { 2 };
                let mut j = start;
                while j < bytes.len() && (bytes[j] != b'"' || at(j + 1) == b'"') {
                    if bytes[j] == b'"' {
                        j += 1;
                    } else if bytes[j] == b'\n' {
                        line += 1;
                    }
                    j += 1;
                }
                push!(Kind::Text, start, j.min(bytes.len()), from);
                i = j + 1;
            }
            _ if b.is_ascii_digit() => {
                while word_byte(at(i)) || (at(i) == b'.' && at(i + 1).is_ascii_digit()) {
                    i += 1;
                }
                fresh = false;
            }
            _ if word_byte(b) => {
                let start = i;
                while word_byte(at(i)) || (family == Family::PowerShell && at(i) == b'-' && at(i + 1).is_ascii_alphabetic()) {
                    i += 1;
                }
                let next = at(i);
                if family == Family::Rust && matches!(&source[start..i], "r" | "br") && (next == b'"' || next == b'#') {
                    let mut hashes = 0;
                    while at(i + hashes) == b'#' {
                        hashes += 1;
                    }
                    if at(i + hashes) == b'"' {
                        let (from, start) = (line, i + hashes + 1);
                        let mut j = start;
                        while j < bytes.len() && !(bytes[j] == b'"' && (1..=hashes).all(|h| at(j + h) == b'#')) {
                            if bytes[j] == b'\n' {
                                line += 1;
                            }
                            j += 1;
                        }
                        push!(Kind::Text, start, j.min(bytes.len()), from);
                        i = j + 1 + hashes;
                        continue;
                    }
                }
                // The letters before a Python text: r"", f"", rb""
                if family == Family::Python && i - start <= 2 && (next == b'"' || next == b'\'')
                    && source[start..i].bytes().all(|c| b"rRbBfFuU".contains(&c)) {
                    continue;
                }
                push!(Kind::Word, start, i, line);
            }
            _ => {
                if let Some(open) = templates.last_mut() {
                    if b == b'{' {
                        *open += 1;
                    } else if b == b'}' {
                        if *open == 0 {
                            templates.pop();
                            let from = line;
                            let (end, inside) = template(bytes, i + 1, &mut line);
                            // What follows a value is not an address by itself
                            push!(Kind::Text, i, i, from);
                            if inside {
                                templates.push(0);
                                i = end + 2;
                            } else {
                                i = end + 1;
                            }
                            continue;
                        }
                        *open -= 1;
                    }
                }
                push!(Kind::Sign(b), i, i + 1, line);
                i += 1;
            }
        }
    }
    Lexed { tokens, opening }
}

fn until_line(bytes: &[u8], from: usize) -> usize {
    bytes[from..].iter().position(|&b| b == b'\n').map_or(bytes.len(), |n| from + n)
}

/// The end of a piece of template, and whether it stops at a `${`.
fn template(bytes: &[u8], mut i: usize, line: &mut u32) -> (usize, bool) {
    while i < bytes.len() {
        match bytes[i] {
            b'\\' => i += 1,
            b'`' => return (i, false),
            b'$' if bytes.get(i + 1) == Some(&b'{') => return (i, true),
            b'\n' => *line += 1,
            _ => {}
        }
        i += 1;
    }
    (bytes.len(), false)
}

/// Whether a slash here starts a regular expression and not a division.
fn regex_here(tokens: &[Token]) -> bool {
    match tokens.last() {
        None => true,
        Some(t) => match t.kind {
            Kind::Sign(s) => !matches!(s, b')' | b']' | b'}'),
            Kind::Word => matches!(t.text, "return" | "typeof" | "case" | "in" | "of" | "delete" | "void"),
            Kind::Text => false,
        },
    }
}
