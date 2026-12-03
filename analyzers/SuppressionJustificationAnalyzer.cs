using System.Collections.Immutable;
using Microsoft.CodeAnalysis;
using Microsoft.CodeAnalysis.CSharp;
using Microsoft.CodeAnalysis.CSharp.Syntax;
using Microsoft.CodeAnalysis.Diagnostics;
using Microsoft.CodeAnalysis.Operations;

namespace RugScan.Analyzers;

[DiagnosticAnalyzer(LanguageNames.CSharp)]
public sealed class SuppressionJustificationAnalyzer : DiagnosticAnalyzer
{
    private static readonly DiagnosticDescriptor Rule = new(
        "RUG0012",
        "Explain the suppression",
        "Add a justification for suppressing {0}",
        "Reliability",
        DiagnosticSeverity.Warning,
        isEnabledByDefault: false);

    public override ImmutableArray<DiagnosticDescriptor> SupportedDiagnostics => ImmutableArray.Create(Rule);

    public override void Initialize(AnalysisContext context)
    {
        context.ConfigureGeneratedCodeAnalysis(GeneratedCodeAnalysisFlags.None);
        context.EnableConcurrentExecution();
        context.RegisterOperationAction(AnalyzeAttribute, OperationKind.Attribute);
        context.RegisterSyntaxTreeAction(AnalyzePragmas);
    }

    private static void AnalyzeAttribute(OperationAnalysisContext context)
    {
        var attribute = (IAttributeOperation)context.Operation;
        if (attribute.Operation is not IObjectCreationOperation
            {
                Constructor.ContainingType: { MetadataName: "SuppressMessageAttribute" or "UnconditionalSuppressMessageAttribute" } type,
            } creation ||
            !SymbolEqualityComparer.Default.Equals(type,
                context.Compilation.GetTypeByMetadataName("System.Diagnostics.CodeAnalysis." + type.MetadataName)))
        {
            return;
        }

        foreach (var argument in creation.Arguments)
        {
            if (argument.Parameter?.Ordinal != 1 || argument.Value.ConstantValue is not { HasValue: true, Value: string checkId })
            {
                continue;
            }

            var separator = checkId.IndexOf(':');
            var id = separator < 0 ? checkId : checkId.Substring(0, separator);
            if (IsPackageRule(id) && !HasJustification(creation.Initializer))
            {
                context.ReportDiagnostic(Diagnostic.Create(Rule, argument.Value.Syntax.GetLocation(), id));
            }
        }
    }

    private static void AnalyzePragmas(SyntaxTreeAnalysisContext context)
    {
        var root = context.Tree.GetRoot(context.CancellationToken);
        if (!root.ContainsDirectives)
        {
            return;
        }

        foreach (var trivia in root.DescendantTrivia(descendIntoChildren: static node => node.ContainsDirectives))
        {
            if (trivia.GetStructure() is not PragmaWarningDirectiveTriviaSyntax
                {
                    IsActive: true,
                    ContainsDiagnostics: false,
                    DisableOrRestoreKeyword.RawKind: (int)SyntaxKind.DisableKeyword,
                    ErrorCodes.Count: > 0,
                } pragma || HasPragmaReason(pragma))
            {
                continue;
            }

            foreach (var code in pragma.ErrorCodes)
            {
                if (code is IdentifierNameSyntax identifier && IsPackageRule(identifier.Identifier.ValueText))
                {
                    context.ReportDiagnostic(Diagnostic.Create(Rule, code.GetLocation(), identifier.Identifier.ValueText));
                }
            }
        }
    }

    private static bool IsPackageRule(string id) =>
        id is "RUG0001" or "RUG0002" or "RUG0003" or "RUG0004" or "RUG0005" or "RUG0006"
            or "RUG0007" or "RUG0008" or "RUG0009" or "RUG0010" or "RUG0011" or "RUG0012"
            or "RUG0014" or TestOracleAnalyzer.DiagnosticId;

    private static bool HasPragmaReason(PragmaWarningDirectiveTriviaSyntax pragma)
    {
        foreach (var trivia in pragma.DescendantTrivia())
        {
            if (HasCommentText(trivia))
            {
                return true;
            }
        }

        // A standalone comment immediately before the directive can explain the suppression.
        var directive = pragma.ParentTrivia;
        var leading = directive.Token.LeadingTrivia;
        var crossedLine = false;
        for (var index = leading.IndexOf(directive) - 1; index >= 0; index--)
        {
            var trivia = leading[index];
            if (trivia.IsKind(SyntaxKind.WhitespaceTrivia))
            {
                continue;
            }
            if (!crossedLine && trivia.IsKind(SyntaxKind.EndOfLineTrivia))
            {
                crossedLine = true;
                continue;
            }
            return HasCommentText(trivia);
        }
        return false;
    }

    private static bool HasCommentText(SyntaxTrivia trivia)
    {
        var closingLength = trivia.Kind() switch
        {
            SyntaxKind.SingleLineCommentTrivia => 0,
            SyntaxKind.MultiLineCommentTrivia => 2,
            _ => -1,
        };
        if (closingLength < 0)
        {
            return false;
        }
        var comment = trivia.ToString();
        return comment.Length > 2 + closingLength &&
               !string.IsNullOrWhiteSpace(comment.Substring(2, comment.Length - 2 - closingLength));
    }

    private static bool HasJustification(IObjectOrCollectionInitializerOperation? initializer)
    {
        if (initializer is null)
        {
            return false;
        }

        foreach (var operation in initializer.Initializers)
        {
            if (operation is ISimpleAssignmentOperation
                {
                    Target: IPropertyReferenceOperation { Property.Name: "Justification" },
                    Value.ConstantValue: { HasValue: true, Value: string reason },
                } && !string.IsNullOrWhiteSpace(reason))
            {
                return true;
            }
        }

        return false;
    }
}
