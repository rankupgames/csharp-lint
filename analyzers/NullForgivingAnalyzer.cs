using System.Collections.Immutable;
using System.Linq;
using System.Threading;
using Microsoft.CodeAnalysis;
using Microsoft.CodeAnalysis.CSharp;
using Microsoft.CodeAnalysis.CSharp.Syntax;
using Microsoft.CodeAnalysis.Diagnostics;
using Microsoft.CodeAnalysis.Operations;

namespace RugScan.Analyzers;

[DiagnosticAnalyzer(LanguageNames.CSharp)]
public sealed class NullForgivingAnalyzer : DiagnosticAnalyzer
{
    private static readonly DiagnosticDescriptor Rule = new(
        "RUG0006",
        "Guard a possibly null value",
        "Check that the value is not null before suppressing the warning",
        "Reliability",
        DiagnosticSeverity.Warning,
        isEnabledByDefault: false);

    public override ImmutableArray<DiagnosticDescriptor> SupportedDiagnostics => ImmutableArray.Create(Rule);

    public override void Initialize(AnalysisContext context)
    {
        context.ConfigureGeneratedCodeAnalysis(GeneratedCodeAnalysisFlags.None);
        context.EnableConcurrentExecution();
        context.RegisterSyntaxNodeAction(Analyze, SyntaxKind.SuppressNullableWarningExpression);
    }

    private static void Analyze(SyntaxNodeAnalysisContext context)
    {
        var suppression = (PostfixUnaryExpressionSyntax)context.Node;
        var model = context.SemanticModel;
        if ((model.GetNullableContext(suppression.SpanStart) & NullableContext.WarningsEnabled) == 0 ||
            HasArrayGuard(model, suppression, context.CancellationToken))
        {
            return;
        }

        var operand = suppression.Operand;
        while (operand is ParenthesizedExpressionSyntax parenthesized)
        {
            operand = parenthesized.Expression;
        }

        if (IsPossiblyNull(model, suppression, operand, context.CancellationToken))
        {
            context.ReportDiagnostic(Diagnostic.Create(Rule, suppression.OperatorToken.GetLocation()));
        }
    }

    private static bool IsPossiblyNull(
        SemanticModel model, PostfixUnaryExpressionSyntax suppression, ExpressionSyntax operand, CancellationToken cancellation)
    {
        // Speculative binding loses the target type of a default literal.
        if (operand.IsKind(SyntaxKind.DefaultLiteralExpression) &&
            model.GetTypeInfo(suppression, cancellation).Type is { } defaultType &&
            (defaultType.IsValueType ||
             defaultType.TypeKind is TypeKind.Class or TypeKind.Interface or TypeKind.Delegate or TypeKind.Array))
        {
            return !defaultType.IsValueType ||
                   defaultType.OriginalDefinition.SpecialType == SpecialType.System_Nullable_T;
        }

        // Roslyn's regular type info already includes the suppression. Bind the operand at the same position.
        var type = model.GetSpeculativeTypeInfo(suppression.SpanStart, suppression.Operand.WithoutTrivia(),
            SpeculativeBindingOption.BindAsExpression);
        return type.Nullability.FlowState == NullableFlowState.MaybeNull;
    }

    private static bool HasArrayGuard(
        SemanticModel model, PostfixUnaryExpressionSyntax suppression, CancellationToken cancellation)
    {
        if (suppression.Operand is not InvocationExpressionSyntax
            {
                ArgumentList.Arguments.Count: 0,
                Expression: MemberAccessExpressionSyntax
                {
                    Expression: IdentifierNameSyntax receiver,
                    Name: IdentifierNameSyntax { Identifier.ValueText: "GetElementType" },
                },
            } lookup)
        {
            return false;
        }

        var statement = suppression.Parent switch
        {
            AssignmentExpressionSyntax { Left: IdentifierNameSyntax, Parent: ExpressionStatementSyntax assignment }
                when assignment.Expression.IsKind(SyntaxKind.SimpleAssignmentExpression) => (StatementSyntax)assignment,
            _ => suppression.FirstAncestorOrSelf<StatementSyntax>() as ReturnStatementSyntax,
        };
        if (statement?.Parent is not BlockSyntax block)
        {
            return false;
        }

        var condition = block.Parent switch
        {
            IfStatementSyntax guard => guard.Condition,
            WhileStatementSyntax loop => loop.Condition,
            _ => null,
        };
        if (condition is not MemberAccessExpressionSyntax
            {
                Expression: IdentifierNameSyntax checkedReceiver,
                Name.Identifier.ValueText: "IsArray",
            } check || receiver.Identifier.ValueText != checkedReceiver.Identifier.ValueText ||
            model.GetSymbolInfo(receiver, cancellation).Symbol is not { } variable ||
            variable is not (ILocalSymbol { RefKind: RefKind.None } or IParameterSymbol { RefKind: RefKind.None }) ||
            !SymbolEqualityComparer.Default.Equals(variable, model.GetSymbolInfo(checkedReceiver, cancellation).Symbol))
        {
            return false;
        }

        // The framework guarantees a non-null element type for arrays. Other types can define their own contract.
        var runtimeType = model.Compilation.GetSpecialType(SpecialType.System_Object).ContainingAssembly
            .GetTypeByMetadataName("System.Type");
        if (runtimeType is null ||
            !SymbolEqualityComparer.Default.Equals(runtimeType, model.GetSymbolInfo(lookup, cancellation).Symbol?.ContainingType) ||
            !SymbolEqualityComparer.Default.Equals(runtimeType, model.GetSymbolInfo(check, cancellation).Symbol?.ContainingType) ||
            !SymbolEqualityComparer.Default.Equals(variable.ContainingSymbol, model.GetEnclosingSymbol(suppression.SpanStart, cancellation)) ||
            block.DescendantNodes().Any(node => node is GotoStatementSyntax))
        {
            return false;
        }

        var scope = block.Ancestors().OfType<BlockSyntax>().FirstOrDefault(candidate =>
            candidate.Parent is MethodDeclarationSyntax or LocalFunctionStatementSyntax);
        if (scope is null || model.AnalyzeDataFlow(scope) is not { Succeeded: true } flow ||
            flow.Captured.Contains(variable, SymbolEqualityComparer.Default) ||
            flow.UnsafeAddressTaken.Contains(variable, SymbolEqualityComparer.Default) ||
            scope.DescendantNodes().OfType<IdentifierNameSyntax>().Any(reference =>
                reference.Identifier.ValueText == variable.Name && UsesReference(model, reference, cancellation) &&
                SymbolEqualityComparer.Default.Equals(variable, model.GetSymbolInfo(reference, cancellation).Symbol)))
        {
            return false;
        }

        // A returned expression can evaluate other operands before the element type lookup.
        if (statement is ReturnStatementSyntax { Expression: { } value } && value != suppression &&
            (model.AnalyzeDataFlow(value) is not { Succeeded: true } returned ||
             returned.WrittenInside.Contains(variable, SymbolEqualityComparer.Default)))
        {
            return false;
        }

        var index = block.Statements.IndexOf(statement);
        return index == 0 || model.AnalyzeDataFlow(block.Statements[0], block.Statements[index - 1]) is { Succeeded: true } prior &&
               !prior.WrittenInside.Contains(variable, SymbolEqualityComparer.Default);
    }

    private static bool UsesReference(SemanticModel model, ExpressionSyntax expression, CancellationToken cancellation)
    {
        while (expression.Parent is ParenthesizedExpressionSyntax parent)
        {
            expression = parent;
        }

        return expression.Parent is RefExpressionSyntax or MakeRefExpressionSyntax ||
               expression.Parent is ArgumentSyntax argument &&
               (argument.RefKindKeyword.RawKind != 0 || model.GetOperation(argument, cancellation) is
                   IArgumentOperation { Parameter.RefKind: not RefKind.None });
    }
}
