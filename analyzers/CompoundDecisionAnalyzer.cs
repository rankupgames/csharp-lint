using System.Collections.Immutable;
using Microsoft.CodeAnalysis;
using Microsoft.CodeAnalysis.CSharp.Syntax;
using Microsoft.CodeAnalysis.Diagnostics;
using Microsoft.CodeAnalysis.Operations;

namespace RugScan.Analyzers;

[DiagnosticAnalyzer(LanguageNames.CSharp)]
public sealed class CompoundDecisionAnalyzer : DiagnosticAnalyzer
{
    private static readonly DiagnosticDescriptor Rule = new(
        "RUG0014",
        "Name the compound decision",
        "Move this condition into a named predicate",
        "Maintainability",
        DiagnosticSeverity.Warning,
        isEnabledByDefault: false);

    public override ImmutableArray<DiagnosticDescriptor> SupportedDiagnostics => ImmutableArray.Create(Rule);

    public override void Initialize(AnalysisContext context)
    {
        context.ConfigureGeneratedCodeAnalysis(GeneratedCodeAnalysisFlags.None);
        context.EnableConcurrentExecution();
        context.RegisterOperationAction(Analyze, OperationKind.Conditional);
    }

    private static void Analyze(OperationAnalysisContext context)
    {
        if (context.Operation is IConditionalOperation { Syntax: IfStatementSyntax, Condition: { } condition } &&
            LogicalExpression(condition) is { } binary &&
            (LogicalExpression(binary.LeftOperand) is not null || LogicalExpression(binary.RightOperand) is not null))
        {
            context.ReportDiagnostic(Diagnostic.Create(Rule, condition.Syntax.GetLocation()));
        }
    }

    private static IBinaryOperation? LogicalExpression(IOperation operation)
    {
        while (operation is IParenthesizedOperation parenthesized)
        {
            operation = parenthesized.Operand;
        }

        return operation is IBinaryOperation
            {
                OperatorKind: BinaryOperatorKind.ConditionalAnd or BinaryOperatorKind.ConditionalOr,
                OperatorMethod: null,
                Type.SpecialType: SpecialType.System_Boolean,
            } binary ? binary : null;
    }
}
