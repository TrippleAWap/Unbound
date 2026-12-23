using Microsoft.CodeAnalysis;
using Microsoft.CodeAnalysis.CSharp;
using Microsoft.CodeAnalysis.CSharp.Syntax;

namespace UnboundTools;

/// <summary>Has scripts that name System.IO's file classes use the project in memory.</summary>
internal static class FileRedirect
{
    private const string Ours = "global::UnityShim.IO";

    private static readonly HashSet<string> Redirected =
        ["File", "Directory", "FileInfo", "DirectoryInfo", "StreamReader", "StreamWriter", "FileStream"];

    public static SyntaxNode Apply(SyntaxNode root)
    {
        var changed = root.ReplaceNodes(
            root.DescendantNodes().Where(IsQualified),
            (node, _) => node is NameSyntax
                ? SyntaxFactory.ParseName($"{Ours}.{LastName(node)}").WithTriviaFrom(node)
                : SyntaxFactory.ParseExpression($"{Ours}.{LastName(node)}").WithTriviaFrom(node)
        );
        var imports = changed.DescendantNodes().OfType<UsingDirectiveSyntax>().ToList();
        if (imports.Find(IsSystemIo) is not { } import)
            return changed;
        var aliased = imports.Select(u => u.Alias?.Name.Identifier.Text).ToHashSet();
        return changed.InsertNodesAfter(import, Redirected.Where(n => !aliased.Contains(n))
            .Select(n => SyntaxFactory.ParseCompilationUnit($"using {n} = {Ours}.{n};").Usings[0]));
    }

    private static bool IsSystemIo(UsingDirectiveSyntax import) =>
        import.Alias is null && import.StaticKeyword.IsKind(SyntaxKind.None) && import.Name?.ToString() == "System.IO";

    private static bool IsQualified(SyntaxNode node) =>
        LastName(node) is { } name && Redirected.Contains(name)
        && node.ToString() is var text && (text == $"System.IO.{name}" || text == $"global::System.IO.{name}");

    private static string? LastName(SyntaxNode node) => node switch
    {
        QualifiedNameSyntax name => name.Right.Identifier.Text,
        MemberAccessExpressionSyntax access => access.Name.Identifier.Text,
        _ => null,
    };
}
