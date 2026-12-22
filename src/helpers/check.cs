// Asks the C# compiler of the installed .NET SDK what every name of a project refers to.
// Arguments: the compiler's folder, a folder for temporary files, then the .csproj files.
// Prints "f <1 when it has no errors> <file>" and, for that file, "u <line> <name> <file that defines it>".
using System;
using System.Collections.Concurrent;
using System.Collections.Generic;
using System.Collections.Immutable;
using System.Diagnostics;
using System.IO;
using System.Linq;
using System.Reflection;
using System.Runtime.CompilerServices;
using System.Runtime.Loader;
using System.Text;
using System.Text.Json;
using System.Threading.Tasks;
using Microsoft.CodeAnalysis;
using Microsoft.CodeAnalysis.CSharp;
using Microsoft.CodeAnalysis.CSharp.Syntax;
using Microsoft.CodeAnalysis.Diagnostics;

static class Program
{
    static int Main(string[] args)
    {
        AssemblyLoadContext.Default.Resolving += (context, name) =>
        {
            var file = Path.Combine(args[0], name.Name + ".dll");
            return File.Exists(file) ? context.LoadFromAssemblyPath(file) : null;
        };
        Console.OutputEncoding = new UTF8Encoding(false);
        return Check.Run(args[1], args.Skip(2).ToArray());
    }
}

class Loader : IAnalyzerAssemblyLoader
{
    public void AddDependencyLocation(string path) { }
    public Assembly LoadFromPath(string path) => AssemblyLoadContext.Default.LoadFromAssemblyPath(path);
}

class Project
{
    public string File, Error = "";
    public CSharpCommandLineArguments Args;
    public List<string> Uses = new();
    public CSharpCompilation Made;
}

static class Check
{
    [MethodImpl(MethodImplOptions.NoInlining)]
    public static int Run(string temp, string[] files)
    {
        var projects = new Project[files.Length];
        Parallel.For(0, files.Length, new ParallelOptions { MaxDegreeOfParallelism = 6 }, n =>
        {
            projects[n] = new Project { File = Path.GetFullPath(files[n]) };
            try { Ask(projects[n], Path.Combine(temp, "obj" + n) + "/", null); }
            catch (Exception error) { projects[n].Error = error.Message; }
        });
        var known = projects.Where(p => p.Args != null).GroupBy(p => p.File, StringComparer.OrdinalIgnoreCase)
            .ToDictionary(g => g.Key, g => g.First(), StringComparer.OrdinalIgnoreCase);
        foreach (var project in projects.Where(p => p.Args == null))
            Console.Error.WriteLine(Path.GetFileName(project.File) + ": " + project.Error);
        if (known.Count == 0) return 1;

        // A file shared by several projects is told once, clean only if it is in all of them
        var found = new Dictionary<string, (bool Clean, HashSet<(int, string, string)> Uses)>(StringComparer.OrdinalIgnoreCase);
        foreach (var project in known.Values)
        {
            var made = Make(project, known, new HashSet<string>());
            var own = new ConcurrentBag<(string, bool, HashSet<(int, string, string)>)>();
            var real = new HashSet<string>(project.Args.SourceFiles.Select(s => Path.GetFullPath(s.Path)), StringComparer.OrdinalIgnoreCase);
            Parallel.ForEach(made.SyntaxTrees.Where(t => real.Contains(t.FilePath)), tree => own.Add(Read(made, tree)));
            foreach (var (path, clean, uses) in own)
            {
                if (found.TryGetValue(path, out var before)) { before.Uses.UnionWith(uses); found[path] = (before.Clean && clean, before.Uses); }
                else found[path] = (clean, uses);
            }
        }
        var output = new StringBuilder();
        foreach (var (path, (clean, uses)) in found)
        {
            output.Append("f\t").Append(clean ? 1 : 0).Append('\t').Append(path).Append('\n');
            foreach (var (line, name, to) in uses)
                output.Append("u\t").Append(line).Append('\t').Append(name).Append('\t').Append(to).Append('\n');
        }
        Console.Out.Write(output);
        return 0;
    }

    /// What MSBuild would pass to the compiler, without compiling and without writing in the project.
    static void Ask(Project project, string temp, string framework)
    {
        var start = new ProcessStartInfo("dotnet") { WorkingDirectory = Path.GetDirectoryName(project.File), RedirectStandardOutput = true,
            RedirectStandardError = true, UseShellExecute = false, CreateNoWindow = true, StandardOutputEncoding = Encoding.UTF8 };
        foreach (var one in new[] { "msbuild", project.File, "-nologo", "-nodeReuse:false", "-t:Compile", "-p:DesignTimeBuild=true",
            "-p:ProvideCommandLineArgs=true", "-p:SkipCompilerExecution=true", "-p:BuildProjectReferences=false", "-p:SkipCopyBuildProduct=true",
            "-p:IntermediateOutputPath=" + temp.Replace('\\', '/'), "-p:NonExistentFile=__none__", "-getItem:CscCommandLineArgs",
            "-getItem:ProjectReference", "-getProperty:TargetFrameworks" })
            start.ArgumentList.Add(one);
        if (framework != null) start.ArgumentList.Add("-p:TargetFramework=" + framework);
        start.Environment["DOTNET_CLI_UI_LANGUAGE"] = "en";
        using var run = Process.Start(start);
        var errors = run.StandardError.ReadToEndAsync();
        var text = run.StandardOutput.ReadToEnd();
        run.WaitForExit();
        var open = text.IndexOf('{');
        JsonElement data = default;
        try { if (open >= 0) data = JsonDocument.Parse(text[open..]).RootElement; } catch (JsonException) { }
        if (data.ValueKind != JsonValueKind.Object)
            throw new Exception(First(text + "\n" + errors.Result));
        IEnumerable<JsonElement> Items(string name) =>
            data.TryGetProperty("Items", out var items) && items.TryGetProperty(name, out var list) ? list.EnumerateArray() : Array.Empty<JsonElement>();
        var line = Items("CscCommandLineArgs").Select(i => i.GetProperty("Identity").GetString()).ToList();
        if (line.Count == 0)
        {
            var targets = data.TryGetProperty("Properties", out var p) && p.TryGetProperty("TargetFrameworks", out var t) ? t.GetString() : "";
            if (framework == null && !string.IsNullOrWhiteSpace(targets)) { Ask(project, temp, targets.Split(';', StringSplitOptions.RemoveEmptyEntries)[0].Trim()); return; }
            throw new Exception(First(text[..open] + "\n" + errors.Result));
        }
        project.Uses = Items("ProjectReference").Select(i => Path.GetFullPath(i.GetProperty("FullPath").GetString())).ToList();
        project.Args = CSharpCommandLineParser.Default.Parse(line, Path.GetDirectoryName(project.File), null);
    }

    static string First(string text) =>
        text.Split('\n').Select(l => l.Trim()).FirstOrDefault(l => l.Contains("error")) ?? "MSBuild said nothing: run dotnet restore first";

    static IEnumerable<Project> Below(Project project, Dictionary<string, Project> known, HashSet<string> seen)
    {
        foreach (var file in project.Uses)
            if (seen.Add(file) && known.TryGetValue(file, out var other))
            {
                yield return other;
                foreach (var next in Below(other, known, seen)) yield return next;
            }
    }

    static string Name(Project project) =>
        project.Args.CompilationName ?? Path.GetFileNameWithoutExtension(project.Args.OutputFileName ?? project.File);

    static CSharpCompilation Make(Project project, Dictionary<string, Project> known, HashSet<string> making)
    {
        if (project.Made != null) return project.Made;
        making.Add(project.File);
        var below = Below(project, known, new HashSet<string>(StringComparer.OrdinalIgnoreCase)).Where(p => !making.Contains(p.File)).ToList();
        var names = new HashSet<string>(below.Select(Name), StringComparer.OrdinalIgnoreCase);
        var references = project.Args.MetadataReferences
            .Where(r => File.Exists(r.Reference) && !names.Contains(Path.GetFileNameWithoutExtension(r.Reference)))
            .Select(r => (MetadataReference)MetadataReference.CreateFromFile(r.Reference, r.Properties)).ToList();
        references.AddRange(below.Select(p => Make(p, known, new HashSet<string>(making)).ToMetadataReference()));
        var trees = project.Args.SourceFiles.Select(s => Path.GetFullPath(s.Path)).Distinct(StringComparer.OrdinalIgnoreCase).Where(File.Exists)
            .AsParallel().AsOrdered().Select(f => CSharpSyntaxTree.ParseText(File.ReadAllText(f), project.Args.ParseOptions, f)).ToList();
        var made = CSharpCompilation.Create(Name(project), trees, references, project.Args.CompilationOptions
            .WithMetadataReferenceResolver(null).WithStrongNameProvider(null));
        try
        {
            // Code that is written while compiling, such as the signals of a Godot game
            var generators = project.Args.AnalyzerReferences.Where(a => File.Exists(a.FilePath))
                .SelectMany(a => new AnalyzerFileReference(a.FilePath, new Loader()).GetGenerators(LanguageNames.CSharp)).ToImmutableArray();
            if (generators.Length > 0)
            {
                var extra = project.Args.AdditionalFiles.Select(a => (AdditionalText)new Text(a.Path)).ToImmutableArray();
                var options = AnalyzerConfigSet.Create(project.Args.AnalyzerConfigPaths.Where(File.Exists)
                    .Select(c => AnalyzerConfig.Parse(File.ReadAllText(c), c)).ToList());
                CSharpGeneratorDriver.Create(generators, extra, project.Args.ParseOptions, new Options(options))
                    .RunGeneratorsAndUpdateCompilation(made, out var more, out _);
                made = (CSharpCompilation)more;
            }
        }
        catch (Exception error) { Console.Error.WriteLine("Generators of " + Name(project) + ": " + error.Message); }
        making.Remove(project.File);
        return project.Made = made;
    }

    class Text : AdditionalText
    {
        public Text(string path) { Path = path; }
        public override string Path { get; }
        public override Microsoft.CodeAnalysis.Text.SourceText GetText(System.Threading.CancellationToken stop = default) =>
            Microsoft.CodeAnalysis.Text.SourceText.From(File.ReadAllText(Path));
    }

    class Options : AnalyzerConfigOptionsProvider
    {
        class One : AnalyzerConfigOptions
        {
            readonly ImmutableDictionary<string, string> values;
            public One(ImmutableDictionary<string, string> values) { this.values = values; }
            public override bool TryGetValue(string key, out string value) => values.TryGetValue(key, out value);
        }
        readonly AnalyzerConfigSet set;
        public Options(AnalyzerConfigSet set) { this.set = set; }
        public override AnalyzerConfigOptions GlobalOptions => new One(set.GlobalConfigOptions.AnalyzerOptions);
        public override AnalyzerConfigOptions GetOptions(SyntaxTree tree) => new One(set.GetOptionsForSourcePath(tree.FilePath).AnalyzerOptions);
        public override AnalyzerConfigOptions GetOptions(AdditionalText text) => new One(set.GetOptionsForSourcePath(text.Path).AnalyzerOptions);
    }

    static (string, bool, HashSet<(int, string, string)>) Read(CSharpCompilation made, SyntaxTree tree)
    {
        var model = made.GetSemanticModel(tree);
        var uses = new HashSet<(int, string, string)>();
        var seen = new HashSet<(string, string)>();
        foreach (var node in tree.GetRoot().DescendantNodes(descendIntoTrivia: false))
        {
            if (node is not (SimpleNameSyntax or ImplicitObjectCreationExpressionSyntax or ConstructorInitializerSyntax)
                || node is IdentifierNameSyntax { IsVar: true }) continue;
            var info = model.GetSymbolInfo(node);
            var symbol = info.Symbol ?? info.CandidateSymbols.FirstOrDefault();
            if (symbol is null or INamespaceSymbol or ILocalSymbol or IParameterSymbol or IRangeVariableSymbol or ITypeParameterSymbol or ILabelSymbol) continue;
            if (symbol is IMethodSymbol method)
            {
                symbol = method.ReducedFrom ?? method;
                // new Ship() names the type
                if (method.MethodKind == MethodKind.Constructor) symbol = method.ContainingType;
            }
            symbol = symbol.OriginalDefinition;
            var places = symbol.Locations.Where(l => l.IsInSource).Select(l => l.SourceTree.FilePath).Distinct().ToList();
            // A class written in several files is its own file's, if there is one named after it
            var main = places.Where(p => Path.GetFileNameWithoutExtension(p).Equals(symbol.Name, StringComparison.OrdinalIgnoreCase)).ToList();
            foreach (var to in main.Count == 1 ? main : places)
                if (to != tree.FilePath && seen.Add((symbol.Name, to)))
                    uses.Add((node.GetLocation().GetLineSpan().StartLinePosition.Line + 1, symbol.Name, to));
        }
        var clean = !model.GetDiagnostics().Any(d => d.Severity == DiagnosticSeverity.Error && !d.IsWarningAsError);
        return (tree.FilePath, clean, uses);
    }
}
