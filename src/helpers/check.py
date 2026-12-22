# Asks jedi what the members written after a dot refer to: x.save() where x comes from anywhere.
# Python is not compiled, so this adds to what the imports already say and never replaces it.
# Argument: the project's folder. The files come by standard input. Prints the same lines as check.cs.
import ast
import multiprocessing
import os
import sys

try:
    import jedi
except ImportError:
    jedi = None


def tree(path):
    try:
        with open(path, "rb") as file:
            return ast.parse(file.read())
    except (OSError, SyntaxError, ValueError):
        return None


def defines(path):
    found = set()
    for node in ast.walk(tree(path) or ast.Module([], [])):
        if isinstance(node, (ast.FunctionDef, ast.AsyncFunctionDef, ast.ClassDef)):
            found.add(node.name)
        elif isinstance(node, ast.Attribute) and isinstance(node.ctx, ast.Store):
            found.add(node.attr)
    return found


def start(folder, names):
    global project, known
    project, known = jedi.Project(folder), names


def check(path):
    rows, seen, lost = [], set(), set()
    code = tree(path)
    if code is None:
        return path, rows
    script = jedi.Script(path=path, project=project)
    for node in ast.walk(code):
        if not isinstance(node, ast.Attribute) or node.attr not in known:
            continue
        # The same text means the same thing often enough to ask only once
        text = ast.dump(node)
        if text in seen:
            continue
        seen.add(text)
        lines = script._code_lines
        row = lines[node.end_lineno - 1].encode("utf-8")[:node.end_col_offset].decode("utf-8", "replace")
        try:
            places = script.goto(node.end_lineno, len(row) - 1, follow_imports=True)
        except Exception:  # jedi gives up on some code in many different ways
            continue
        for place in places:
            to = place.module_path
            if to and str(to) != path and (node.attr, str(to)) not in lost:
                lost.add((node.attr, str(to)))
                rows.append((node.end_lineno, node.attr, str(to)))
    return path, rows


if __name__ == "__main__":
    if jedi is None:
        sys.exit("jedi is not installed: pip install jedi")
    sys.stdout.reconfigure(encoding="utf-8")
    paths = [line for line in sys.stdin.buffer.read().decode("utf-8").splitlines() if line]
    workers = max(1, min(len(paths), (os.cpu_count() or 2) - 2, 16))
    with multiprocessing.Pool(workers) as pool:
        names = set().union(*pool.map(defines, paths))
    with multiprocessing.Pool(workers, start, (sys.argv[1], names)) as pool:
        for path, rows in pool.imap_unordered(check, paths):
            print(f"f\t0\t{path}")
            for line, name, to in rows:
                print(f"u\t{line}\t{name}\t{to}")
