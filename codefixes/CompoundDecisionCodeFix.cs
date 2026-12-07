using System.Collections.Generic;
using System.Collections.Immutable;
using System.Composition;
using System.Globalization;
using System.Linq;
using System.Threading;
using System.Threading.Tasks;
using Microsoft.CodeAnalysis;
using Microsoft.CodeAnalysis.CodeActions;
using Microsoft.CodeAnalysis.CodeFixes;
using Microsoft.CodeAnalysis.CSharp;
using Microsoft.CodeAnalysis.CSharp.Syntax;
using Microsoft.CodeAnalysis.Formatting;
using Microsoft.CodeAnalysis.Operations;

namespace RugScan.CodeFixes;

[ExportCodeFixProvider(LanguageNames.CSharp, Name = nameof(CompoundDecisionCodeFix)), Shared]
public sealed class CompoundDecisionCodeFix : CodeFixProvider
{
    private const string Title = "Extract a named predicate";
    private const string PredicateName = "ShouldProceed";

    public override ImmutableArray<string> FixableDiagnosticIds => ImmutableArray.Create("RUG0014");

    public override FixAllProvider? GetFixAllProvider() => null;

    public override async Task RegisterCodeFixesAsync(CodeFixContext context)
    {
        var cancellation = context.CancellationToken;
        var root = await context.Document.GetSyntaxRootAsync(cancellation).ConfigureAwait(false);
        var model = await context.Document.GetSemanticModelAsync(cancellation).ConfigureAwait(false);
        if (root is null || model is null || model.SyntaxTree.Options is CSharpParseOptions { LanguageVersion: < LanguageVersion.CSharp8 })
        {
            return;
        }

        foreach (var diagnostic in context.Diagnostics)
        {
            var span = diagnostic.Location.SourceSpan;
            if (root.FindNode(span, getInnermostNodeForTie: true) is not ExpressionSyntax expression ||
                expression.Span != span || CodeFixSafety.Outermost(expression) is not
                    { Parent: IfStatementSyntax { Parent: BlockSyntax block } statement } condition ||
                condition != statement.Condition || CodeFixSafety.HasInteriorTrivia(condition) ||
                block.AncestorsAndSelf().OfType<BlockSyntax>().FirstOrDefault(candidate => candidate.Parent is
                    BaseMethodDeclarationSyntax or LocalFunctionStatementSyntax or AccessorDeclarationSyntax or
                    AnonymousFunctionExpressionSyntax) is not { } scope ||
                model.GetOperation(condition, cancellation) is not { } operation ||
                CodeFixSafety.IsCapturedByCaller(operation, model.Compilation) ||
                model.AnalyzeDataFlow(condition) is not { Succeeded: true } flow ||
                GetInputs(operation, flow, cancellation) is not { } inputs)
            {
                continue;
            }

            var originalDiagnostics = CodeFixSafety.CompilerDiagnostics(model, scope.Span, cancellation).ToArray();
            if (originalDiagnostics.Any(diagnostic => diagnostic.Severity == DiagnosticSeverity.Error))
            {
                continue;
            }

            var name = AvailableName(model, scope, statement.SpanStart);
            var typeFormat = SymbolDisplayFormat.MinimallyQualifiedFormat.AddMiscellaneousOptions(
                SymbolDisplayMiscellaneousOptions.IncludeNullableReferenceTypeModifier);
            var parameters = new List<ParameterSyntax>(inputs.Count);
            foreach (var input in inputs)
            {
                var type = SyntaxFactory.ParseTypeName(input.Type.ToMinimalDisplayString(model, statement.SpanStart, typeFormat));
                var binding = model.GetSpeculativeTypeInfo(statement.SpanStart, type, SpeculativeBindingOption.BindAsTypeOrNamespace);
                if (!SymbolEqualityComparer.Default.Equals(binding.Type, input.Type) ||
                    type.DescendantNodesAndSelf().Any(node => node is AliasQualifiedNameSyntax { Alias.Identifier.Text: "global" }))
                {
                    break;
                }
                parameters.Add(SyntaxFactory.Parameter(input.Name).WithType(type));
            }
            if (parameters.Count != inputs.Count)
            {
                continue;
            }

            var predicate = SyntaxFactory.LocalFunctionStatement(
                    SyntaxFactory.PredefinedType(SyntaxFactory.Token(SyntaxKind.BoolKeyword)),
                    SyntaxFactory.Identifier(name).WithAdditionalAnnotations(RenameAnnotation.Create()))
                .WithModifiers(SyntaxFactory.TokenList(SyntaxFactory.Token(SyntaxKind.StaticKeyword)))
                .WithParameterList(SyntaxFactory.ParameterList(SyntaxFactory.SeparatedList(parameters)))
                .WithExpressionBody(SyntaxFactory.ArrowExpressionClause(condition.WithoutTrivia()))
                .WithSemicolonToken(SyntaxFactory.Token(SyntaxKind.SemicolonToken))
                .WithAdditionalAnnotations(Formatter.Annotation);
            var arguments = inputs.Select(input => SyntaxFactory.Argument(SyntaxFactory.IdentifierName(input.Name)));
            var call = SyntaxFactory.InvocationExpression(SyntaxFactory.IdentifierName(name),
                    SyntaxFactory.ArgumentList(SyntaxFactory.SeparatedList(arguments)))
                .WithTriviaFrom(condition)
                .WithAdditionalAnnotations(Formatter.Annotation);
            var index = block.Statements.IndexOf(statement);
            var updatedBlock = block.WithStatements(block.Statements.Replace(statement, statement.WithCondition(call))
                .Insert(index, predicate));
            var updatedScope = scope == block ? updatedBlock : scope.ReplaceNode(block, updatedBlock);
            Document? changed = await CodeFixSafety.VerifyReplacementAsync(
                context.Document, root, scope, updatedScope, originalDiagnostics, cancellation).ConfigureAwait(false);
            if (changed is null)
            {
                continue;
            }

            context.RegisterCodeFix(CodeAction.Create(Title, _ => Task.FromResult(changed), Title), diagnostic);
        }
    }

    private static List<(ISymbol Symbol, ITypeSymbol Type, SyntaxToken Name)>? GetInputs(
        IOperation condition, DataFlowAnalysis flow, CancellationToken cancellation)
    {
        var inputs = new List<(ISymbol Symbol, ITypeSymbol Type, SyntaxToken Name)>();
        var equality = SymbolEqualityComparer.Default;
        foreach (var operation in condition.DescendantsAndSelf())
        {
            ISymbol symbol;
            switch (operation)
            {
                case ILocalReferenceOperation { Local.RefKind: RefKind.None } local:
                    symbol = local.Local;
                    break;
                case IParameterReferenceOperation { Parameter.RefKind: RefKind.None } parameter:
                    symbol = parameter.Parameter;
                    break;
                case IParenthesizedOperation or ILiteralOperation or IFieldReferenceOperation { Field.IsConst: true }:
                case IConversionOperation { IsImplicit: true, Conversion: { Exists: true, IsUserDefined: false } }:
                case IUnaryOperation { OperatorKind: UnaryOperatorKind.Not, OperatorMethod: null, IsLifted: false }:
                case IBinaryOperation
                {
                    OperatorMethod: null,
                    IsLifted: false,
                    OperatorKind: BinaryOperatorKind.ConditionalAnd or BinaryOperatorKind.ConditionalOr or
                        BinaryOperatorKind.Equals or BinaryOperatorKind.NotEquals or BinaryOperatorKind.LessThan or
                        BinaryOperatorKind.LessThanOrEqual or BinaryOperatorKind.GreaterThan or BinaryOperatorKind.GreaterThanOrEqual,
                }:
                    continue;
                case IPropertyReferenceOperation { Instance.Type.IsReferenceType: true, Syntax: MemberAccessExpressionSyntax } property
                    when CodeFixSafety.FindAutomaticProperty(property.Property, cancellation) is not null:
                    continue;
                default:
                    return null;
            }

            // Only stable variable reads may move ahead of the short-circuit expression as call arguments.
            if (operation.Syntax is not IdentifierNameSyntax identifier || operation.Type is not
                    { TypeKind: not (TypeKind.Dynamic or TypeKind.Error or TypeKind.Pointer), IsRefLikeType: false } type ||
                type is INamedTypeSymbol { IsAnonymousType: true } || flow.Captured.Contains(symbol, equality) ||
                flow.UnsafeAddressTaken.Contains(symbol, equality))
            {
                return null;
            }
            if (!inputs.Any(input => equality.Equals(input.Symbol, symbol)))
            {
                inputs.Add((symbol, type, identifier.Identifier.WithoutTrivia()));
            }
        }

        return inputs;
    }

    private static string AvailableName(SemanticModel model, BlockSyntax scope, int position)
    {
        var names = new HashSet<string>(scope.DescendantTokens().Where(token => token.IsKind(SyntaxKind.IdentifierToken))
            .Select(token => token.ValueText), System.StringComparer.Ordinal);
        var name = PredicateName;
        for (var i = 1; names.Contains(name) || !model.LookupSymbols(position, name: name).IsEmpty; i++)
        {
            name = PredicateName + i.ToString(CultureInfo.InvariantCulture);
        }
        return name;
    }
}
