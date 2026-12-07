using System.Collections.Generic;
using System.Globalization;
using System.Linq;
using System.Threading;
using System.Threading.Tasks;
using Microsoft.CodeAnalysis;
using Microsoft.CodeAnalysis.CSharp;
using Microsoft.CodeAnalysis.CSharp.Syntax;
using Microsoft.CodeAnalysis.Operations;
using Microsoft.CodeAnalysis.Text;

namespace RugScan.CodeFixes;

internal static class CodeFixSafety
{
    internal static PropertyDeclarationSyntax? FindAutomaticProperty(IPropertySymbol symbol, CancellationToken cancellation)
    {
        if (symbol is not
            {
                IsVirtual: false,
                IsOverride: false,
                IsIndexer: false,
                RefKind: RefKind.None,
                GetMethod: { IsAbstract: false, IsExtern: false, DeclaringSyntaxReferences.Length: 1 } getter,
            })
        {
            return null;
        }

        return getter.DeclaringSyntaxReferences[0].GetSyntax(cancellation) is AccessorDeclarationSyntax
            {
                Body: null,
                ExpressionBody: null,
                SemicolonToken.RawKind: (int)SyntaxKind.SemicolonToken,
                Parent.Parent: PropertyDeclarationSyntax property,
            } && !property.Modifiers.Any(SyntaxKind.PartialKeyword)
            ? property
            : null;
    }

    internal static ExpressionSyntax Outermost(ExpressionSyntax expression)
    {
        while (expression.Parent is ParenthesizedExpressionSyntax parenthesized)
        {
            expression = parenthesized;
        }
        return expression;
    }

    internal static bool IsValueContext(ExpressionSyntax outer) =>
        outer.Parent is ReturnStatementSyntax or ArrowExpressionClauseSyntax ||
        outer.Parent is EqualsValueClauseSyntax
        {
            Parent: VariableDeclaratorSyntax { Parent: VariableDeclarationSyntax { Type.IsVar: false } declaration },
        } && declaration.Parent is LocalDeclarationStatementSyntax;

    internal static bool IsCapturedByCaller(IOperation operation, Compilation compilation)
    {
        var captureType = compilation.GetTypeByMetadataName("System.Runtime.CompilerServices.CallerArgumentExpressionAttribute");
        if (captureType is null)
        {
            return false;
        }

        var span = operation.Syntax.Span;
        for (var owner = operation.Parent; owner is not null; owner = owner.Parent)
        {
            var arguments = owner switch
            {
                IInvocationOperation invocation => invocation.Arguments,
                IObjectCreationOperation creation => creation.Arguments,
                IPropertyReferenceOperation property => property.Arguments,
                _ => default,
            };
            if (arguments.IsDefaultOrEmpty)
            {
                continue;
            }

            foreach (var argument in arguments)
            {
                if (argument is not { ArgumentKind: ArgumentKind.DefaultValue, Parameter: { } parameter })
                {
                    continue;
                }
                foreach (var attribute in parameter.GetAttributes())
                {
                    if (SymbolEqualityComparer.Default.Equals(captureType, attribute.AttributeClass) &&
                        attribute.ConstructorArguments.Length == 1 &&
                        attribute.ConstructorArguments[0].Value is string name &&
                        arguments.Any(input => input.ArgumentKind != ArgumentKind.DefaultValue &&
                            input.Parameter?.Name == name && input.Value.Syntax.Span.Contains(span)))
                    {
                        return true;
                    }
                }
            }
        }
        return false;
    }

    internal static bool HasInteriorTrivia(ExpressionSyntax expression)
    {
        foreach (var trivia in expression.DescendantTrivia(descendIntoTrivia: true))
        {
            if (expression.Span.Contains(trivia.Span) && !trivia.IsKind(SyntaxKind.WhitespaceTrivia))
            {
                return true;
            }
        }
        return false;
    }

    internal static IEnumerable<(string Id, DiagnosticSeverity Severity, string Message)> CompilerDiagnostics(
        SemanticModel model, TextSpan span, CancellationToken cancellation) =>
        model.GetDiagnostics(span, cancellation)
            .Where(diagnostic => diagnostic.Severity is DiagnosticSeverity.Warning or DiagnosticSeverity.Error)
            .Select(diagnostic => (diagnostic.Id, diagnostic.Severity, Message: diagnostic.GetMessage(CultureInfo.InvariantCulture)))
            .OrderBy(diagnostic => diagnostic.Id, System.StringComparer.Ordinal)
            .ThenBy(diagnostic => diagnostic.Severity)
            .ThenBy(diagnostic => diagnostic.Message, System.StringComparer.Ordinal);

    // Locate the rewritten scope after its span changes and check diagnostics before offering the edit.
    internal static async Task<Document?> VerifyReplacementAsync(
        Document document, SyntaxNode root, SyntaxNode scope, SyntaxNode replacement,
        IEnumerable<(string Id, DiagnosticSeverity Severity, string Message)> originalDiagnostics,
        CancellationToken cancellation)
    {
        SyntaxAnnotation annotation = new();
        SyntaxNode changedRoot = root.ReplaceNode(scope, replacement.WithAdditionalAnnotations(annotation));
        Document changed = document.WithSyntaxRoot(changedRoot);
        SemanticModel? verifiedModel = await changed.GetSemanticModelAsync(cancellation).ConfigureAwait(false);
        TextSpan changedSpan = changedRoot.GetAnnotatedNodes(annotation).Single().Span;
        return verifiedModel is not null &&
            originalDiagnostics.SequenceEqual(CompilerDiagnostics(verifiedModel, changedSpan, cancellation))
            ? changed
            : null;
    }
}
