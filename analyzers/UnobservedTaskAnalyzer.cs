using System.Collections.Immutable;
using Microsoft.CodeAnalysis;
using Microsoft.CodeAnalysis.Diagnostics;
using Microsoft.CodeAnalysis.Operations;

namespace RugScan.Analyzers;

[DiagnosticAnalyzer(LanguageNames.CSharp)]
public sealed class UnobservedTaskAnalyzer : DiagnosticAnalyzer
{
    private static readonly DiagnosticDescriptor Rule = new(
        "RUG0009",
        "Observe the task returned by the call",
        "Observe the task returned by '{0}' or use an approved fire-and-forget helper",
        "Reliability",
        DiagnosticSeverity.Warning,
        isEnabledByDefault: false);

    public override ImmutableArray<DiagnosticDescriptor> SupportedDiagnostics => ImmutableArray.Create(Rule);

    public override void Initialize(AnalysisContext context)
    {
        context.ConfigureGeneratedCodeAnalysis(GeneratedCodeAnalysisFlags.None);
        context.EnableConcurrentExecution();
        context.RegisterOperationAction(AnalyzeStatement, OperationKind.ExpressionStatement);
    }

    private static void AnalyzeStatement(OperationAnalysisContext context)
    {
        var expression = ((IExpressionStatementOperation)context.Operation).Operation;
        var conditional = expression is IConditionalAccessOperation;
        var operation = expression;
        while (operation is IConditionalAccessOperation access)
        {
            operation = access.WhenNotNull;
        }

        // CS4014 skips null-conditional statements, including calls to async methods inside an async body.
        if (operation is not IInvocationOperation invocation || !IsTask(invocation.Type, context.Compilation) ||
            (!conditional && (invocation.TargetMethod.IsAsync || IsInsideAsyncBody(invocation, context.ContainingSymbol))))
        {
            return;
        }

        context.ReportDiagnostic(Diagnostic.Create(Rule, expression.Syntax.GetLocation(), invocation.TargetMethod.Name));
    }

    private static bool IsTask(ITypeSymbol? type, Compilation compilation)
    {
        for (var named = type as INamedTypeSymbol; named is not null; named = named.BaseType)
        {
            var name = named.MetadataName;
            if (name is not ("Task" or "Task`1" or "ValueTask" or "ValueTask`1") ||
                !SymbolEqualityComparer.Default.Equals(named.OriginalDefinition,
                    compilation.GetTypeByMetadataName("System.Threading.Tasks." + name)))
            {
                continue;
            }

            var assembly = named.ContainingAssembly;
            var coreLibrary = compilation.GetSpecialType(SpecialType.System_Object).ContainingAssembly;
            if (SymbolEqualityComparer.Default.Equals(assembly, coreLibrary) ||
                name is "ValueTask" or "ValueTask`1" &&
                assembly.Identity is { Name: "System.Threading.Tasks.Extensions", HasPublicKey: true })
            {
                return true;
            }
        }
        return false;
    }

    private static bool IsInsideAsyncBody(IOperation operation, ISymbol containingSymbol)
    {
        for (var parent = operation.Parent; parent is not null; parent = parent.Parent)
        {
            if (parent is IAnonymousFunctionOperation anonymous)
            {
                return anonymous.Symbol.IsAsync;
            }
            if (parent is ILocalFunctionOperation local)
            {
                return local.Symbol.IsAsync;
            }
        }
        return containingSymbol is IMethodSymbol { IsAsync: true };
    }
}
