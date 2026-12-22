# ripplemap

See what a change reaches. ripplemap reads a project and tells you which files use which, down to the function and the line: as short answers for a coding agent or a terminal, and as a live drawing for you.

![A whole project drawn as a map: one dot per file, one colour per folder](docs/images/whole-project.png)

Pick a file and you get what it uses on the left, and who depends on it on the right:

![One file in the middle, the files it uses on the left and the files that use it on the right](docs/images/one-file.png)

## Features

- **Nothing to set up.** One program, no index to build, no files added to your project. Point it at a folder.
- **Always current.** Every answer looks at the disk first, and only what changed is read again. The window redraws itself and lights up the files that just changed; drag a file to put it where you want.
- **Proved, if you want.** It can also ask the C#, TypeScript, Rust or Python tools of your PC what each name really refers to, beside the map and only when the code changes. See [Compiler check](#compiler-check).
- **Fast.** On a 24-thread PC with the files already in the disk cache: 430 files in 21 ms, 9,153 files in a quarter of a second, and 4 to 36 ms to notice that nothing changed.
- **Ask for as much as you need**: what the project is about, one folder, one file, one function, or several folders joined in one map.
- **Tells you what to test.** `impact` lists the files a change reaches, the tests that cover it, the notes that mention it and the files that usually change in the same commits.
- **Sees across languages.** A page that calls `/api/users` is joined to the server that answers it, a script to the file it opens, a note to the code it talks about, with `[[links]]` between notes too.
- **Your format**: text, JSON, YAML, Markdown, CSV, Mermaid or Graphviz DOT.

Languages: Python, JavaScript, TypeScript (Vue and Svelte too), Rust, C, C++, C#, Java, Kotlin, Go, PHP, Ruby, Swift, Dart, Lua, Scala, GDScript, Shell, PowerShell, Perl, R, Julia, Elixir, Zig, Visual Basic, Haskell and shaders. In other text files (Markdown, HTML, JSON, YAML, project files…) it follows the file names they mention.

## Install

With [Rust](https://rustup.rs) installed:

```
cargo install --git https://github.com/MM115926/ripplemap
```

Add `--no-default-features` for the terminal program alone, without the window.

## Use

```
ripplemap                          what the project is about
ripplemap overview src/net         every file of one folder
ripplemap file server.py           one file: what it defines, uses and is used by
ripplemap impact server.py start   who uses that function, and where
ripplemap find login               files and functions called like that
ripplemap path app.js store.py     how one leads to the other
ripplemap links src -f mermaid     the links, ready to paste in a README
ripplemap open                     the window
```

`-C FOLDER` maps another folder; repeat it to join several. `-f FORMAT` chooses how the answer is written. `ripplemap --help` has the rest.

```
$ ripplemap impact argos/memory.py
argos/memory.py (73 lines): What Argos keeps from one message to the next, in Markdown files anyone can edit.
Used by (what it uses, and the line):
  argos/agent.py  prompt:417, change:720
  argos/server.py  SCOPES:218, read:218, write:362, path:385
Tests to run: tests/test_argos.py
```

### Compiler check

Reading the text is quick and works everywhere, but some links can only be known by compiling. The first time you map a project, the window and the terminal ask whether to turn this on for it; `ripplemap check on` and `check off` change it later.

| Language | What is asked | What it needs |
| --- | --- | --- |
| C# | the compiler of the .NET SDK | .NET SDK 8 or later, and the project restored |
| TypeScript, and JavaScript in the same project | the project's own TypeScript | Node.js, a `tsconfig.json`, `npm install` done |
| Rust | rust-analyzer | `rustup component add rust-analyzer` |
| Python | jedi, for members such as `x.save()` | `pip install jedi` |

- It runs beside the map, a few seconds after the code or its project files change. Changes in anything else do not start it.
- A file that changed since the last check is read as usual until the next one ends, so answers never wait.
- In C# and TypeScript, a file without errors shows only the links its compiler proved. In Rust, in Python and in files with errors, the check adds links and what was read stays.
- **It runs the project's build files** (MSBuild targets, Rust build scripts), so turn it on only for projects you trust. An agent that uses the MCP server cannot turn it on.
- What it finds is kept in `%LOCALAPPDATA%\ripplemap` or `~/.cache/ripplemap` (`RIPPLEMAP_HOME` changes it). Nothing is written in your project.

As an example, in a C# game with 136 source files it took 6 seconds, removed 43 links that were not real and added 127 that reading had missed.

### In a coding agent

`ripplemap mcp` is an MCP server with one tool, `code_map`. For any client that takes this kind of configuration:

```json
{"mcpServers": {"ripplemap": {"command": "ripplemap", "args": ["mcp", "-C", "path/to/project"]}}}
```

Without `-C` it maps the folder it is started in. The agent can also ask about any other folder of the disk by its path.

If your agent reads skills (a folder with a `SKILL.md`), copy [`skills/ripplemap`](skills/ripplemap) to its skills folder instead: it teaches it when to ask and which command to use, without a server.

### In your own program

```toml
ripplemap = { git = "https://github.com/MM115926/ripplemap", default-features = false }
```

```rust
let mut live = ripplemap::Live::new("path/to/project".as_ref(), Vec::new(), true);
live.refresh()?; // again whenever you want: it only reads what changed
println!("{}", live.map().answer(&ripplemap::Ask::File("main.rs".into()), "json")?);
```

With the `gui` feature, `ripplemap::panel::Panel` is the live drawing as an [egui](https://github.com/emilk/egui) widget: create it and call `ui`.

## Limits

Without the [compiler check](#compiler-check), it reads code the way a careful person skims it. Imports are followed exactly in Python, JavaScript, TypeScript, Rust, Java, Kotlin and C, and by their quoted path in most of the others. Where a language does not name files (C#, Go, Swift…), a file is joined to another when it uses a name that only the other one defines, so a name defined in several files is skipped and one shared with a library can give a link too many. Calls built at run time are not seen. No file is too big to be read, but these are left out: whatever `.gitignore` names, hidden files (except those of GitHub, GitLab, CircleCI, Husky and VS Code), lock files, and formats that are neither code nor project text, such as `.csv` or `.log`, which appear in the map without links.

## Build

```
cargo build --release
cargo test
```

| Path | What it is |
| --- | --- |
| `src/lex.rs`, `src/read.rs` | One pass over a file: its names, imports, addresses and mentioned files |
| `src/map.rs` | Joins the files of a project |
| `src/live.rs` | Keeps the map up with the disk |
| `src/check.rs`, `src/helpers/` | The compiler check, and the small programs that ask each compiler |
| `src/say.rs`, `src/data.rs` | The answers, in words and in the other formats |
| `src/view.rs`, `src/panel.rs` | Where each file goes in the drawing, and the widget |
| `src/mcp.rs` | The MCP server |

[MIT](LICENSE)
