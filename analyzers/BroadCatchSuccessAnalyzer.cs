using System;
using System.Collections.Immutable;
using Microsoft.CodeAnalysis;
using Microsoft.CodeAnalysis.CSharp.Syntax;
using Microsoft.CodeAnalysis.Diagnostics;
using Microsoft.CodeAnalysis.Operations;

namespace RugScan.Analyzers;

[DiagnosticAnalyzer(LanguageNames.CSharp)]
public sealed class BroadCatchSuccessAnalyzer : DiagnosticAnalyzer
{
    private static readonly DiagnosticDescriptor HiddenSuccess = new(
        "RUG0008",
        "Preserve failure in a broad catch",
        "Preserve or report the failure before returning success from this catch",
        "Reliability",
        DiagnosticSeverity.Warning,
        isEnabledByDefault: false);

    private static readonly DiagnosticDescriptor AmbiguousDefault = new(
        "RUG0010",
        "Preserve failure during recovery",
        "Preserve or report the failure before returning an ambiguous default value",
        "Reliability",
        DiagnosticSeverity.Warning,
        isEnabledByDefault: false);

    public override ImmutableArray<DiagnosticDescriptor> SupportedDiagnostics =>
        ImmutableArray.Create(HiddenSuccess, AmbiguousDefault);

    public override void Initialize(AnalysisContext context)
    {
        context.ConfigureGeneratedCodeAnalysis(GeneratedCodeAnalysisFlags.None);
        context.EnableConcurrentExecution();
        context.RegisterOperationAction(AnalyzeCatch, OperationKind.CatchClause);
    }

    private static void AnalyzeCatch(OperationAnalysisContext context)
    {
        var clause = (ICatchClauseOperation)context.Operation;
        if (clause.Filter is { ConstantValue: not { HasValue: true, Value: true } } ||
            clause.Handler.Operations.Length != 1 ||
            clause.Handler.Operations[0] is not IReturnOperation { ReturnedValue: { } value } returned ||
            (clause.ExceptionType is { SpecialType: not SpecialType.System_Object } caught &&
             (caught.Name != "Exception" || !SymbolEqualityComparer.Default.Equals(
                 caught, context.Compilation.GetTypeByMetadataName("System.Exception")))))
        {
            return;
        }

        if (value is { Type.SpecialType: SpecialType.System_Boolean, ConstantValue: { HasValue: true, Value: true } })
        {
            context.ReportDiagnostic(Diagnostic.Create(HiddenSuccess, returned.Syntax.GetLocation()));
            return;
        }

        if (IsAmbiguousFallback(value) && clause.Parent is ITryOperation attempt && ReturnsCallResult(attempt.Body) &&
            context.ContainingSymbol is IMethodSymbol method && !IsTryMethod(method.Name))
        {
            context.ReportDiagnostic(Diagnostic.Create(AmbiguousDefault, returned.Syntax.GetLocation()));
        }
    }

    private static bool ReturnsCallResult(IBlockOperation body)
    {
        var statements = body.Operations;
        if (statements.Length is not (1 or 2) ||
            statements[statements.Length - 1] is not IReturnOperation { ReturnedValue: { } returned })
        {
            return false;
        }

        var result = WithoutConversion(returned);
        if (statements.Length == 2)
        {
            if (result is not ILocalReferenceOperation { Local.RefKind: RefKind.None } read ||
                statements[0] is not IVariableDeclarationGroupOperation { Declarations.Length: 1 } group ||
                group.Declarations[0] is not { Declarators.Length: 1 } declaration ||
                declaration.Declarators[0] is not { Initializer.Value: { } initializer } local ||
                !SymbolEqualityComparer.Default.Equals(read.Local, local.Symbol))
            {
                return false;
            }

            result = WithoutConversion(initializer);
        }

        return result is IInvocationOperation or IAwaitOperation { Operation: IInvocationOperation };
    }

    private static bool IsAmbiguousFallback(IOperation value)
    {
        if (value.Type?.SpecialType == SpecialType.System_Boolean)
        {
            return false;
        }

        return WithoutConversion(value) switch
        {
            IDefaultValueOperation or { ConstantValue: { HasValue: true, Value: null } } => true,
            IArrayCreationOperation { DimensionSizes.Length: 1 } array =>
                array.DimensionSizes[0].ConstantValue is { HasValue: true, Value: 0 },
            IInvocationOperation
            {
                TargetMethod: { Name: "Empty", ContainingType.SpecialType: SpecialType.System_Array },
                Arguments.IsEmpty: true,
            } or
            { Type: IArrayTypeSymbol, Syntax: CollectionExpressionSyntax { Elements.Count: 0 } } => true,
            _ => false,
        };
    }

    private static IOperation WithoutConversion(IOperation expression)
    {
        while (expression is IConversionOperation { IsImplicit: true, Conversion.IsUserDefined: false } conversion)
        {
            expression = conversion.Operand;
        }

        return expression;
    }

    private static bool IsTryMethod(string name) =>
        name.Length >= 4 && name.StartsWith("Try", StringComparison.Ordinal) && char.IsUpper(name[3]);
}
