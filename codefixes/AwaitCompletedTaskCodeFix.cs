using System.Collections.Immutable;
using System.Composition;
using System.Linq;
using System.Threading;
using System.Threading.Tasks;
using Microsoft.CodeAnalysis;
using Microsoft.CodeAnalysis.CodeActions;
using Microsoft.CodeAnalysis.CodeFixes;
using Microsoft.CodeAnalysis.CSharp;
using Microsoft.CodeAnalysis.CSharp.Syntax;
using Microsoft.CodeAnalysis.Operations;

namespace RugScan.CodeFixes;

[ExportCodeFixProvider(LanguageNames.CSharp, Name = nameof(AwaitCompletedTaskCodeFix)), Shared]
public sealed class AwaitCompletedTaskCodeFix : CodeFixProvider
{
    private const string TasksNamespace = "System.Threading.Tasks.";
    private const string Title = "Await the completed task";

    public override ImmutableArray<string> FixableDiagnosticIds => ImmutableArray.Create("RUG0009");

    public override FixAllProvider? GetFixAllProvider() => null;

    public override async Task RegisterCodeFixesAsync(CodeFixContext context)
    {
        var cancellation = context.CancellationToken;
        var root = await context.Document.GetSyntaxRootAsync(cancellation).ConfigureAwait(false);
        var model = await context.Document.GetSemanticModelAsync(cancellation).ConfigureAwait(false);
        if (root is null || model is null)
        {
            return;
        }

        foreach (var diagnostic in context.Diagnostics)
        {
            var span = diagnostic.Location.SourceSpan;
            if (root.FindNode(span, getInnermostNodeForTie: true) is not ConditionalAccessExpressionSyntax access ||
                access.Span != span || access.Parent is not ExpressionStatementSyntax statement ||
                CodeFixSafety.HasInteriorTrivia(access) || !CanAwaitAtStart(model, statement, cancellation))
            {
                continue;
            }

            var operation = model.GetOperation(access, cancellation);
            while (operation is IConditionalAccessOperation conditional)
            {
                operation = conditional.WhenNotNull;
            }
            if (operation is not IInvocationOperation invocation ||
                CodeFixSafety.IsCapturedByCaller(invocation, model.Compilation) ||
                !TryClassifyAwaitable(invocation.Type, model.Compilation, out var valueTask) ||
                !ReturnsCompletedAwaitable(model.Compilation, invocation.TargetMethod, valueTask, cancellation) ||
                valueTask && model.SyntaxTree.Options is CSharpParseOptions { LanguageVersion: < LanguageVersion.CSharp7_1 })
            {
                continue;
            }

            ExpressionSyntax? fallback = valueTask
                ? SyntaxFactory.LiteralExpression(SyntaxKind.DefaultLiteralExpression, SyntaxFactory.Token(SyntaxKind.DefaultKeyword))
                : BindCompletedTaskReference(model, access.SpanStart);
            if (fallback is null)
            {
                continue;
            }

            var coalesce = SyntaxFactory.BinaryExpression(SyntaxKind.CoalesceExpression, access.WithoutTrivia(),
                SyntaxFactory.Token(SyntaxKind.QuestionQuestionToken)
                    .WithLeadingTrivia(SyntaxFactory.Space).WithTrailingTrivia(SyntaxFactory.Space),
                fallback);
            var awaited = SyntaxFactory.AwaitExpression(SyntaxFactory.ParenthesizedExpression(coalesce))
                .WithAwaitKeyword(SyntaxFactory.Token(SyntaxKind.AwaitKeyword).WithTrailingTrivia(SyntaxFactory.Space))
                .WithTriviaFrom(access);

            var annotation = new SyntaxAnnotation();
            var changedRoot = root.ReplaceNode(statement, statement.WithExpression(awaited).WithAdditionalAnnotations(annotation));
            var changed = context.Document.WithSyntaxRoot(changedRoot);
            var changedMethod = changedRoot.GetAnnotatedNodes(annotation).Single().Parent!.Parent!;
            var verifiedModel = await changed.GetSemanticModelAsync(cancellation).ConfigureAwait(false);
            if (verifiedModel is null || verifiedModel.GetDiagnostics(changedMethod.Span, cancellation)
                .Any(item => item.Severity == DiagnosticSeverity.Error))
            {
                continue;
            }

            context.RegisterCodeFix(CodeAction.Create(Title, _ => Task.FromResult(changed), Title), diagnostic);
        }
    }

    private static bool CanAwaitAtStart(
        SemanticModel model, ExpressionStatementSyntax statement, CancellationToken cancellation)
    {
        // The first statement of the async body has no preceding local lifetime to extend across an await.
        return statement.Parent is BlockSyntax { Parent: MethodDeclarationSyntax or LocalFunctionStatementSyntax } body &&
               body.Statements[0] == statement &&
               !statement.DescendantNodes().Any(node => node is SingleVariableDesignationSyntax) &&
               model.GetEnclosingSymbol(statement.SpanStart, cancellation) is IMethodSymbol
               {
                   IsAsync: true,
                   ContainingType.IsRefLikeType: false,
               } caller &&
               TryClassifyAwaitable(caller.ReturnType, model.Compilation, out _) &&
               !caller.Parameters.Any(parameter => parameter.RefKind != RefKind.None || parameter.Type.IsRefLikeType) &&
               !caller.GetAttributes().Any(attribute => attribute.AttributeClass?.MetadataName == "AsyncMethodBuilderAttribute");
    }

    private static bool TryClassifyAwaitable(ITypeSymbol? type, Compilation compilation, out bool valueTask)
    {
        if (type is not INamedTypeSymbol named)
        {
            valueTask = false;
            return false;
        }

        var name = named.MetadataName;
        valueTask = name is "ValueTask" or "ValueTask`1";
        return (valueTask || name is "Task" or "Task`1") &&
               SymbolEqualityComparer.Default.Equals(named.OriginalDefinition,
                   GetFrameworkTaskType(compilation, name));
    }

    private static ExpressionSyntax? BindCompletedTaskReference(SemanticModel model, int position)
    {
        INamedTypeSymbol? task = GetFrameworkTaskType(model.Compilation, "Task");
        if (task is null)
        {
            return null;
        }

        foreach (string name in new[] { "Task.CompletedTask", TasksNamespace + "Task.CompletedTask" })
        {
            ExpressionSyntax expression = SyntaxFactory.ParseExpression(name);
            SymbolInfo binding = model
                .GetSpeculativeSymbolInfo(position, expression, SpeculativeBindingOption.BindAsExpression);
            if (binding.Symbol is IPropertySymbol { Name: "CompletedTask", IsStatic: true } property &&
                SymbolEqualityComparer.Default.Equals(property.ContainingType, task))
            {
                return expression;
            }
        }
        return null;
    }

    private static INamedTypeSymbol? GetFrameworkTaskType(Compilation compilation, string name)
    {
        // A project can define the same metadata name with its own awaiter or factories.
        var type = compilation.GetTypeByMetadataName(TasksNamespace + name);
        var coreLibrary = compilation.GetSpecialType(SpecialType.System_Object).ContainingAssembly;
        return SymbolEqualityComparer.Default.Equals(type?.ContainingAssembly, coreLibrary) ? type : null;
    }

    private static bool ReturnsCompletedAwaitable(
        Compilation compilation, IMethodSymbol method, bool valueTask, CancellationToken cancellation)
    {
        if (method is not
            {
                MethodKind: MethodKind.Ordinary,
                IsStatic: false,
                IsVirtual: false,
                IsOverride: false,
                IsAbstract: false,
                IsExtern: false,
                IsAsync: false,
                RefKind: RefKind.None,
                DeclaringSyntaxReferences.Length: 1,
            } ||
            method.DeclaringSyntaxReferences[0].GetSyntax(cancellation) is not MethodDeclarationSyntax declaration ||
            compilation.GetSemanticModel(declaration.SyntaxTree).GetOperation(declaration, cancellation) is not
                IMethodBodyOperation body ||
            (body.ExpressionBody ?? body.BlockBody)?.Operations is not { Length: 1 } operations ||
            operations[0] is not IReturnOperation { ReturnedValue: { } value })
        {
            return false;
        }

        // Roslyn wraps a target-typed default in a built-in conversion.
        while (value is IConversionOperation { IsImplicit: true, Conversion: { Exists: true, IsUserDefined: false } } conversion &&
               (conversion.Conversion.IsIdentity || conversion.Conversion.IsReference ||
                valueTask && conversion.Operand is IDefaultValueOperation))
        {
            value = conversion.Operand;
        }

        if (valueTask && value is IDefaultValueOperation)
        {
            return true;
        }

        var factoryType = value switch
        {
            IPropertyReferenceOperation { Property: { Name: "CompletedTask", IsStatic: true } property } => property.ContainingType,
            IInvocationOperation { TargetMethod: { Name: "FromResult", IsStatic: true } factory } => factory.ContainingType,
            _ => null,
        };
        return factoryType is not null && SymbolEqualityComparer.Default.Equals(factoryType,
            GetFrameworkTaskType(compilation, valueTask ? "ValueTask" : "Task"));
    }
}
