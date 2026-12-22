//! Small made-up projects, one for each thing the map has to see.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use ripplemap::{Ask, Live, Map};
use serde_json::{json, Value};

struct Project(PathBuf);

impl Project {
    fn new(files: &[(&str, &str)]) -> Project {
        static COUNT: AtomicUsize = AtomicUsize::new(0);
        let name = format!("ripplemap-test-{}-{}", std::process::id(), COUNT.fetch_add(1, Ordering::Relaxed));
        let project = Project(std::env::temp_dir().join(name));
        for (path, text) in files {
            project.write(path, text);
        }
        project
    }

    fn write(&self, path: &str, text: &str) {
        let path = self.0.join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    fn live(&self) -> Live {
        let mut live = Live::new(&self.0, Vec::new(), false);
        live.refresh().unwrap();
        live
    }

    fn map(&self) -> std::sync::Arc<Map> {
        self.live().map()
    }
}

impl Drop for Project {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// "a.py > b.py: name name" for each link
fn links(map: &Map) -> Vec<String> {
    let mut found: Vec<String> = map.edges.iter().map(|e| {
        let names: Vec<&str> = e.names.iter().map(|n| n.0.as_str()).filter(|n| !n.is_empty()).collect();
        format!("{} > {}: {}", map.files[e.from].path, map.files[e.to].path, names.join(" ")).trim_end_matches([' ', ':']).to_owned()
    }).collect();
    found.sort();
    found
}

fn joined(files: &[(&str, &str)]) -> Vec<String> {
    links(&Project::new(files).map())
}

#[test]
fn python_names_are_followed_through_imports() {
    let files = [
        ("app/__init__.py", ""),
        ("app/store.py", "\"\"\"Keeps things.\"\"\"\nLIMIT = 3\ndef read(x):\n    return x\ndef unused():\n    pass\n"),
        ("app/main.py", "from . import store\nfrom .shape import Circle as Round, draw\n\nprint(store.read(store.LIMIT))\ndraw(Round())\n"),
        ("app/shape.py", "class Circle:\n    pass\ndef draw(c):\n    # store.read is only mentioned here\n    pass\n"),
        ("tests/test_store.py", "import app.store as kept\nkept.read(f\"{kept.LIMIT}\")\n"),
    ];
    let project = Project::new(&files);
    let map = project.map();
    assert_eq!(links(&map), ["app/main.py > app/shape.py: Circle draw", "app/main.py > app/store.py: LIMIT read",
                             "tests/test_store.py > app/store.py: LIMIT read"]);
    let store = map.find("store.py").unwrap();
    assert_eq!(map.files[store].about, "Keeps things.");
    let impact = map.impact(store, None).unwrap();
    assert!(impact.contains("Tests to run: tests/test_store.py"), "{impact}");
    assert!(map.impact(store, Some("unused")).unwrap().contains("No other file uses it"));
    assert!(map.impact(store, Some("rea")).unwrap_err().contains("it defines read"));
}

#[test]
fn javascript_imports_and_plain_scripts() {
    assert_eq!(joined(&[
        ("src/a.ts", "import { save } from './lib/disk';\nconst x = await import('./late.js');\nsave(`${x}`);\n"),
        ("src/lib/disk.ts", "export async function save(what) { return /[/'\"]/.test(what); }\nexport const other = 1;\n"),
        ("src/late.js", "export default 1;\n"),
    ]), ["src/a.ts > src/late.js", "src/a.ts > src/lib/disk.ts: save"]);
    assert_eq!(joined(&[
        ("web/index.html", "<script src=\"/one.js\"></script>"),
        ("web/one.js", "drawChart(1);\n"),
        ("web/two.js", "function drawChart(n) {}\n"),
    ]), ["web/index.html > web/one.js", "web/one.js > web/two.js: drawChart"]);
}

#[test]
fn a_page_is_joined_to_the_server_that_answers_it() {
    assert_eq!(joined(&[
        ("server.py", "def handle(path):\n    if path == \"/api/users\":\n        return 1\n"),
        ("page.js", "fetch(\"/api/users?all=1\");\n"),
        // The same address on somebody else's server
        ("client.py", "def ask(base):\n    return get(base + \"/api/users\")\n"),
    ]), ["page.js > server.py: /api/users"]);
}

#[test]
fn rust_modules_and_paths() {
    assert_eq!(joined(&[
        ("src/main.rs", "mod draw;\nmod store;\nfn main() { draw::circle(); let c: &'static str = \"store::load\"; }\n"),
        ("src/draw.rs", "use crate::store::{self, load_all};\npub fn circle() { load_all(); let q = 'x'; }\n"),
        ("src/store/mod.rs", "pub fn load_all() {}\n"),
    ]), ["src/draw.rs > src/store/mod.rs: load_all", "src/main.rs > src/draw.rs: circle", "src/main.rs > src/store/mod.rs"]);
}

#[test]
fn a_header_leads_to_its_source() {
    let project = Project::new(&[
        ("engine.h", "#pragma once\nvoid start_engine(int power);\n"),
        ("engine.cpp", "#include \"engine.h\"\nvoid start_engine(int power) { }\n"),
        ("main.cpp", "#include \"engine.h\"\n#include <vector>\nint main() { start_engine(3); }\n"),
    ]);
    let map = project.map();
    let reached = map.reached(map.find("engine.cpp").unwrap());
    assert!(reached.iter().any(|r| map.files[r.0].path == "main.cpp"), "a change in the source reaches who includes the header");
}

#[test]
fn names_of_a_library_are_not_the_projects() {
    let map = joined(&[
        ("Editor.cs", "public class Editor {\n    public string Label { get; set; }\n    public void OpenPalette() { }\n}\n"),
        // Label here is the control of the game engine
        ("Menu.cs", "public class Menu {\n    Label title = new Label();\n}\n"),
        ("Main.cs", "public class Main {\n    Editor editor;\n    void Go() { editor.OpenPalette(); editor.Label = \"x\"; }\n}\n"),
    ]);
    assert_eq!(map, ["Main.cs > Editor.cs: Editor Label OpenPalette"]);
}

#[test]
fn other_languages() {
    for (user, text, used, defines, name) in [
        ("Main.java", "import shop.Cart;\nclass Main { Cart cart; }\n", "shop/Cart.java", "package shop;\npublic class Cart { }\n", "Cart"),
        ("main.go", "package main\nfunc main() { LoadPrices() }\n", "prices.go", "package main\nfunc LoadPrices() {}\n", "LoadPrices"),
        ("index.php", "<?php require_once __DIR__ . '/cart.php';\nadd_item(1);\n", "cart.php", "<?php\nfunction add_item($x) { }\n", "add_item"),
        ("main.rb", "require_relative 'cart'\nShoppingCart.new # it's fine\n", "cart.rb", "class ShoppingCart\nend\n", "ShoppingCart"),
        ("main.swift", "let c = ShoppingCart()\n", "Cart.swift", "struct ShoppingCart { }\n", "ShoppingCart"),
        ("lib/main.dart", "import 'package:shop/cart.dart';\nfinal c = ShoppingCart();\n", "lib/cart.dart", "class ShoppingCart { }\n", "ShoppingCart"),
        ("main.lua", "local cart = require(\"shop.cart\")\ncart.addItem()\n", "shop/cart.lua", "-- the cart\nfunction M.addItem()\nend\n", "addItem"),
        ("Main.kt", "fun main() { loadPrices() }\n", "Prices.kt", "fun loadPrices() = 1\n", "loadPrices"),
        ("Main.scala", "object Main { loadPrices() }\n", "Prices.scala", "object Prices {\n  def loadPrices() = 1\n}\n", "loadPrices"),
        ("run.sh", "# it's a script\nsource ./tools.sh\nload_prices $#\n", "tools.sh", "load_prices() {\n  echo 1\n}\n", "load_prices"),
        ("run.ps1", ". .\\tools.ps1\nGet-Prices\n", "tools.ps1", "function Get-Prices { 1 }\n", "Get-Prices"),
        ("main.pl", "use Shop::Cart;\nadd_item();\n", "Shop/Cart.pm", "package Shop::Cart;\nsub add_item { }\n", "add_item"),
        ("main.R", "load_prices(1)\n", "prices.R", "load_prices <- function(x) x\n", "load_prices"),
        ("main.jl", "include(\"prices.jl\")\nload_prices()\n", "prices.jl", "function load_prices()\nend\n", "load_prices"),
        ("main.ex", "defmodule Main do\n  ShoppingCart.add()\nend\n", "cart.ex", "defmodule Shop.ShoppingCart do\nend\n", "ShoppingCart"),
        ("main.zig", "const cart = @import(\"cart.zig\");\npub fn main() void { cart.addItem(); }\n", "cart.zig", "pub fn addItem() void {}\n", "addItem"),
        ("Main.vb", "Module Main\n  ' it's a note\n  Dim c As New ShoppingCart\nEnd Module\n", "Cart.vb", "Public Class ShoppingCart\nEnd Class\n", "ShoppingCart"),
        ("Main.hs", "import qualified Shop.Cart as C\nmain = loadPrices\n", "Shop/Cart.hs", "module Shop.Cart where\nloadPrices :: Int\nloadPrices = 1\n", "loadPrices"),
        ("player.gd", "extends Node\nfunc go():\n\tvar e = EnemyShip.new()\n", "enemy.gd", "class_name EnemyShip\n", "EnemyShip"),
        ("main.frag", "#include \"noise.glsl\"\nvoid main() { soft_noise(1.0); }\n", "noise.glsl", "float soft_noise(float x) { return x; }\n", "soft_noise"),
    ] {
        let found = joined(&[(user, text), (used, defines)]);
        assert!(found.iter().any(|l| l.starts_with(&format!("{user} > {used}: ")) && l.split([' ', ':']).any(|w| w == name)),
                "{user}: {found:?}");
    }
}

#[test]
fn notes_and_files_named_in_text() {
    assert_eq!(joined(&[
        ("notes/plan.md", "# The plan\nChange `src/tool.py` first, then see [[ideas]].\n"),
        ("notes/ideas.md", "None yet\n"),
        ("src/tool.py", "open(\"data/list.json\")\n"),
        ("data/list.json", "{}"),
    ]), ["notes/plan.md > notes/ideas.md", "notes/plan.md > src/tool.py", "src/tool.py > data/list.json"]);
}

#[test]
fn the_map_follows_the_disk() {
    let project = Project::new(&[("a.py", "import b\nb.one()\n"), ("b.py", "def one():\n    pass\n")]);
    let mut live = project.live();
    assert!(!live.refresh().unwrap(), "nothing changed");
    project.write("c.py", "import b\nb.one()\n");
    assert!(live.refresh().unwrap());
    assert_eq!(links(&live.map()).len(), 2);
    assert!(live.changed.contains_key("c.py") && !live.changed.contains_key("a.py"));
    project.write("a.py", "print('it no longer uses anything')\n");
    std::fs::remove_file(project.0.join("c.py")).unwrap();
    assert!(live.refresh().unwrap());
    assert!(links(&live.map()).is_empty());
}

#[test]
fn ignored_and_generated_folders_stay_out() {
    let project = Project::new(&[(".gitignore", "private/\n"), ("a.py", ""), ("private/b.py", ""), ("node_modules/x/c.js", ""),
                                 ("app/app.csproj", ""), ("app/bin/d.cs", ""), ("src/bin/e.rs", "")]);
    let map = project.map();
    let paths: Vec<&str> = map.files.iter().map(|f| f.path.as_str()).collect();
    assert_eq!(paths, ["a.py", "app/app.csproj", "src/bin/e.rs"]);
}

#[test]
fn one_folder_at_a_time_and_several_at_once() {
    let one = Project::new(&[("gui/window.py", "from core import engine\nengine.run()\n"), ("core/engine.py", "def run():\n    pass\n"),
                             ("core/other.py", "")]);
    let map = one.map();
    let core = map.answer(&Ask::Overview(Some("core".into())), "text").unwrap();
    assert!(core.contains("engine.py") && !core.contains("window.py"), "{core}");
    assert!(map.answer(&Ask::Summary(Some("nowhere".into())), "text").is_err());
    let two = Project::new(&[("tool.py", "")]);
    let mut live = Live::of(&[one.0.clone(), two.0.clone()], Vec::new(), false);
    live.refresh().unwrap();
    let map = live.map();
    assert_eq!(map.files.len(), 4);
    assert_eq!(links(&map).len(), 1, "imports work under the name of each folder");
    assert_eq!(map.folder(two.0.to_str().unwrap()).unwrap(), format!("{}/", two.0.file_name().unwrap().to_str().unwrap()));
}

#[test]
fn every_question_in_every_format() {
    let project = Project::new(&[("a.py", "import b\nb.one()\n"), ("b.py", "\"\"\"Says \"one\", or two.\"\"\"\ndef one():\n    pass\n"),
                                 ("README.md", "# Thing\n\nA thing that counts to one and stops there.\n")]);
    let map = project.map();
    let b = || "b.py".to_owned();
    for ask in [Ask::Summary(None), Ask::Overview(None), Ask::File(b()), Ask::Impact(b(), None), Ask::Impact(b(), Some("one".into())),
                Ask::Brief(b()), Ask::Path("a.py".into(), b()), Ask::Links(None), Ask::Links(Some(b()))] {
        for format in ripplemap::data::FORMATS {
            let text = map.answer(&ask, format).unwrap();
            assert!(!text.is_empty(), "{ask:?} {format}");
        }
    }
    let data: Value = serde_json::from_str(&map.answer(&Ask::File(b()), "json").unwrap()).unwrap();
    assert_eq!(data["used_by"], json!([{"file": "a.py", "how": "code", "names": [{"name": "one", "line": 2}]}]));
    assert_eq!(map.answer(&Ask::Find("one".into()), "csv").unwrap(), "file,line,name,used_by\nb.py,2,one,1");
    assert_eq!(map.answer(&Ask::Links(None), "mermaid").unwrap(), "flowchart LR\n  f0[\"a.py\"]\n  f1[\"b.py\"]\n  f0 --> f1");
    assert!(map.answer(&Ask::File(b()), "yaml").unwrap().contains("about: \"Says \\\"one\\\", or two.\""));
    assert!(map.answer(&Ask::Summary(None), "text").unwrap().contains("A thing that counts to one"));
    assert!(map.answer(&Ask::Summary(None), "xls").is_err());
}

#[test]
fn an_agent_can_ask_over_mcp() {
    let project = Project::new(&[("a.py", "import b\nb.one()\n"), ("b.py", "def one():\n    pass\n")]);
    let other = Project::new(&[("elsewhere.py", "")]);
    let mut maps = ripplemap::mcp::Maps::new(project.live());
    let mut ask = |arguments: Value| {
        let message = json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {"name": "code_map", "arguments": arguments}});
        ripplemap::mcp::answer(&mut maps, &message).unwrap()["result"].clone()
    };
    let text = |r: &Value| r["content"][0]["text"].as_str().unwrap().to_owned();
    assert!(text(&ask(json!({"action": "impact", "file": "b.py"}))).contains("a.py  one:2"));
    project.write("new.py", "import b\nb.one()\n");
    assert!(text(&ask(json!({"action": "impact", "file": "b.py"}))).contains("new.py  one:2"), "it sees what was just written");
    assert!(text(&ask(json!({"action": "overview", "folder": other.0}))).contains("elsewhere.py"));
    assert_eq!(ask(json!({"action": "file", "file": "zzz"}))["isError"], true);
    assert!(ripplemap::mcp::answer(&mut maps, &json!({"method": "notifications/initialized"})).is_none());
}

#[test]
fn no_file_is_too_big_nor_any_line_too_long() {
    let rows = "0.5, 1.25, 3e.8, \"x\"\n".repeat(200_000);
    let project = Project::new(&[
        ("data.json", &format!("{rows}\"src/tool.py\"\n{rows}")),
        ("page.html", &format!("<!--{}--><script src=\"one.js\"></script>", "x ".repeat(4000))),
        ("one.js", ""),
        ("src/tool.py", "def go():\n    pass\n"),
        ("src/huge.py", &format!("import tool\nVALUES = [\n{}]\ntool.go()\n", "    12345678,\n".repeat(200_000))),
        (".github/workflows/test.yml", "run: python src/tool.py\n"),
        (".cache/other.py", "import tool\n"),
    ]);
    let map = project.map();
    assert_eq!(links(&map), [".github/workflows/test.yml > src/tool.py", "data.json > src/tool.py", "page.html > one.js",
                             "src/huge.py > src/tool.py: go"]);
    let data = map.edges.iter().find(|e| map.files[e.from].path == "data.json").unwrap();
    assert_eq!((data.names[0].1, map.files[data.from].lines), (200_001, 400_001), "the line is the one of the whole file");
    assert_eq!(map.files.len(), 6);
}

#[test]
fn half_written_files_do_not_stop_it() {
    for (path, text) in [("a.py", "def f(:\n  \"\"\"never closed"), ("b.js", "`${ {a:1} }${`"), ("c.rs", "r##\"x"), ("d.cs", "@\"x\"\""),
                         ("e.ts", "/* open"), ("f.lua", "--[[ open"), ("g.rs", "'\\"), ("h.py", "from . import (a,\n"), ("i.hs", "'\\"),
                         ("j.sh", "'"), ("k.js", "x = `ß${"), ("l.rs", "use a::{b::{c,"), ("m.jl", "ß'"), ("n.zig", "'ß'")] {
        let map = Project::new(&[(path, text)]).map();
        assert_eq!(map.files[0].path, path);
    }
    assert!(Live::new(Path::new("not-here"), Vec::new(), false).refresh().is_err());
}
