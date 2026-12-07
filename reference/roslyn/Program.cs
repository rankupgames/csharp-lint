using System.Collections.Concurrent;
using System.Diagnostics;
using System.Runtime.InteropServices;
using System.Text;
using System.Text.Json;
using Microsoft.CodeAnalysis;
using Microsoft.CodeAnalysis.CSharp;
using Microsoft.CodeAnalysis.CSharp.Syntax;

internal static class Program
{
    private sealed record Finding(string Path, int Line, int Col, string Rule, string Message);

    [StructLayout(LayoutKind.Explicit, Size = 256)]
    private struct FileStatus
    {
        [FieldOffset(28)] public ushort Mode;
    }

    [DllImport("libc", EntryPoint = "statx", SetLastError = true)]
    private static extern int Statx(int directory, string path, int flags, uint mask, out FileStatus status);

    private static bool IsRegularFile(string path, FileAttributes attributes)
    {
        if (!OperatingSystem.IsLinux())
            return (attributes & FileAttributes.Device) == 0;
        if (Statx(-100, path, 0x100, 1, out var status) != 0)
            throw new IOException($"cannot inspect file: {path}", Marshal.GetLastPInvokeError());
        return (status.Mode & 0xf000) == 0x8000;
    }

    public static int Main(string[] args)
    {
        Console.OutputEncoding = new UTF8Encoding(false);
        try
        {
            return Run(args);
        }
        catch (Exception error) when (error is IOException or UnauthorizedAccessException or InvalidDataException
            or DecoderFallbackException or JsonException or ArgumentException or AggregateException)
        {
            Console.Error.WriteLine($"error: {error.GetBaseException().Message}");
            return 2;
        }
    }

    private static int Run(string[] args)
    {
        var parseOptions = CSharpParseOptions.Default;
        if (args.Length >= 2 && args[0] == "--preprocessor-symbols")
        {
            parseOptions = parseOptions.WithPreprocessorSymbols(args[1].Split(','));
            args = args[2..];
        }
        AssertionConfig config;
        if (args.Length == 1 && args[0] == "--buffer-stdin")
            return ScanBuffers(parseOptions);
        if (args.Length == 1 && args[0] is "-" or "--configured-stdin")
        {
            using var input = new StreamReader(Console.OpenStandardInput(), new UTF8Encoding(false, true), false);
            var paths = input.ReadToEnd();
            if (paths.Length == 0 || paths[^1] != '\0')
                throw new InvalidDataException("stdin paths must end with NUL");
            if (args[0] == "--configured-stdin")
            {
                var separator = paths.IndexOf('\0');
                config = AssertionConfig.Parse(paths[..separator]);
                paths = paths[(separator + 1)..];
            }
            else
            {
                config = new AssertionConfig();
            }
            if (paths.Length == 0)
                throw new InvalidDataException("stdin must contain at least one path");
            args = paths[..^1].Split('\0');
            if (args.Any(path => path.Length == 0))
                throw new InvalidDataException("stdin contains an empty path");
        }
        else if (args.Length >= 2 && args[0] == "--config")
        {
            config = AssertionConfig.Load(args[1]);
            args = args[2..];
        }
        else
        {
            config = AssertionConfig.Load(null);
        }
        if (args.Length == 0 || args.Any(path => !File.Exists(path) && !Directory.Exists(path)))
        {
            Console.Error.WriteLine("error: supply one or more existing files or directories");
            return 2;
        }

        var timer = Stopwatch.StartNew();
        var root = Directory.GetCurrentDirectory();
        var files = args.SelectMany(path => Files(Path.GetFullPath(path)))
            .Distinct(OperatingSystem.IsWindows() ? StringComparer.OrdinalIgnoreCase : StringComparer.Ordinal).ToArray();
        var findings = new ConcurrentBag<Finding>();
        var skipped = 0;
        Parallel.ForEach(files, file =>
        {
            var source = File.ReadAllText(file);
            if (!MayHaveFindings(source))
            {
                Interlocked.Increment(ref skipped);
                return;
            }
            var path = Path.GetRelativePath(root, file).Replace(Path.DirectorySeparatorChar, '/');
            foreach (var finding in Scan(path, source, config, parseOptions))
                findings.Add(finding);
        });
        WriteFindings(findings);
        Console.Error.WriteLine($"{files.Length} files, {findings.Count} findings, {skipped} skipped, {timer.ElapsedMilliseconds} ms");
        return 0;
    }

    private static void WriteFindings(IEnumerable<Finding> findings)
    {
        foreach (var finding in SortFindings(findings))
            Console.Write($"{FormatFinding(finding)}\n");
    }

    private static IOrderedEnumerable<Finding> SortFindings(IEnumerable<Finding> findings) =>
        findings.OrderBy(f => f.Path, Comparer<string>.Create(ByteOrder))
            .ThenBy(f => f.Line).ThenBy(f => f.Col).ThenBy(f => f.Rule, StringComparer.Ordinal);

    private static string FormatFinding(Finding finding) =>
        $"{finding.Path}({finding.Line},{finding.Col}): warning {finding.Rule}: {finding.Message}";

    private static int ScanBuffers(CSharpParseOptions parseOptions)
    {
        using var input = new StreamReader(Console.OpenStandardInput(), new UTF8Encoding(false, true), false);
        while (input.ReadLine() is { } line)
        {
            var request = JsonSerializer.Deserialize<BufferRequest>(line)
                ?? throw new InvalidDataException("missing buffer request");
            var config = AssertionConfig.Parse(request.config.GetRawText());
            var source = request.source;
            var rows = MayHaveFindings(source)
                ? SortFindings(Scan("-", source, config, parseOptions.WithPreprocessorSymbols(request.defines)))
                    .Select(FormatFinding)
                : Enumerable.Empty<string>();
            Console.WriteLine(JsonSerializer.Serialize(rows));
        }
        return 0;
    }

    private sealed record BufferRequest(JsonElement config, string source, string[] defines);

    private static int ByteOrder(string? left, string? right) =>
        Encoding.UTF8.GetBytes(left!).AsSpan().SequenceCompareTo(Encoding.UTF8.GetBytes(right!));

    private static IEnumerable<string> Files(string root)
    {
        var rootAttributes = File.GetAttributes(root);
        if ((rootAttributes & FileAttributes.ReparsePoint) != 0)
            yield break;
        if ((rootAttributes & FileAttributes.Directory) == 0)
        {
            if (IsRegularFile(root, rootAttributes))
                yield return root;
            yield break;
        }
        var pending = new Stack<string>();
        pending.Push(root);
        while (pending.TryPop(out var directory))
        {
            if ((File.GetAttributes(directory) & FileAttributes.ReparsePoint) != 0)
                continue;
            foreach (var entry in Directory.EnumerateFileSystemEntries(directory))
            {
                var attributes = File.GetAttributes(entry);
                if ((attributes & FileAttributes.ReparsePoint) != 0)
                    continue;
                if ((attributes & FileAttributes.Directory) != 0)
                {
                    if (Path.GetFileName(entry) is not (".git" or "bin" or "obj"))
                        pending.Push(entry);
                }
                else if (entry.EndsWith(".cs", StringComparison.Ordinal) && IsRegularFile(entry, attributes))
                    yield return entry;
            }
        }
    }

    private static bool MayHaveFindings(string source)
    {
        if (source.Contains("\\u", StringComparison.Ordinal) || source.Contains("\\U", StringComparison.Ordinal) ||
            source.Contains("Fact", StringComparison.Ordinal) || source.Contains("Theory", StringComparison.Ordinal) ||
            source.Contains("Test", StringComparison.Ordinal))
            return true;

        for (var i = source.IndexOf("if", StringComparison.Ordinal); i >= 0; i = source.IndexOf("if", i + 2, StringComparison.Ordinal))
        {
            if ((i == 0 || !WordChar(source[i - 1])) && (i + 2 == source.Length || !WordChar(source[i + 2])))
                return true;
        }
        return source.Contains('(') && StyleRules.HasListBreak(source) ||
            source.Contains("::", StringComparison.Ordinal) && source.Contains("global", StringComparison.Ordinal);
    }

    private static bool WordChar(char value) =>
        value is >= 'a' and <= 'z' or >= 'A' and <= 'Z' or >= '0' and <= '9' or '_';

    private static List<Finding> Scan(string path, string source, AssertionConfig config, CSharpParseOptions parseOptions)
    {
        var tree = CSharpSyntaxTree.ParseText(source, parseOptions);
        var root = tree.GetRoot();
        if (root.ContainsDiagnostics && source.Contains("union", StringComparison.Ordinal) &&
            root.GetDiagnostics().Any(diagnostic => diagnostic.Severity == DiagnosticSeverity.Error))
        {
            var preview = CSharpSyntaxTree.ParseText(source, parseOptions.WithLanguageVersion(LanguageVersion.Preview));
            var previewRoot = preview.GetRoot();
            if (previewRoot.DescendantNodes().OfType<TypeDeclarationSyntax>().Any(declaration =>
                declaration.Keyword.Text == "union" &&
                declaration.ParameterList?.Parameters.Any(parameter => parameter.Identifier.RawKind == 0 ||
                    parameter.Identifier.IsMissing) == true))
            {
                tree = preview;
                root = previewRoot;
            }
        }
        var findings = new List<Finding>();
        void Report(int position, string rule, string message)
        {
            var point = tree.GetLineSpan(new Microsoft.CodeAnalysis.Text.TextSpan(position, 0)).StartLinePosition;
            findings.Add(new Finding(path, point.Line + 1, point.Character + 1, rule, message));
        }

        var lines = tree.GetText().Lines;
        foreach (var node in root.DescendantNodes())
        {
            if (node is AliasQualifiedNameSyntax { Alias.Identifier.Text: "global", ContainsDiagnostics: false } qualified)
            {
                Report(qualified.Alias.SpanStart, "RUG0017", "use a namespace or type name without global::");
                continue;
            }
            if (node is ArgumentListSyntax or ParameterListSyntax or AttributeArgumentListSyntax)
            {
                if (StyleRules.FitsOnOneLine(node, source, lines))
                {
                    if (node is AttributeArgumentListSyntax)
                        Report(node.SpanStart, "RUG0018", "keep these attribute arguments on one line (120 columns)");
                    else
                        Report(node.SpanStart, "RUG0016", "keep this list on one line (120 columns)");
                }
                continue;
            }
            if (node is not IfStatementSyntax statement)
                continue;
            var depth = 1;
            for (var parent = statement.Parent; parent != null; parent = parent.Parent)
            {
                if (parent is AnonymousFunctionExpressionSyntax or LocalFunctionStatementSyntax)
                    break;
                if (parent is IfStatementSyntax { Else: null })
                    depth++;
            }
            if (depth > 2)
                Report(statement.IfKeyword.SpanStart, "RUG0013", $"if nesting depth {depth} exceeds 2; return early");
            if (StyleRules.CanUseGuardClause(statement))
                Report(statement.IfKeyword.SpanStart, "RUG0015", "use a guard clause to reduce nesting");
        }

        var testAssertions = new Dictionary<MethodDeclarationSyntax, bool>();
        var pendingTests = new List<(MethodDeclarationSyntax Method, string Name, List<string> Calls)>();
        foreach (var method in root.DescendantNodes().OfType<MethodDeclarationSyntax>())
        {
            var attributes = method.AttributeLists.SelectMany(list => list.Attributes)
                .Select(attribute => AttributeName(attribute.Name)).ToArray();
            if (!attributes.Any(IsTest))
                continue;
            SyntaxNode? body = (SyntaxNode?)method.Body ?? method.ExpressionBody;
            if (body == null)
                continue;
            var name = Identifier(method.Identifier);
            var hasAssertion = false;
            var expectedException = attributes.Contains("ExpectedException", StringComparer.Ordinal);
            List<string>? calls = null;

            foreach (var part in body.DescendantNodesAndTokens())
            {
                if (part.IsToken)
                {
                    if (!hasAssertion)
                    {
                        var token = part.AsToken();
                        hasAssertion = token.IsKind(SyntaxKind.IdentifierToken) && IsAssertion(Identifier(token));
                    }
                }
                else if (part.AsNode() is InvocationExpressionSyntax invocation)
                {
                    hasAssertion |= !hasAssertion && config.Matches(invocation);
                    if (!hasAssertion && !expectedException)
                    {
                        var called = invocation.Expression switch
                        {
                            SimpleNameSyntax simple => simple,
                            MemberAccessExpressionSyntax { Expression: ThisExpressionSyntax } member => member.Name,
                            _ => null
                        };
                        if (called != null)
                            (calls ??= new List<string>()).Add(Identifier(called.Identifier));
                    }
                    if (FixedDelay(invocation))
                        Report(invocation.SpanStart, "RUG1003", $"test '{name}' waits on a fixed delay; await a condition");
                }
            }
            testAssertions.Add(method, hasAssertion);
            if (!hasAssertion && !expectedException && !Suppressed(method))
                pendingTests.Add((method, name, calls ?? new List<string>()));
        }
        foreach (var tests in pendingTests.GroupBy(test => test.Method.Parent as TypeDeclarationSyntax))
        {
            var calledNames = tests.SelectMany(test => test.Calls).ToHashSet(StringComparer.Ordinal);
            HashSet<string>? helpers = null;
            if (calledNames.Count != 0 && tests.Key is { } type)
            {
                helpers = type.Members.OfType<MethodDeclarationSyntax>()
                    .Where(candidate => calledNames.Contains(Identifier(candidate.Identifier)))
                    .Where(candidate => testAssertions.TryGetValue(candidate, out var asserted) ? asserted :
                        ((SyntaxNode?)candidate.Body ?? candidate.ExpressionBody) is { } helperBody && HasAssertion(helperBody, config))
                    .Select(candidate => Identifier(candidate.Identifier)).ToHashSet(StringComparer.Ordinal);
            }
            foreach (var (method, name, calls) in tests)
            {
                if (helpers != null && calls.Any(helpers.Contains))
                    continue;
                Report(method.Identifier.SpanStart, "RUG1001", $"test '{name}' has no assertion");
            }
        }
        return findings;
    }

    private static bool HasAssertion(SyntaxNode body, AssertionConfig config) => body.DescendantNodesAndTokens()
        .Any(part => part.IsToken
            ? part.AsToken().IsKind(SyntaxKind.IdentifierToken) && IsAssertion(Identifier(part.AsToken()))
            : part.AsNode() is InvocationExpressionSyntax invocation && config.Matches(invocation));

    private static bool Suppressed(MethodDeclarationSyntax method)
    {
        const string prefix = "// rug-ignore RUG1001:";
        var comment = method.GetLeadingTrivia().LastOrDefault(trivia => !trivia.IsKind(SyntaxKind.WhitespaceTrivia)
            && !trivia.IsKind(SyntaxKind.EndOfLineTrivia));
        if (!comment.IsKind(SyntaxKind.SingleLineCommentTrivia))
            return false;
        var text = comment.ToString();
        if (!text.StartsWith(prefix, StringComparison.Ordinal) || text.AsSpan(prefix.Length).Trim().IsEmpty)
            return false;
        var source = method.SyntaxTree.GetText();
        var line = source.Lines.GetLineFromPosition(comment.SpanStart);
        var nextLine = source.Lines.GetLineFromPosition(method.SpanStart);
        return nextLine.LineNumber == line.LineNumber + 1 &&
            source.ToString(Microsoft.CodeAnalysis.Text.TextSpan.FromBounds(line.Start, comment.SpanStart))
                .All(character => character is ' ' or '\t') &&
            source.ToString(Microsoft.CodeAnalysis.Text.TextSpan.FromBounds(nextLine.Start, method.SpanStart))
                .All(character => character is ' ' or '\t');
    }

    private static string Identifier(SyntaxToken token) => token.Text.TrimStart('@');

    private static string AttributeName(NameSyntax name)
    {
        while (true)
        {
            switch (name)
            {
                case QualifiedNameSyntax qualified: name = qualified.Right; continue;
                case AliasQualifiedNameSyntax alias: name = alias.Name; continue;
                case SimpleNameSyntax simple:
                    var value = Identifier(simple.Identifier);
                    return value.EndsWith("Attribute", StringComparison.Ordinal) ? value[..^9] : value;
                default: return "";
            }
        }
    }

    private static bool IsTest(string name) => name is
        "Fact" or "Theory" or "Test" or "TestCase" or "TestCaseSource" or "TestMethod" or "DataTestMethod" or "UnityTest";

    private static bool IsAssertion(string name) => name.EndsWith("Assert", StringComparison.Ordinal) ||
        name.StartsWith("Should", StringComparison.Ordinal) || name.StartsWith("Verify", StringComparison.Ordinal) ||
        name.StartsWith("Assert", StringComparison.Ordinal) ||
        name is "Received" or "DidNotReceive" or "ReceivedWithAnyArgs" or "DidNotReceiveWithAnyArgs";

    private static string? Rightmost(SyntaxNode node) => node switch
    {
        IdentifierNameSyntax identifier => Identifier(identifier.Identifier),
        QualifiedNameSyntax { Right: IdentifierNameSyntax identifier } => Identifier(identifier.Identifier),
        MemberAccessExpressionSyntax { Name: IdentifierNameSyntax identifier } => Identifier(identifier.Identifier),
        _ => null
    };

    private static bool FixedDelay(InvocationExpressionSyntax invocation)
    {
        if (invocation.Expression is not MemberAccessExpressionSyntax { Name: IdentifierNameSyntax name } member)
            return false;
        var receiver = Rightmost(member.Expression);
        if (Identifier(name.Identifier) == "Sleep" && receiver == "Thread")
            return true;
        if (Identifier(name.Identifier) != "Delay" || receiver != "Task" || invocation.ArgumentList.Arguments.Count != 1)
            return false;
        var expression = invocation.ArgumentList.Arguments[0].Expression;
        if (expression.IsKind(SyntaxKind.NumericLiteralExpression))
            return true;
        return expression is InvocationExpressionSyntax span &&
            span.Expression is MemberAccessExpressionSyntax { Name: IdentifierNameSyntax from } spanMember &&
            Identifier(from.Identifier).StartsWith("From", StringComparison.Ordinal) &&
            Rightmost(spanMember.Expression) == "TimeSpan" && span.ArgumentList.Arguments.Count == 1 &&
            span.ArgumentList.Arguments[0].Expression.IsKind(SyntaxKind.NumericLiteralExpression);
    }
}
