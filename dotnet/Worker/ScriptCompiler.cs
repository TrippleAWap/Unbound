using Microsoft.CodeAnalysis;
using Microsoft.CodeAnalysis.CSharp;

namespace UnboundTools;

/// <summary>
/// Compiles a tool's scripts although the shim lacks much of Unity. What can't be compiled is cut
/// out piece by piece until the rest can: a method's body becomes an exception that says what it
/// needs, and declarations go. Windows and inspectors fall away like this; the parts that change
/// avatars mostly don't, and when one does, running it tells what is missing.
/// </summary>
internal sealed class ScriptCompiler(
    ToolAssembly assembly, List<(string Path, string Text)> sources, IEnumerable<MetadataReference> references)
{
    private const int MaxRounds = 60;

    public List<string> LeftOut { get; } = [];
    public List<string> Errors { get; } = [];
    public int Rounds { get; private set; }

    public byte[]? Compile()
    {
        var parsing = new CSharpParseOptions(LanguageVersion.CSharp11, DocumentationMode.None, preprocessorSymbols: assembly.Defines);
        var trees = sources.Select(s =>
        {
            var tree = CSharpSyntaxTree.ParseText(s.Text, parsing, s.Path);
            return tree.WithRootAndOptions(FileRedirect.Apply(tree.GetRoot()), parsing);
        });
        var compilation = CSharpCompilation.Create(
            assembly.Name,
            trees,
            references,
            new(OutputKind.DynamicallyLinkedLibrary, optimizationLevel: OptimizationLevel.Release, allowUnsafe: assembly.AllowsUnsafe)
        );
        while (Rounds++ < MaxRounds)
        {
            var errors = compilation.GetDiagnostics().Where(d => d.Severity == DiagnosticSeverity.Error).ToList();
            if (errors.Count == 0)
                return Emit(compilation);
            Note(errors);
            var settled = AmbiguousCalls.Settle(compilation, errors);
            if (settled != compilation)
            {
                compilation = settled;
                continue;
            }
            var cut = compilation;
            foreach (var group in errors.Where(e => e.Location.SourceTree is not null).GroupBy(e => e.Location.SourceTree!))
            {
                var root = group.Key.GetRoot();
                var pruned = Pruning.Cut(root, group, LeftOut);
                if (pruned != root)
                    cut = cut.ReplaceSyntaxTree(group.Key, group.Key.WithRootAndOptions(pruned, parsing));
            }
            if (cut == compilation)
                return null;
            compilation = cut;
        }
        return null;
    }

    private byte[]? Emit(CSharpCompilation compilation)
    {
        using var image = new MemoryStream();
        var result = compilation.Emit(image);
        if (result.Success)
            return image.ToArray();
        Note(result.Diagnostics.Where(d => d.Severity == DiagnosticSeverity.Error));
        return null;
    }

    private void Note(IEnumerable<Diagnostic> errors)
    {
        Errors.Clear();
        Errors.AddRange(errors.Take(5).Select(e => e.ToString()));
    }
}
