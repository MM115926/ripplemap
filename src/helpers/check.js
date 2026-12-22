// Asks a project's own TypeScript what every name refers to.
// Arguments: pairs of typescript.js and tsconfig.json. Prints the same lines as check.cs.
const path = require("path");
const out = [];
const done = new Set();
let read = 0;

function program(ts, config, seen) {
  if (seen.has(config)) return;
  seen.add(config);
  const host = { ...ts.sys, onUnRecoverableConfigFileDiagnostic: (d) => { throw new Error(ts.flattenDiagnosticMessageText(d.messageText, " ")); } };
  const parsed = ts.getParsedCommandLineOfConfigFile(config, {}, host);
  for (const other of parsed.projectReferences ?? []) program(ts, ts.resolveProjectReferencePath(other), seen);
  if (!parsed.fileNames.length) return;
  const made = ts.createProgram(parsed.fileNames, { ...parsed.options, noEmit: true, composite: false, incremental: false });
  const checker = made.getTypeChecker();
  for (const file of made.getSourceFiles()) {
    const own = path.resolve(file.fileName);
    if (done.has(own) || made.isSourceFileFromExternalLibrary(file) || made.isSourceFileDefaultLibrary(file) || own.includes("node_modules")) continue;
    done.add(own);
    const uses = new Map();
    const add = (node, name, to) => {
      to = path.resolve(to);
      const key = name + "\t" + to;
      if (to !== own && !to.includes("node_modules") && !uses.has(key)) uses.set(key, file.getLineAndCharacterOfPosition(node.getStart(file)).line + 1);
    };
    const visit = (node) => {
      if (ts.isIdentifier(node) || ts.isPrivateIdentifier(node)) {
        let symbol = ts.isShorthandPropertyAssignment(node.parent) ? checker.getShorthandAssignmentValueSymbol(node.parent) : checker.getSymbolAtLocation(node);
        if (symbol && symbol.flags & ts.SymbolFlags.Alias) symbol = checker.getAliasedSymbol(symbol);
        for (const place of symbol?.declarations ?? []) {
          add(node, ts.isSourceFile(place) ? "" : symbol.name === "default" ? node.text : symbol.name, place.getSourceFile().fileName);
        }
      } else if (ts.isStringLiteralLike(node)) {
        // The file named by an import, whatever it takes from it
        const place = checker.getSymbolAtLocation(node)?.declarations?.[0];
        if (place && ts.isSourceFile(place)) add(node, "", place.fileName);
      }
      ts.forEachChild(node, visit);
    };
    visit(file);
    const wrong = made.getSyntacticDiagnostics(file).length + made.getSemanticDiagnostics(file).length;
    out.push(`f\t${wrong ? 0 : 1}\t${own}`);
    for (const [key, line] of uses) out.push(`u\t${line}\t${key}`);
  }
  read++;
}

const args = process.argv.slice(2);
for (let n = 0; n < args.length; n += 2) {
  try {
    const ts = require(args[n]);
    if (!ts.createProgram) throw new Error(`TypeScript ${ts.version ?? ""} cannot be asked from a script`);
    program(ts, args[n + 1], new Set());
  } catch (error) {
    console.error(`${args[n + 1]}: ${error.message}`);
  }
}
process.stdout.write(out.join("\n") + "\n");
process.exitCode = read ? 0 : 1;
