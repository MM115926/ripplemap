//! See what a change reaches: which files of a project use which, read straight from the code.

pub mod check;
pub mod data;
pub mod lex;
pub mod live;
pub mod map;
pub mod mcp;
pub mod read;
mod say;
pub mod view;
#[cfg(feature = "gui")]
pub mod panel;

pub use data::Ask;
pub use live::Live;
pub use map::Map;

use std::path::PathBuf;

pub const HELP: &str = "\
ripplemap: which files of a project use which, and what a change reaches

  ripplemap [summary [FOLDER]]    what the project, or a part of it, is about
  ripplemap overview [FOLDER]     every folder and file, the ones others lean on first
  ripplemap file FILE             one file only: what it defines, uses and is used by
  ripplemap impact FILE [NAME]    what a change in it (or in one name) reaches, and the tests to run
  ripplemap find TEXT             files and definitions called like that
  ripplemap path FILE FILE        how one leads to the other
  ripplemap links [FILE|FOLDER]   the links themselves
  ripplemap brief FILE            who uses it, in one line
  ripplemap open [FILE]           the drawing, in a window that follows the changes
  ripplemap check [on|off|now]    also ask the language's own compiler, each time the code changes. It runs the
                                  project's build files: turn it on only for projects you trust
  ripplemap mcp                   an MCP server, for coding agents

Options:
  -C FOLDER                       what to map (default: this folder). Repeat it to join several
  -f, --format FORMAT             text, json, yaml, markdown, csv, mermaid or dot
  --notes NAME=FILE.md            notes kept outside the project
  --time                          how long it took";

/// What the arguments ask for: the folder, the notes and the words of the command.
pub struct Asked {
    pub roots: Vec<PathBuf>,
    pub notes: map::Notes,
    pub words: Vec<String>,
    pub format: String,
    timed: bool,
}

pub fn asked(args: &[String]) -> Result<Asked, String> {
    let mut asked = Asked { roots: Vec::new(), notes: Vec::new(), words: Vec::new(), format: String::new(), timed: false };
    let mut rest = args.iter();
    while let Some(arg) = rest.next() {
        match arg.as_str() {
            "-C" => asked.roots.push(rest.next().ok_or("-C needs a folder")?.into()),
            "--notes" => {
                let (name, file) = rest.next().and_then(|n| n.split_once('=')).ok_or("--notes needs NAME=FILE.md")?;
                asked.notes.push((name.to_owned(), PathBuf::from(file)));
            }
            "-f" | "--format" => asked.format = rest.next().ok_or("--format needs a format")?.clone(),
            "--json" => asked.format = "json".into(),
            "--time" => asked.timed = true,
            "-h" | "--help" => asked.words = vec!["help".into()],
            _ => asked.words.push(arg.clone()),
        }
    }
    if asked.roots.is_empty() {
        asked.roots.push(".".into());
    }
    for root in &mut asked.roots {
        *root = root.canonicalize().map_err(|_| format!("{} is not a folder", root.display()))?;
    }
    Ok(asked)
}

/// Runs a command as the terminal would and returns what it prints.
pub fn run(args: &[String]) -> Result<String, String> {
    let asked = asked(args)?;
    let words: Vec<&str> = asked.words.iter().map(String::as_str).collect();
    if words == ["help"] {
        return Ok(HELP.to_owned());
    }
    let start = std::time::Instant::now();
    let mut live = Live::of(&asked.roots, asked.notes, matches!(words.first(), None | Some(&"impact" | &"mcp" | &"summary")));
    if words.first() == Some(&"check") {
        return check(&asked.roots, live, &words[1..]);
    }
    if words == ["mcp"] {
        mcp::serve(live);
        return Ok(String::new());
    }
    live.refresh()?;
    let map = live.map();
    let scanned = start.elapsed();
    let text = match words.as_slice() {
        // The drawing with its positions, for a program that shows it
        ["view"] => map.view_json(None).to_string(),
        ["view", file] => map.view_json(Some(map.find(file)?)).to_string(),
        _ => map.answer(&question(&words)?, &asked.format)?,
    };
    if !asked.timed {
        return Ok(text);
    }
    let answered = start.elapsed();
    live.refresh()?;
    Ok(format!("{text}\n\nRead {} files in {scanned:.1?}, answered in {answered:.1?}, looked for changes in {:.1?}",
               map.files.len(), start.elapsed() - answered))
}

fn check(roots: &[PathBuf], mut live: Live, words: &[&str]) -> Result<String, String> {
    match words {
        [] => {}
        ["on" | "off"] => live.check(words == ["on"])?,
        // The check itself, started by another ripplemap
        ["quietly"] => return roots.iter().try_for_each(|r| check::run(r)).map(|_| String::new()),
        ["now"] => {
            live.check(true)?;
            roots.iter().try_for_each(|r| check::run(r))?;
        }
        _ => return Err("check on, check off or check now".into()),
    }
    live.refresh()?;
    let map = live.map();
    Ok(match (&map.compiler.note, map.compiler.offer.as_slice()) {
        (note, _) if !note.is_empty() => note.clone(),
        (_, []) => if words == ["on"] { "There is nothing here that can be checked".into() } else { "Off".into() },
        (_, offer) => format!("Off. {} can be checked: ripplemap check on", offer.join(" and ")),
    })
}

/// The languages this project's compilers could check, if nobody has said yes or no yet. For a program to ask its user.
pub fn offer(args: &[String]) -> Option<(Vec<PathBuf>, String)> {
    let asked = asked(args).ok()?;
    if matches!(asked.words.first().map(String::as_str), Some("check" | "mcp" | "help" | "view")) || !asked.format.is_empty() {
        return None;
    }
    let mut live = Live::of(&asked.roots, Vec::new(), false);
    live.refresh().ok()?;
    let names = live.map().compiler.offer.join(", ");
    Some((asked.roots, names)).filter(|o| !o.1.is_empty())
}

fn question(words: &[&str]) -> Result<Ask, String> {
    let own = |text: &str| text.to_owned();
    Ok(match words {
        [] | ["summary"] => Ask::Summary(None),
        ["summary", part] => Ask::Summary(Some(own(part))),
        ["overview"] => Ask::Overview(None),
        ["overview", part] => Ask::Overview(Some(own(part))),
        ["file", file] => Ask::File(own(file)),
        ["impact", file] => Ask::Impact(own(file), None),
        ["impact", file, name] => Ask::Impact(own(file), Some(own(name))),
        ["brief", file] => Ask::Brief(own(file)),
        ["find", text @ ..] if !text.is_empty() => Ask::Find(text.join(" ")),
        ["path", a, b] => Ask::Path(own(a), own(b)),
        ["links"] => Ask::Links(None),
        ["links", file] => Ask::Links(Some(own(file))),
        other => return Err(format!("I do not know \"{}\"\n\n{HELP}", other.join(" "))),
    })
}
