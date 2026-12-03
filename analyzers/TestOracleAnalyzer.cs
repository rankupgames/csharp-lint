using System.Collections.Immutable;
using Microsoft.CodeAnalysis;
using Microsoft.CodeAnalysis.CSharp;
using Microsoft.CodeAnalysis.CSharp.Syntax;
using Microsoft.CodeAnalysis.Diagnostics;
using Microsoft.CodeAnalysis.Operations;

namespace RugScan.Analyzers;

[DiagnosticAnalyzer(LanguageNames.CSharp)]
public sealed class TestOracleAnalyzer : DiagnosticAnalyzer
{
    internal const string DiagnosticId = "RUG1009";

    private static readonly DiagnosticDescriptor Rule = new(
        DiagnosticId,
        "Compare with an independent expected value",
        "Use an independent expected value instead of comparing '{0}' with itself",
        "Testing",
        DiagnosticSeverity.Warning,
        isEnabledByDefault: false);

    private static readonly SymbolDisplayFormat OriginDisplay = SymbolDisplayFormat.FullyQualifiedFormat
        .WithMemberOptions(SymbolDisplayMemberOptions.IncludeContainingType | SymbolDisplayMemberOptions.IncludeParameters)
        .WithParameterOptions(SymbolDisplayParameterOptions.IncludeType);

    public override ImmutableArray<DiagnosticDescriptor> SupportedDiagnostics => ImmutableArray.Create(Rule);

    public override void Initialize(AnalysisContext context)
    {
        context.ConfigureGeneratedCodeAnalysis(GeneratedCodeAnalysisFlags.None);
        context.EnableConcurrentExecution();
        context.RegisterSyntaxNodeAction(Analyze, SyntaxKind.InvocationExpression);
    }

    private static void Analyze(SyntaxNodeAnalysisContext context)
    {
        var invocation = (InvocationExpressionSyntax)context.Node;
        if (invocation.Parent is not ExpressionStatementSyntax { Parent: BlockSyntax syntaxBlock } syntaxStatement ||
            invocation.Expression is not (SimpleNameSyntax { Identifier.ValueText: "Equal" } or
                MemberAccessExpressionSyntax { Name.Identifier.ValueText: "Equal" }))
        {
            return;
        }

        // An oracle candidate must immediately follow the declaration of the result or its alias.
        var statementIndex = syntaxBlock.Statements.IndexOf(syntaxStatement);
        if (statementIndex <= 0 || syntaxBlock.Statements[statementIndex - 1] is not LocalDeclarationStatementSyntax ||
            context.SemanticModel.GetOperation(invocation, context.CancellationToken) is not IInvocationOperation
            { TargetMethod: { IsStatic: true, Parameters.Length: 2, ContainingType: { MetadataName: "Assert" } assert } } call ||
            call.Arguments.Length != 2 ||
            ReadLocal(call.Arguments[0].Value) is not { } left ||
            ReadLocal(call.Arguments[1].Value) is not { } right ||
            !SymbolEqualityComparer.Default.Equals(left.Type, right.Type) ||
            !IsScalar(left.Type) ||
            context.ContainingSymbol is not IMethodSymbol test ||
            !SymbolEqualityComparer.Default.Equals(assert, context.Compilation.GetTypeByMetadataName("Xunit.Assert")) ||
            !HasFactAttribute(test.GetAttributes(), context.Compilation) ||
            test.GetDocumentationCommentId() is not { } testSymbol ||
            call.Parent is not IExpressionStatementOperation { Parent: IBlockOperation block } statement)
        {
            return;
        }

        var index = block.Operations.IndexOf(statement);
        if (index < 1 || Declaration(block.Operations[index - 1]) is not { } last)
        {
            return;
        }

        var origin = Origin(left, right, last, block, index);
        if (origin is not { Initializer.Value: { } source } ||
            source is not (IInvocationOperation or IPropertyReferenceOperation or IAwaitOperation) ||
            block.Syntax is not BlockSyntax syntax ||
            context.SemanticModel.AnalyzeDataFlow(syntax) is not { Succeeded: true } flow ||
            CanChangeOutsideBlock(left, flow) || CanChangeOutsideBlock(right, flow))
        {
            return;
        }

        var evidence = ImmutableDictionary<string, string?>.Empty
            .Add("testSymbol", testSymbol)
            .Add("assertion", invocation.WithoutTrivia().NormalizeWhitespace().ToFullString())
            .Add("origin", source.Syntax.WithoutTrivia().NormalizeWhitespace().ToFullString())
            .Add("originEvidenceVersion", "2");
        if (OriginSymbol(source) is { } bound)
        {
            var declaration = (bound as IMethodSymbol)?.ReducedFrom ?? bound;
            if (declaration.OriginalDefinition.GetDocumentationCommentId() is { } id &&
                declaration.ContainingAssembly is { } assembly)
            {
                evidence = evidence
                    .Add("originDeclaration", id)
                    .Add("originAssembly", assembly.Identity.GetDisplayName())
                    .Add("originBinding", bound.ToDisplayString(OriginDisplay));
            }
        }
        context.ReportDiagnostic(Diagnostic.Create(Rule, call.Syntax.GetLocation(), evidence, origin.Symbol.Name));
    }

    private static ISymbol? OriginSymbol(IOperation operation) => operation switch
    {
        IInvocationOperation invocation => invocation.TargetMethod,
        IPropertyReferenceOperation property => property.Property,
        IFieldReferenceOperation field => field.Field,
        IAwaitOperation awaited => OriginSymbol(awaited.Operation),
        IParenthesizedOperation grouped => OriginSymbol(grouped.Operand),
        IConversionOperation { IsImplicit: true, OperatorMethod: null } conversion => OriginSymbol(conversion.Operand),
        _ => null,
    };

    private static bool CanChangeOutsideBlock(ILocalSymbol local, DataFlowAnalysis flow) =>
        flow.Captured.Contains(local, SymbolEqualityComparer.Default) ||
        flow.UnsafeAddressTaken.Contains(local, SymbolEqualityComparer.Default);

    private static IVariableDeclaratorOperation? Origin(
        ILocalSymbol left, ILocalSymbol right, IVariableDeclaratorOperation last, IBlockOperation block, int index)
    {
        var equality = SymbolEqualityComparer.Default;
        var matchesLeft = equality.Equals(last.Symbol, left);
        var matchesRight = equality.Equals(last.Symbol, right);
        if (matchesLeft && matchesRight)
        {
            return last;
        }

        var other = matchesLeft ? right : left;
        return (matchesLeft || matchesRight) && index >= 2 &&
               last.Initializer is { Value: { } value } && equality.Equals(ReadLocal(value), other) &&
               Declaration(block.Operations[index - 2]) is { } source && equality.Equals(source.Symbol, other)
            ? source
            : null;
    }

    private static IVariableDeclaratorOperation? Declaration(IOperation operation) =>
        operation is IVariableDeclarationGroupOperation { Declarations.Length: 1 } group &&
        group.Declarations[0] is { Declarators.Length: 1 } declaration
            ? declaration.Declarators[0]
            : null;

    private static ILocalSymbol? ReadLocal(IOperation value)
    {
        while (value is IParenthesizedOperation parentheses)
        {
            value = parentheses.Operand;
        }
        return value is ILocalReferenceOperation { Local: { RefKind: RefKind.None, IsConst: false } local }
            ? local
            : null;
    }

    private static bool IsScalar(ITypeSymbol type) =>
        type.TypeKind == TypeKind.Enum ||
        type.SpecialType is SpecialType.System_Boolean or SpecialType.System_Char or SpecialType.System_String or
            SpecialType.System_SByte or SpecialType.System_Byte or SpecialType.System_Int16 or SpecialType.System_UInt16 or
            SpecialType.System_Int32 or SpecialType.System_UInt32 or SpecialType.System_Int64 or SpecialType.System_UInt64 or
            SpecialType.System_Single or SpecialType.System_Double or SpecialType.System_Decimal;

    internal static bool HasFactAttribute(ImmutableArray<AttributeData> attributes, Compilation compilation)
    {
        foreach (var attribute in attributes)
        {
            for (var type = attribute.AttributeClass; type is not null; type = type.BaseType)
            {
                if (type.MetadataName == "FactAttribute" &&
                    SymbolEqualityComparer.Default.Equals(type, compilation.GetTypeByMetadataName("Xunit.FactAttribute")))
                {
                    return true;
                }
            }
        }
        return false;
    }
}
