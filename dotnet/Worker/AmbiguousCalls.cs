using Microsoft.CodeAnalysis;
using Microsoft.CodeAnalysis.CSharp;
using Microsoft.CodeAnalysis.CSharp.Syntax;

namespace UnboundTools;

/// <summary>Newer versions of .NET have extension methods that tools brought themselves. Calls that
/// could mean either get the tool's.</summary>
internal static class AmbiguousCalls
{
    private const string AmbiguousCall = "CS0121";

    public static CSharpCompilation Settle(CSharpCompilation compilation, IEnumerable<Diagnostic> errors)
    {
        var settled = compilation;
        foreach (var group in errors.Where(e => e.Id == AmbiguousCall).GroupBy(e => e.Location.SourceTree!))
        {
            var (tree, root) = (group.Key, group.Key.GetRoot());
            var model = compilation.GetSemanticModel(tree);
            var calls = new Dictionary<InvocationExpressionSyntax, string>();
            foreach (var error in group)
                if (root.FindNode(error.Location.SourceSpan).FirstAncestorOrSelf<InvocationExpressionSyntax>() is
                        { Expression: MemberAccessExpressionSyntax } call
                    && OwnMethod(model, call) is { } method)
                    calls.TryAdd(call, method);
            if (calls.Count > 0)
                settled = settled.ReplaceSyntaxTree(tree, tree.WithRootAndOptions(
                    root.ReplaceNodes(calls.Keys, (before, now) => Direct(now, calls[before])), tree.Options));
        }
        return settled;
    }

    private static string? OwnMethod(SemanticModel model, InvocationExpressionSyntax call) =>
        model.GetSymbolInfo(call).CandidateSymbols.OfType<IMethodSymbol>()
            .Where(m => m.IsExtensionMethod && m.ContainingNamespace.ToDisplayString() != "System.Linq")
            .Select(m => $"{m.ContainingType.ToDisplayString(SymbolDisplayFormat.FullyQualifiedFormat)}.{m.Name}")
            .FirstOrDefault();

    private static InvocationExpressionSyntax Direct(InvocationExpressionSyntax call, string method)
    {
        var target = ((MemberAccessExpressionSyntax)call.Expression).Expression;
        return call.WithExpression(SyntaxFactory.ParseExpression(method).WithTriviaFrom(call.Expression))
            .WithArgumentList(call.ArgumentList.WithArguments(
                call.ArgumentList.Arguments.Insert(0, SyntaxFactory.Argument(target.WithoutTrivia()))));
    }
}
