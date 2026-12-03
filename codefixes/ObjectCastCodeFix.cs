using System;
using System.Collections.Immutable;
using System.Composition;
using System.Threading;
using System.Threading.Tasks;
using Microsoft.CodeAnalysis;
using Microsoft.CodeAnalysis.CodeActions;
using Microsoft.CodeAnalysis.CodeFixes;
using Microsoft.CodeAnalysis.CSharp;
using Microsoft.CodeAnalysis.CSharp.Syntax;
using Microsoft.CodeAnalysis.Operations;

namespace RugScan.CodeFixes;

[ExportCodeFixProvider(LanguageNames.CSharp, Name = nameof(ObjectCastCodeFix)), Shared]
public sealed class ObjectCastCodeFix : CodeFixProvider
{
    private const string Title = "Remove the casts through object";

    public override ImmutableArray<string> FixableDiagnosticIds => ImmutableArray.Create("RUG0001");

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
            if (root.FindNode(span, getInnermostNodeForTie: true) is CastExpressionSyntax cast && cast.Span == span &&
                model.GetOperation(cast, cancellation) is IConversionOperation { Conversion.IsReference: true } restore)
            {
                var updatedRoot = Rewrite(root, model, cast, restore, cancellation);
                if (updatedRoot is not null)
                {
                    context.RegisterCodeFix(
                        CodeAction.Create(Title, _ => Task.FromResult(context.Document.WithSyntaxRoot(updatedRoot)), Title),
                        diagnostic);
                }
            }
        }
    }

    private static SyntaxNode? Rewrite(
        SyntaxNode root, SemanticModel model, CastExpressionSyntax cast, IConversionOperation restore,
        CancellationToken cancellation)
    {
        if (CodeFixSafety.HasInteriorTrivia(cast) || CodeFixSafety.IsCapturedByCaller(restore, model.Compilation))
        {
            return null;
        }

        var outer = CodeFixSafety.Outermost(cast);
        var operand = Unwrap(restore.Operand);
        if (CodeFixSafety.IsValueContext(outer) &&
            operand is IConversionOperation { IsImplicit: false } widen &&
            StableRoundTripValue(widen, restore, cast.Expression) is { } value)
        {
            return root.ReplaceNode(cast, value.WithTriviaFrom(cast));
        }

        if (outer.Parent is not ReturnStatementSyntax { Parent: BlockSyntax block } statement ||
            operand is not ILocalReferenceOperation { Local.RefKind: RefKind.None } reference)
        {
            return null;
        }

        var index = block.Statements.IndexOf(statement);
        if (index < 1 || block.Statements[index - 1] is not LocalDeclarationStatementSyntax
            {
                Declaration.Variables.Count: 1,
                UsingKeyword.RawKind: 0,
            } prior)
        {
            return null;
        }

        var variable = prior.Declaration.Variables[0];
        if (variable.Initializer is not { Value: { } initializer } clause ||
            !SymbolEqualityComparer.Default.Equals(model.GetDeclaredSymbol(variable, cancellation), reference.Local) ||
            model.GetOperation(clause, cancellation) is not IVariableInitializerOperation
            { Value: IConversionOperation source } ||
            StableRoundTripValue(source, restore, initializer) is not { } original ||
            CodeFixSafety.HasInteriorTrivia(initializer) || !OnlyUsedAt(block, reference, model, cancellation))
        {
            return null;
        }

        var declaration = prior.Declaration;
        var typed = prior.WithDeclaration(declaration
            .WithType(cast.Type.WithTriviaFrom(declaration.Type))
            .WithVariables(SyntaxFactory.SingletonSeparatedList(variable.WithInitializer(
                clause.WithValue(original.WithTriviaFrom(initializer))))));
        var returned = statement.ReplaceNode(cast, ((ExpressionSyntax)reference.Syntax).WithTriviaFrom(cast));
        var statements = block.Statements.Replace(statement, returned);
        return root.ReplaceNode(block, block.WithStatements(statements.Replace(statements[index - 1], typed)));
    }

    private static ExpressionSyntax? StableRoundTripValue(
        IConversionOperation widen, IConversionOperation restore, ExpressionSyntax widenedExpression)
    {
        var value = Unwrap(widen.Operand);
        if (widen.IsTryCast || !widen.Conversion.IsReference || widen.Type?.SpecialType != SpecialType.System_Object ||
            value?.Type is not { IsReferenceType: true, TypeKind: not TypeKind.Dynamic } type ||
            type.SpecialType == SpecialType.System_Object ||
            !SymbolEqualityComparer.IncludeNullability.Equals(type, restore.Type))
        {
            return null;
        }

        if (value is not (IParameterReferenceOperation or ILocalReferenceOperation { Local.IsConst: false }))
        {
            return null;
        }

        // Bound operations omit null-forgiving operators. Retain the original syntax around the stable value.
        if (widen.IsImplicit)
        {
            return widenedExpression;
        }
        return widenedExpression.FindNode(widen.Syntax.Span, getInnermostNodeForTie: true) is CastExpressionSyntax cast
            ? widenedExpression.ReplaceNode(cast, cast.Expression.WithTriviaFrom(cast))
            : null;
    }

    private static IOperation? Unwrap(IOperation? operation)
    {
        while (operation is IParenthesizedOperation parentheses)
        {
            operation = parentheses.Operand;
        }
        return operation;
    }

    private static bool OnlyUsedAt(
        BlockSyntax block, ILocalReferenceOperation reference, SemanticModel model, CancellationToken cancellation)
    {
        foreach (var node in block.DescendantNodes())
        {
            if (node is not IdentifierNameSyntax name || name.Span == reference.Syntax.Span ||
                !string.Equals(name.Identifier.ValueText, reference.Local.Name, StringComparison.Ordinal))
            {
                continue;
            }

            var bound = model.GetSymbolInfo(name, cancellation).Symbol;
            if (bound is null || SymbolEqualityComparer.Default.Equals(bound, reference.Local))
            {
                return false;
            }
        }
        return true;
    }
}
