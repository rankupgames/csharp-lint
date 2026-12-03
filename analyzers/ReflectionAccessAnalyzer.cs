using System.Collections.Immutable;
using Microsoft.CodeAnalysis;
using Microsoft.CodeAnalysis.Diagnostics;
using Microsoft.CodeAnalysis.Operations;

namespace RugScan.Analyzers;

[DiagnosticAnalyzer(LanguageNames.CSharp)]
public sealed class ReflectionAccessAnalyzer : DiagnosticAnalyzer
{
    private static readonly DiagnosticDescriptor Rule = new(
        "RUG0007",
        "Use typed access to an owned member",
        "Use typed access to '{0}' or document the reflection boundary",
        "Reliability",
        DiagnosticSeverity.Warning,
        isEnabledByDefault: false);

    public override ImmutableArray<DiagnosticDescriptor> SupportedDiagnostics => ImmutableArray.Create(Rule);

    public override void Initialize(AnalysisContext context)
    {
        context.ConfigureGeneratedCodeAnalysis(GeneratedCodeAnalysisFlags.None);
        context.EnableConcurrentExecution();
        context.RegisterOperationAction(Analyze, OperationKind.Invocation);
    }

    private static void Analyze(OperationAnalysisContext context)
    {
        var access = (IInvocationOperation)context.Operation;
        if (access.TargetMethod is { Name: "DynamicInvoke", ContainingType.SpecialType: SpecialType.System_Delegate })
        {
            if (context.Compilation.GetTypeByMetadataName("System.Type") is not null)
            {
                AnalyzeDelegate(context, access);
            }
            return;
        }

        var (reflectionType, lookupName) = (access.TargetMethod.Name, access.Arguments.Length) switch
        {
            ("GetValue", 1) => ("System.Reflection.PropertyInfo", "GetProperty"),
            ("Invoke", 2) => ("System.Reflection.MethodBase", "GetMethod"),
            _ => (null, null),
        };

        if (reflectionType is null ||
            access.Instance is not IInvocationOperation
            {
                Arguments.Length: 1,
                Instance: ITypeOfOperation { TypeOperand: INamedTypeSymbol owner },
            } lookup ||
            lookup.TargetMethod.Name != lookupName ||
            !SymbolEqualityComparer.Default.Equals(access.TargetMethod.ContainingType,
                context.Compilation.GetTypeByMetadataName(reflectionType)) ||
            !SymbolEqualityComparer.Default.Equals(lookup.TargetMethod.ContainingType,
                context.Compilation.GetTypeByMetadataName("System.Type")) ||
            !SymbolEqualityComparer.Default.Equals(owner.ContainingAssembly, context.Compilation.Assembly) ||
            owner.TypeKind != TypeKind.Class ||
            lookup.Arguments[0].Value.ConstantValue is not { HasValue: true, Value: string name })
        {
            return;
        }

        var receiverFirst = access.Arguments.Length == 1 || access.Arguments[0].Parameter?.Ordinal == 0;
        var receiver = access.Arguments[receiverFirst ? 0 : 1].Value;
        if (receiver is IConversionOperation { IsImplicit: true, Conversion.IsReference: true } conversion)
        {
            receiver = conversion.Operand;
        }

        var candidates = owner.GetMembers(name);
        if (!SymbolEqualityComparer.Default.Equals(receiver.Type, owner) || candidates.Length != 1)
        {
            return;
        }

        var candidate = candidates[0];
        var directAccess = lookupName == "GetProperty"
            ? candidate is IPropertySymbol
            {
                IsStatic: false,
                IsIndexer: false,
                GetMethod.DeclaredAccessibility: Accessibility.Public,
            }
            : candidate is IMethodSymbol
            {
                MethodKind: MethodKind.Ordinary,
                DeclaredAccessibility: Accessibility.Public,
                IsStatic: false,
                IsGenericMethod: false,
                Parameters.Length: 0,
            } && HasNoArguments(access.Arguments[receiverFirst ? 1 : 0].Value);

        if (directAccess && !HasInheritedMember(owner, candidate))
        {
            context.ReportDiagnostic(Diagnostic.Create(Rule, access.Syntax.GetLocation(), candidate.Name));
        }
    }

    private static void AnalyzeDelegate(OperationAnalysisContext context, IInvocationOperation access)
    {
        if (access.Instance is IDelegateCreationOperation
            {
                Type: INamedTypeSymbol { DelegateInvokeMethod: { ReturnsVoid: false, Parameters.Length: 0 } },
                Target: IMethodReferenceOperation { Method: { } method },
            } &&
            SymbolEqualityComparer.Default.Equals(method.ContainingAssembly, context.Compilation.Assembly) &&
            access.Arguments.Length == 1 && HasNoArguments(access.Arguments[0].Value))
        {
            context.ReportDiagnostic(Diagnostic.Create(Rule, access.Syntax.GetLocation(), method.Name));
        }
    }

    private static bool HasNoArguments(IOperation operation) =>
        operation.ConstantValue is { HasValue: true, Value: null } ||
        operation is IArrayCreationOperation { Initializer.ElementValues.IsEmpty: true };

    private static bool HasInheritedMember(INamedTypeSymbol owner, ISymbol candidate)
    {
        for (var type = owner.BaseType; type is not null; type = type.BaseType)
        {
            foreach (var member in type.GetMembers(candidate.Name))
            {
                if (member.Kind == candidate.Kind)
                {
                    return true;
                }
            }
        }

        return false;
    }
}
