using Microsoft.CodeAnalysis;
using Microsoft.CodeAnalysis.CSharp;
using Microsoft.CodeAnalysis.CSharp.Syntax;

namespace UnboundTools;

/// <summary>Cuts what compiler errors are about out of a script.</summary>
internal static class Pruning
{
    private const string AbstractNotImplemented = "CS0534";
    private const string CutMark = "cut";

    public static SyntaxNode Cut(SyntaxNode root, IEnumerable<Diagnostic> errors, List<string> leftOut)
    {
        var cuts = new Dictionary<SyntaxNode, string>();
        foreach (var error in errors)
            if (Target(root, error) is { } target)
                cuts.TryAdd(target, $"{NameOf(target)} needs what is missing here ({error.Id}: {error.GetMessage()})");
        // Of nested cuts the outer one is enough.
        var outermost = cuts.Where(c => !c.Key.Ancestors().Any(cuts.ContainsKey)).ToList();
        leftOut.AddRange(outermost.Select(c => c.Value));

        var marked = root.ReplaceNodes(
            outermost.Select(c => c.Key),
            (node, _) => node.WithAdditionalAnnotations(new SyntaxAnnotation(CutMark, cuts[node]))
        );
        marked = marked.ReplaceNodes(
            marked.GetAnnotatedNodes(CutMark).Where(IsBody),
            (body, _) => Throwing(body, body.GetAnnotations(CutMark).First().Data ?? "")
        );
        return marked.RemoveNodes(
            marked.GetAnnotatedNodes(CutMark),
            SyntaxRemoveOptions.KeepUnbalancedDirectives
        )!;
    }

    private static SyntaxNode? Target(SyntaxNode root, Diagnostic error)
    {
        var start = root.FindNode(error.Location.SourceSpan, getInnermostNodeForTie: true);
        foreach (var node in start.AncestorsAndSelf())
            switch (node)
            {
                case BlockSyntax or ArrowExpressionClauseSyntax or ExpressionSyntax when IsLocalBody(node):
                    // What still doesn't compile without it is about the code around it.
                    if (node.HasAnnotations(Thrown))
                        continue;
                    return node;
                case AttributeListSyntax or UsingDirectiveSyntax or BaseListSyntax:
                case BaseTypeSyntax { Parent: BaseListSyntax { Types.Count: > 1 } }:
                case VariableDeclaratorSyntax { Parent: VariableDeclarationSyntax { Variables.Count: > 1, Parent: BaseFieldDeclarationSyntax } }:
                    return node;
                case BlockSyntax or ArrowExpressionClauseSyntax when IsBody(node):
                    // An error that is still there after the body went is about the member itself.
                    return node.HasAnnotations(Thrown) ? node.FirstAncestorOrSelf<MemberDeclarationSyntax>() : node;
                case EqualsValueClauseSyntax { Parent: VariableDeclaratorSyntax { Parent.Parent: FieldDeclarationSyntax field } }
                    when !field.Modifiers.Any(SyntaxKind.ConstKeyword):
                    return node;
                case BaseTypeDeclarationSyntax { BaseList: { } bases } when error.Id == AbstractNotImplemented:
                    return bases;
                case MemberDeclarationSyntax:
                    return node;
            }
        return null;
    }

    private const string Thrown = "thrown";

    private static bool IsLocalBody(SyntaxNode node) =>
        node is { Parent: AnonymousFunctionExpressionSyntax function } && function.Body == node
        || node is BlockSyntax or ArrowExpressionClauseSyntax && node.Parent is LocalFunctionStatementSyntax;

    private static bool IsBody(SyntaxNode node) =>
        IsLocalBody(node) || node is BlockSyntax { Parent: BaseMethodDeclarationSyntax or AccessorDeclarationSyntax }
            or ArrowExpressionClauseSyntax { Parent: MemberDeclarationSyntax or AccessorDeclarationSyntax };

    private static SyntaxNode Throwing(SyntaxNode body, string message)
    {
        var thrown = $"throw new global::UnityShim.MissingApiException({SymbolDisplay.FormatLiteral(message, quote: true)})";
        SyntaxNode made = body switch
        {
            ArrowExpressionClauseSyntax arrow => arrow.WithExpression(SyntaxFactory.ParseExpression(thrown)).WithoutAnnotations(CutMark),
            ExpressionSyntax => SyntaxFactory.ParseExpression(thrown),
            _ => SyntaxFactory.ParseStatement($"{{ {thrown}; }}"),
        };
        return made.WithAdditionalAnnotations(new SyntaxAnnotation(Thrown));
    }

    private static string NameOf(SyntaxNode node)
    {
        var parts = new List<string>();
        foreach (var above in node.AncestorsAndSelf())
            if (NameOfDeclaration(above) is { } name)
                parts.Insert(0, name);
        return string.Join('.', parts);
    }

    private static string? NameOfDeclaration(SyntaxNode node) => node switch
    {
        BaseTypeDeclarationSyntax type => type.Identifier.Text,
        MethodDeclarationSyntax method => method.Identifier.Text,
        PropertyDeclarationSyntax property => property.Identifier.Text,
        VariableDeclaratorSyntax field => field.Identifier.Text,
        ConstructorDeclarationSyntax => "constructor",
        UsingDirectiveSyntax import => $"using {import.Name}",
        AttributeListSyntax or BaseListSyntax => node.ToString(),
        _ => null,
    };
}
