using Microsoft.CodeAnalysis;
using Microsoft.CodeAnalysis.CSharp;
using Microsoft.CodeAnalysis.CSharp.Syntax;
using Microsoft.CodeAnalysis.Text;

internal static class StyleRules
{
    private const string LineBreaks = "\r\n\u0085\u2028\u2029";

    internal static bool HasListBreak(string source)
    {
        var offset = 0;
        while (offset < source.Length)
        {
            var relative = source.AsSpan(offset).IndexOfAny(LineBreaks);
            if (relative < 0)
                break;
            var lineBreak = offset + relative;
            var before = lineBreak - 1;
            while (before >= 0 && char.IsWhiteSpace(source[before]))
                before--;
            if (before >= 0 && source[before] is '(' or ',')
                return true;

            offset = lineBreak + 1;
            while (offset < source.Length && char.IsWhiteSpace(source[offset]))
                offset++;
            if (offset < source.Length && source[offset] is ')' or ',')
                return true;
        }
        return false;
    }

    internal static bool CanUseGuardClause(IfStatementSyntax statement)
    {
        if (statement.Else != null || statement.Condition.IsMissing || statement.Statement is not BlockSyntax body ||
            body.Statements.Count == 0 || (body.Statements.Count == 1 && IsSimpleReturn(body.Statements[0])) ||
            statement.Parent is not BlockSyntax block)
            return false;

        var index = block.Statements.Count - 1;
        while (block.Statements[index] is LocalFunctionStatementSyntax)
            index--;
        var last = block.Statements[index];
        var hasReturn = IsSimpleReturn(last);
        if (hasReturn)
        {
            do
            {
                index--;
            }
            while (index >= 0 && block.Statements[index] is LocalFunctionStatementSyntax);
        }
        if (index < 0 || block.Statements[index] != statement)
            return false;

        var canExit = block.Parent switch
        {
            ConstructorDeclarationSyntax or DestructorDeclarationSyntax => !hasReturn || last is ReturnStatementSyntax { Expression: null },
            AccessorDeclarationSyntax accessor when !accessor.IsKind(SyntaxKind.GetAccessorDeclaration) =>
                !hasReturn || last is ReturnStatementSyntax { Expression: null },
            AccessorDeclarationSyntax or OperatorDeclarationSyntax or ConversionOperatorDeclarationSyntax => hasReturn,
            MethodDeclarationSyntax method => hasReturn || CanExitWithoutValue(method.ReturnType, method.Modifiers, block),
            LocalFunctionStatementSyntax local => hasReturn || CanExitWithoutValue(local.ReturnType, local.Modifiers, block),
            AnonymousFunctionExpressionSyntax function => hasReturn || HasActionType(function),
            _ => false,
        };
        if (!canExit)
            return false;

        var names = DeclaredNames(statement).ToHashSet(StringComparer.Ordinal);
        return names.Count == 0 || !block.Statements.Where(other => other != statement)
            .SelectMany(DeclaredNames).Any(names.Contains);
    }

    private static bool IsSimpleReturn(StatementSyntax statement) => statement switch
    {
        ReturnStatementSyntax { Expression: null } or ThrowStatementSyntax { Expression: null } => true,
        ReturnStatementSyntax { Expression: LiteralExpressionSyntax literal } => literal.Kind() is
            SyntaxKind.TrueLiteralExpression or SyntaxKind.FalseLiteralExpression or SyntaxKind.NullLiteralExpression or SyntaxKind.DefaultLiteralExpression,
        _ => false,
    };

    private static bool CanExitWithoutValue(TypeSyntax type, SyntaxTokenList modifiers, BlockSyntax body) =>
        type is PredefinedTypeSyntax primitive && primitive.Keyword.IsKind(SyntaxKind.VoidKeyword) ||
        TypeName(type) is IdentifierNameSyntax { Identifier.ValueText: "Task" } && modifiers.Any(SyntaxKind.AsyncKeyword) ||
        TypeName(type)?.Identifier.ValueText == "IEnumerable" && body.DescendantNodes(node =>
            node is not (LocalFunctionStatementSyntax or AnonymousFunctionExpressionSyntax)).Any(node => node is YieldStatementSyntax);

    private static bool HasActionType(AnonymousFunctionExpressionSyntax function)
    {
        SyntaxNode expression = function;
        while (expression.Parent is ParenthesizedExpressionSyntax parenthesized)
            expression = parenthesized;
        var type = expression.Parent switch
        {
            CastExpressionSyntax cast => cast.Type,
            EqualsValueClauseSyntax { Parent: VariableDeclaratorSyntax { Parent: VariableDeclarationSyntax declaration } } => declaration.Type,
            _ => null,
        };
        return TypeName(type)?.Identifier.ValueText == "Action";
    }

    private static SimpleNameSyntax? TypeName(TypeSyntax? type) => type switch
    {
        SimpleNameSyntax simple => simple,
        QualifiedNameSyntax qualified => qualified.Right,
        AliasQualifiedNameSyntax alias => alias.Name,
        _ => null,
    };

    private static IEnumerable<string> DeclaredNames(SyntaxNode statement)
    {
        foreach (var node in statement.DescendantNodesAndSelf())
        {
            var name = node switch
            {
                VariableDeclaratorSyntax variable => variable.Identifier,
                SingleVariableDesignationSyntax variable => variable.Identifier,
                ForEachStatementSyntax loop => loop.Identifier,
                CatchDeclarationSyntax caught => caught.Identifier,
                ParameterSyntax parameter => parameter.Identifier,
                _ => default,
            };
            if (name.RawKind != 0 && !name.IsMissing)
                yield return name.ValueText;
        }
    }

    internal static bool FitsOnOneLine(SyntaxNode list, string source, TextLineCollection lines)
    {
        var start = list.SpanStart;
        var end = list.Span.End;
        if (source.AsSpan(start, end - start).IndexOfAny(LineBreaks) < 0 || list.ContainsDiagnostics)
            return false;

        var first = lines.GetLineFromPosition(start);
        var last = lines.GetLineFromPosition(end);
        var width = Columns(source.AsSpan(first.Start, start - first.Start)) +
            Columns(source.AsSpan(end, last.End - end)) + 2;
        var position = start + 1;
        var items = 0;
        foreach (var part in list.ChildNodesAndTokens())
        {
            if (part.IsKind(SyntaxKind.OpenParenToken) || part.IsKind(SyntaxKind.CloseParenToken))
                continue;
            if (!source.AsSpan(position, part.SpanStart - position).IsWhiteSpace())
                return false;
            if (part.IsNode)
            {
                if (part.Span.End > lines.GetLineFromPosition(part.SpanStart).End)
                    return false;
                width += Columns(source.AsSpan(part.SpanStart, part.Span.Length)) + (items++ == 0 ? 0 : 2);
                if (width > 120)
                    return false;
            }
            position = part.Span.End;
        }
        return items > 0 && source.AsSpan(position, end - 1 - position).IsWhiteSpace();
    }

    private static int Columns(ReadOnlySpan<char> text)
    {
        var width = text.Length;
        foreach (var character in text)
        {
            if (character == '\t')
                width += 3;
        }
        return width;
    }
}
