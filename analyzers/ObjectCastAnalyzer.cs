using System.Collections.Immutable;
using Microsoft.CodeAnalysis;
using Microsoft.CodeAnalysis.Diagnostics;
using Microsoft.CodeAnalysis.Operations;

namespace RugScan.Analyzers;

[DiagnosticAnalyzer(LanguageNames.CSharp)]
public sealed class ObjectCastAnalyzer : DiagnosticAnalyzer
{
    private static readonly DiagnosticDescriptor RoundTrip = new(
        "RUG0001",
        "Remove a direct round trip through object",
        "Use the value directly instead of casting to object and back to '{0}'",
        "Maintainability",
        DiagnosticSeverity.Warning,
        isEnabledByDefault: true);

    private static readonly DiagnosticDescriptor UnrelatedCast = new(
        "RUG0002",
        "Avoid forcing an unrelated reference type through object",
        "Use a typed operation instead of casting '{0}' through object to '{1}'",
        "Maintainability",
        DiagnosticSeverity.Warning,
        isEnabledByDefault: false);

    public override ImmutableArray<DiagnosticDescriptor> SupportedDiagnostics =>
        ImmutableArray.Create(RoundTrip, UnrelatedCast);

    public override void Initialize(AnalysisContext context)
    {
        context.ConfigureGeneratedCodeAnalysis(GeneratedCodeAnalysisFlags.None);
        context.EnableConcurrentExecution();
        context.RegisterOperationAction(AnalyzeConversion, OperationKind.Conversion);
    }

    private static void AnalyzeConversion(OperationAnalysisContext context)
    {
        var restore = (IConversionOperation)context.Operation;
        if (restore.IsImplicit || restore.IsTryCast || !restore.Conversion.IsReference ||
            restore.Type is not { IsReferenceType: true } target)
        {
            return;
        }

        var operand = UnwrapParentheses(restore.Operand);
        if (operand is IConversionOperation { IsImplicit: false } direct)
        {
            AnalyzeRoundTrip(context, restore, direct, target, canReportUnrelated: true);
        }
        else if (operand is ILocalReferenceOperation { Local.RefKind: RefKind.None } local &&
                 FindAdjacentInitializer(restore, local.Local) is IConversionOperation initializer)
        {
            AnalyzeRoundTrip(context, restore, initializer, target, canReportUnrelated: false);
        }
    }

    private static void AnalyzeRoundTrip(
        OperationAnalysisContext context,
        IConversionOperation restore,
        IConversionOperation widen,
        ITypeSymbol target,
        bool canReportUnrelated)
    {
        if (widen.IsTryCast || !widen.Conversion.IsReference ||
            widen.Type?.SpecialType != SpecialType.System_Object ||
            widen.Operand.Type is not { IsReferenceType: true } original ||
            original.SpecialType == SpecialType.System_Object)
        {
            return;
        }

        if (SymbolEqualityComparer.IncludeNullability.Equals(original, target))
        {
            context.ReportDiagnostic(Diagnostic.Create(RoundTrip, restore.Syntax.GetLocation(), target.ToDisplayString()));
        }
        else if (canReportUnrelated &&
                 original.TypeKind == TypeKind.Class && target.TypeKind == TypeKind.Class &&
                 !context.Compilation.ClassifyCommonConversion(original, target).Exists)
        {
            context.ReportDiagnostic(Diagnostic.Create(
                UnrelatedCast, restore.Syntax.GetLocation(), original.ToDisplayString(), target.ToDisplayString()));
        }
    }

    private static IOperation? FindAdjacentInitializer(IConversionOperation restore, ILocalSymbol local)
    {
        if (local.Type.SpecialType != SpecialType.System_Object)
        {
            return null;
        }

        // A complete return or single initializer has no earlier sibling expression that can mutate the local.
        IOperation expression = restore;
        while (expression.Parent is IParenthesizedOperation or IConversionOperation { IsImplicit: true })
        {
            expression = expression.Parent;
        }

        IOperation? statement = expression.Parent switch
        {
            IReturnOperation { Kind: OperationKind.Return } ret => ret,
            IVariableInitializerOperation
            {
                Parent: IVariableDeclaratorOperation
                {
                    Parent: IVariableDeclarationOperation
                    {
                        Declarators.Length: 1,
                        Parent: IVariableDeclarationGroupOperation { Declarations.Length: 1 } group,
                    },
                },
            } => group,
            _ => null,
        };

        if (statement?.Parent is not IBlockOperation block)
        {
            return null;
        }

        var index = block.Operations.IndexOf(statement);
        if (index < 1 ||
            block.Operations[index - 1] is not IVariableDeclarationGroupOperation { Declarations.Length: 1 } preceding ||
            preceding.Declarations[0] is not { Declarators.Length: 1 } declaration)
        {
            return null;
        }

        var declarator = declaration.Declarators[0];
        var value = declarator.Initializer?.Value;
        return value is not null && SymbolEqualityComparer.Default.Equals(declarator.Symbol, local)
            ? UnwrapParentheses(value)
            : null;
    }

    private static IOperation UnwrapParentheses(IOperation expression)
    {
        while (expression is IParenthesizedOperation parenthesized)
        {
            expression = parenthesized.Operand;
        }
        return expression;
    }
}
