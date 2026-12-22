//! The map as an MCP server over standard input and output, for any agent that speaks it.

use std::collections::HashMap;
use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};

use serde_json::{json, Value};

use crate::data::{Ask, FORMATS};
use crate::live::Live;

const ABOUT: &str = "Which files of this project use which, read from the code on disk at this moment. summary says what the \
project is about; overview lists every file; file gives one file only (what it defines, uses and is used by); impact, before \
changing a file or one of its functions, says who uses it and at which line and the tests to run; find looks for files and \
definitions by name; path tells how one file leads to another.";

fn text(args: &Value, name: &str) -> String {
    args[name].as_str().unwrap_or("").trim().to_owned()
}

/// The maps in use: the one it was started for and those of the folders asked for.
pub struct Maps {
    own: Live,
    others: HashMap<PathBuf, Live>,
}

impl Maps {
    pub fn new(own: Live) -> Maps {
        Maps { own, others: HashMap::new() }
    }

    fn of(&mut self, folder: &str) -> Result<&mut Live, String> {
        if folder.is_empty() {
            return Ok(&mut self.own);
        }
        let mut roots = Vec::new();
        for one in folder.split('|').map(str::trim).filter(|f| !f.is_empty()) {
            roots.push(Path::new(one).canonicalize().map_err(|_| format!("{one} is not a folder"))?);
        }
        let key: PathBuf = roots.iter().map(|r| r.to_string_lossy()).collect::<Vec<_>>().join("|").into();
        Ok(self.others.entry(key).or_insert_with(|| Live::of(&roots, Vec::new(), true)))
    }
}

fn call(maps: &mut Maps, args: &Value) -> Result<String, String> {
    let live = maps.of(&text(args, "folder"))?;
    live.refresh()?;
    let map = live.map();
    let need = |name: &str| Some(text(args, name)).filter(|t| !t.is_empty()).ok_or(format!("{name} is missing"));
    let name = text(args, "name");
    let part = Some(text(args, "part")).filter(|p| !p.is_empty());
    let ask = match text(args, "action").as_str() {
        "summary" | "" => Ask::Summary(part),
        "overview" => Ask::Overview(part),
        "file" => Ask::File(need("file")?),
        "impact" => Ask::Impact(need("file")?, Some(name).filter(|n| !n.is_empty())),
        "find" => Ask::Find(need("name")?),
        "path" => Ask::Path(need("file")?, need("to")?),
        other => return Err(format!("action is summary, overview, file, impact, find or path, not {other}")),
    };
    map.answer(&ask, &text(args, "format"))
}

/// The answer to one message; None for notifications.
pub fn answer(maps: &mut Maps, message: &Value) -> Option<Value> {
    let id = message.get("id").filter(|id| !id.is_null())?;
    let result = match message["method"].as_str().unwrap_or("") {
        "initialize" => json!({
            "protocolVersion": message["params"]["protocolVersion"].as_str().unwrap_or("2025-06-18"),
            "capabilities": {"tools": {}},
            "serverInfo": {"name": "ripplemap", "version": env!("CARGO_PKG_VERSION")},
        }),
        "ping" => json!({}),
        "tools/list" => json!({"tools": [{
            "name": "code_map", "description": ABOUT, "annotations": {"readOnlyHint": true},
            "inputSchema": {"type": "object", "required": ["action"], "properties": {
                "action": {"type": "string", "enum": ["summary", "overview", "file", "impact", "find", "path"]},
                "file": {"type": "string", "description": "file, impact and path: a file, by its path or its name"},
                "name": {"type": "string", "description": "impact: only this function or class of the file. find: what to look for"},
                "part": {"type": "string", "description": "summary and overview: only this folder of the project"},
                "folder": {"type": "string", "description": "Another folder of the disk to map instead of the project, by its full path; join several with |"},
                "to": {"type": "string", "description": "path: the other file"},
                "format": {"type": "string", "enum": FORMATS, "description": "text (default) is the shortest"},
            }},
        }]}),
        "tools/call" => {
            let (text, failed) = match call(maps, &message["params"]["arguments"]) {
                Ok(text) => (text, false),
                Err(error) => (error, true),
            };
            json!({"content": [{"type": "text", "text": text}], "isError": failed})
        }
        other => return Some(json!({"jsonrpc": "2.0", "id": id, "error": {"code": -32601, "message": format!("No method {other}")}})),
    };
    Some(json!({"jsonrpc": "2.0", "id": id, "result": result}))
}

pub fn serve(own: Live) {
    let mut maps = Maps::new(own);
    let mut out = std::io::stdout();
    for line in std::io::stdin().lock().lines() {
        let Ok(line) = line else { break };
        let Ok(message) = serde_json::from_str::<Value>(&line) else { continue };
        if let Some(reply) = answer(&mut maps, &message) {
            if writeln!(out, "{reply}").and_then(|_| out.flush()).is_err() {
                break;
            }
        }
    }
}
