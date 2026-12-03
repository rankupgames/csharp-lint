using System;
using System.Collections.Immutable;
using System.Globalization;
using System.Linq;
using Microsoft.CodeAnalysis;
using Microsoft.CodeAnalysis.CSharp;
using Microsoft.CodeAnalysis.CSharp.Syntax;
using Microsoft.CodeAnalysis.Diagnostics;
using Microsoft.CodeAnalysis.Operations;

namespace RugScan.Analyzers;

[DiagnosticAnalyzer(LanguageNames.CSharp)]
public sealed class OwnedTypeContractAnalyzer : DiagnosticAnalyzer
{
    private static readonly DiagnosticDescriptor DynamicContract = new(
        "RUG0003",
        "Use a named type in the owned API",
        "Replace dynamic in the contract for '{0}' with a named type",
        "Maintainability",
        DiagnosticSeverity.Warning,
        isEnabledByDefault: false);

    private static readonly DiagnosticDescriptor ObjectReturn = new(
        "RUG0004",
        "Use the known return type in the owned API",
        "All return expressions in '{0}' have type '{1}'",
        "Maintainability",
        DiagnosticSeverity.Warning,
        isEnabledByDefault: false);

    private static readonly DiagnosticDescriptor WeakMap = new(
        "RUG0005",
        "Use a named contract for the domain map",
        "Replace the string-to-object map in the contract for '{0}' with a named type",
        "Maintainability",
        DiagnosticSeverity.Warning,
        isEnabledByDefault: false);

    private static readonly DiagnosticDescriptor RequestParameters = new(
        "RUG0011",
        "Use a named request type for related parameters",
        "Consider grouping the related parameters of '{0}' into a named request type",
        "Maintainability",
        DiagnosticSeverity.Info,
        isEnabledByDefault: false);

    public override ImmutableArray<DiagnosticDescriptor> SupportedDiagnostics =>
        ImmutableArray.Create(DynamicContract, ObjectReturn, WeakMap, RequestParameters);

    public override void Initialize(AnalysisContext context)
    {
        context.ConfigureGeneratedCodeAnalysis(GeneratedCodeAnalysisFlags.None);
        context.EnableConcurrentExecution();
        context.RegisterCompilationStartAction(start =>
        {
            var compilation = start.Compilation;
            Func<ITypeSymbol, bool> isWeakMap = type => IsWeakMap(type, compilation);
            start.RegisterSymbolAction(
                action => AnalyzeSignature(action, isWeakMap),
                SymbolKind.Method, SymbolKind.Property, SymbolKind.Field, SymbolKind.Event);
            var unmanagedPointer = new Lazy<INamedTypeSymbol?>(() => compilation.GetTypeByMetadataName(
                "System.Runtime.InteropServices.UnmanagedFunctionPointerAttribute"));
            start.RegisterSymbolAction(action =>
            {
                if (action.Symbol is INamedTypeSymbol
                    {
                        TypeKind: TypeKind.Delegate,
                        DelegateInvokeMethod: { } signature,
                    } callback &&
                    IsOwnedSignature(callback) &&
                    !callback.GetAttributes().Any(attribute =>
                        attribute.AttributeClass is { MetadataName: "UnmanagedFunctionPointerAttribute" } type &&
                        SymbolEqualityComparer.Default.Equals(type, unmanagedPointer.Value)))
                {
                    ReportCallable(action, signature, isWeakMap);
                }
            }, SymbolKind.NamedType);
            start.RegisterSyntaxNodeAction(AnalyzeReturns, SyntaxKind.MethodDeclaration);
        });
    }

    private static void AnalyzeSignature(SymbolAnalysisContext context, Func<ITypeSymbol, bool> isWeakMap)
    {
        var member = context.Symbol;
        if (!IsOwnedSignature(member))
        {
            return;
        }

        switch (member)
        {
            case IMethodSymbol
                {
                    MethodKind: MethodKind.Ordinary or MethodKind.Constructor or
                                MethodKind.UserDefinedOperator or MethodKind.Conversion,
                } method:
                ReportCallable(context, method, isWeakMap);
                if (method is { MethodKind: MethodKind.Ordinary, DeclaredAccessibility: Accessibility.Public, Parameters.Length: > 1 })
                {
                    ReportRequestParameters(context, method, isWeakMap);
                }
                break;
            case IPropertySymbol property:
                ReportType(context, property, property.Type, isWeakMap);
                foreach (var parameter in property.Parameters)
                {
                    ReportType(context, parameter, parameter.Type, isWeakMap);
                }
                break;
            case IFieldSymbol field:
                ReportType(context, field, field.Type, isWeakMap);
                break;
            case IEventSymbol eventSymbol:
                ReportType(context, eventSymbol, eventSymbol.Type, isWeakMap);
                break;
        }
    }

    private static void ReportRequestParameters(
        SymbolAnalysisContext context, IMethodSymbol method, Func<ITypeSymbol, bool> isWeakMap)
    {
        for (var owner = method.ContainingType; owner is not null; owner = owner.ContainingType)
        {
            if (owner.DeclaredAccessibility != Accessibility.Public)
            {
                return;
            }
        }

        var location = method.Locations[0];
        if (location.SourceTree is not { } tree)
        {
            return;
        }
        const int defaultLimit = 3;
        const string option = "dotnet_code_quality.RUG0011.max_weak_parameters";
        var options = context.Options.AnalyzerConfigOptionsProvider.GetOptions(tree);
        var limit = options.TryGetValue(option, out var setting) &&
                    int.TryParse(setting, NumberStyles.None, CultureInfo.InvariantCulture, out var value) && value > 0
            ? value
            : defaultLimit;

        var consecutive = 0;
        foreach (var parameter in method.Parameters)
        {
            consecutive = parameter.RefKind == RefKind.None && !parameter.IsParams &&
                          IsWeakParameterType(parameter.Type, isWeakMap) ? consecutive + 1 : 0;
            if (consecutive > limit)
            {
                var attributes = method.GetAttributes();
                if (!TestOracleAnalyzer.HasFactAttribute(attributes, context.Compilation) && !attributes.Any(attribute =>
                        attribute.AttributeClass is { MetadataName: "UnmanagedCallersOnlyAttribute" } type &&
                        SymbolEqualityComparer.Default.Equals(type, context.Compilation.GetTypeByMetadataName(
                            "System.Runtime.InteropServices.UnmanagedCallersOnlyAttribute"))))
                {
                    context.ReportDiagnostic(Diagnostic.Create(RequestParameters, location, method.Name));
                }
                return;
            }
        }
    }

    private static bool IsWeakParameterType(ITypeSymbol type, Func<ITypeSymbol, bool> isWeakMap)
    {
        if (type is INamedTypeSymbol { OriginalDefinition.SpecialType: SpecialType.System_Nullable_T } nullable)
        {
            type = nullable.TypeArguments[0];
        }
        return type.SpecialType is SpecialType.System_String or SpecialType.System_Object or
                   SpecialType.System_Boolean or SpecialType.System_Char or
                   SpecialType.System_Byte or SpecialType.System_SByte or SpecialType.System_Int16 or
                   SpecialType.System_UInt16 or SpecialType.System_Int32 or SpecialType.System_UInt32 or
                   SpecialType.System_Int64 or SpecialType.System_UInt64 or SpecialType.System_Single or
                   SpecialType.System_Double or SpecialType.System_Decimal ||
               type.TypeKind == TypeKind.Dynamic || isWeakMap(type);
    }

    private static void ReportCallable(
        SymbolAnalysisContext context, IMethodSymbol signature, Func<ITypeSymbol, bool> isWeakMap)
    {
        ReportType(context, context.Symbol, signature.ReturnType, isWeakMap);
        foreach (var parameter in signature.Parameters)
        {
            ReportType(context, parameter, parameter.Type, isWeakMap);
        }
    }

    private static void ReportType(
        SymbolAnalysisContext context, ISymbol symbol, ITypeSymbol type, Func<ITypeSymbol, bool> isWeakMap)
    {
        if (ContainsType(type, static item => item.TypeKind == TypeKind.Dynamic))
        {
            context.ReportDiagnostic(Diagnostic.Create(DynamicContract, symbol.Locations[0], symbol.Name));
        }
        if (ContainsType(type, isWeakMap) && !symbol.GetAttributes().Any(attribute =>
                IsWeakMapBoundaryAttribute(attribute, context.Compilation)))
        {
            context.ReportDiagnostic(Diagnostic.Create(WeakMap, symbol.Locations[0], symbol.Name));
        }
    }

    private static bool IsWeakMapBoundaryAttribute(AttributeData attribute, Compilation compilation)
    {
        var type = attribute.AttributeClass;
        if (type is { MetadataName: "JsonExtensionDataAttribute", ContainingAssembly.Name: "System.Text.Json" })
        {
            return SymbolEqualityComparer.Default.Equals(type, compilation.GetTypeByMetadataName(
                "System.Text.Json.Serialization.JsonExtensionDataAttribute"));
        }
        return type is { MetadataName: "ParameterAttribute", ContainingAssembly.Name: "Microsoft.AspNetCore.Components" } &&
               SymbolEqualityComparer.Default.Equals(type, compilation.GetTypeByMetadataName(
                   "Microsoft.AspNetCore.Components.ParameterAttribute")) &&
               attribute.NamedArguments.Any(argument => argument is { Key: "CaptureUnmatchedValues", Value.Value: true });
    }

    private static bool ContainsType(ITypeSymbol type, Func<ITypeSymbol, bool> matches)
    {
        if (matches(type))
        {
            return true;
        }
        if (type is IArrayTypeSymbol array)
        {
            return ContainsType(array.ElementType, matches);
        }
        for (var named = type as INamedTypeSymbol; named is not null; named = named.ContainingType)
        {
            foreach (var argument in named.TypeArguments)
            {
                if (ContainsType(argument, matches))
                {
                    return true;
                }
            }
        }
        return false;
    }

    private static bool IsWeakMap(ITypeSymbol type, Compilation compilation)
    {
        if (type is not INamedTypeSymbol { Arity: > 0 } named)
        {
            return false;
        }
        if (IsWeakDictionary(named, compilation))
        {
            return true;
        }
        foreach (var contract in named.AllInterfaces)
        {
            if (IsWeakDictionary(contract, compilation))
            {
                return true;
            }
        }
        return false;
    }

    private static bool IsWeakDictionary(INamedTypeSymbol type, Compilation compilation) =>
        type.MetadataName is "IDictionary`2" or "IReadOnlyDictionary`2" &&
        type.TypeArguments.Length == 2 &&
        type.TypeArguments[0].SpecialType == SpecialType.System_String &&
        type.TypeArguments[1].SpecialType == SpecialType.System_Object &&
        SymbolEqualityComparer.Default.Equals(type.OriginalDefinition,
            compilation.GetTypeByMetadataName("System.Collections.Generic." + type.MetadataName));

    private static bool IsOwnedSignature(ISymbol symbol)
    {
        if (symbol.IsImplicitlyDeclared || symbol.IsOverride || symbol.IsExtern ||
            symbol.DeclaredAccessibility is not (Accessibility.Public or Accessibility.Internal))
        {
            return false;
        }
        var owner = symbol.ContainingType;
        for (var type = symbol as INamedTypeSymbol ?? owner; type is not null; type = type.ContainingType)
        {
            if (type.IsFileLocal || type.IsComImport ||
                type.DeclaredAccessibility is not (Accessibility.Public or Accessibility.Internal))
            {
                return false;
            }
        }
        if (symbol is not INamedTypeSymbol && owner is not null && owner.TypeKind != TypeKind.Interface)
        {
            foreach (var contract in owner.AllInterfaces)
            {
                foreach (var member in contract.GetMembers(symbol.Name))
                {
                    if (SymbolEqualityComparer.Default.Equals(owner.FindImplementationForInterfaceMember(member), symbol))
                    {
                        return false;
                    }
                }
            }
        }
        return true;
    }

    private static void AnalyzeReturns(SyntaxNodeAnalysisContext context)
    {
        var declaration = (MethodDeclarationSyntax)context.Node;
        var returnType = declaration.ReturnType is NullableTypeSyntax nullable ? nullable.ElementType : declaration.ReturnType;
        if (returnType is not (NameSyntax or PredefinedTypeSyntax { Keyword.RawKind: (int)SyntaxKind.ObjectKeyword }) ||
            (declaration.Body is null && declaration.ExpressionBody is null) ||
            context.SemanticModel.GetDeclaredSymbol(declaration, context.CancellationToken) is not
                { MethodKind: MethodKind.Ordinary } method ||
            method.ReturnType.SpecialType != SpecialType.System_Object ||
            !IsOwnedSignature(method) ||
            context.SemanticModel.GetOperation(declaration, context.CancellationToken) is not IMethodBodyOperation body)
        {
            return;
        }

        var returns = new ReturnTypes();
        returns.Visit(body);
        if (returns is { Type: { } type, HasMixedReturns: false })
        {
            context.ReportDiagnostic(Diagnostic.Create(
                ObjectReturn, method.Locations[0], method.Name, type.ToDisplayString()));
        }
    }

    private sealed class ReturnTypes : OperationWalker
    {
        public ITypeSymbol? Type { get; private set; }
        public bool HasMixedReturns { get; private set; }

        public override void VisitAnonymousFunction(IAnonymousFunctionOperation operation) { }

        public override void VisitLocalFunction(ILocalFunctionOperation operation) { }

        public override void VisitReturn(IReturnOperation operation)
        {
            var value = operation.ReturnedValue;
            while (value is IConversionOperation { IsImplicit: true, Conversion.IsUserDefined: false } conversion)
            {
                value = conversion.Operand;
            }
            if (value?.Type is not INamedTypeSymbol { TypeKind: TypeKind.Class or TypeKind.Struct or TypeKind.Enum } type ||
                type.SpecialType == SpecialType.System_Object ||
                (Type is not null && !SymbolEqualityComparer.IncludeNullability.Equals(Type, type)))
            {
                HasMixedReturns = true;
                return;
            }
            Type = type;
        }
    }
}
