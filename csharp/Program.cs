using System.Collections.Concurrent;
using System.Diagnostics;
using System.Runtime.InteropServices;
using System.Text;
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
        if (args.Length == 1 && args[0] == "-")
        {
            try
            {
                using var input = new StreamReader(Console.OpenStandardInput(), new UTF8Encoding(false, true), false);
                var paths = input.ReadToEnd();
                if (paths.Length == 0 || paths[^1] != '\0')
                    throw new InvalidDataException("stdin paths must end with NUL");
                args = paths[..^1].Split('\0');
                if (args.Any(path => path.Length == 0))
                    throw new InvalidDataException("stdin contains an empty path");
            }
            catch (Exception error) when (error is IOException or InvalidDataException or DecoderFallbackException)
            {
                Console.Error.WriteLine($"error: cannot read stdin paths: {error.Message}");
                return 2;
            }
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
            foreach (var finding in Scan(path, source))
                findings.Add(finding);
        });
        var sorted = findings.OrderBy(f => f.Path, Comparer<string>.Create(ByteOrder))
            .ThenBy(f => f.Line).ThenBy(f => f.Col).ThenBy(f => f.Rule, StringComparer.Ordinal);
        foreach (var f in sorted)
            Console.WriteLine($"{f.Path}({f.Line},{f.Col}): warning {f.Rule}: {f.Message}");
        Console.Error.WriteLine($"{files.Length} files, {findings.Count} findings, {skipped} skipped, {timer.ElapsedMilliseconds} ms");
        return 0;
    }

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
        // Escapes and non-ASCII boundaries may overcount; never skip possible syntax.
        if (source.Contains("\\u", StringComparison.Ordinal) || source.Contains("\\U", StringComparison.Ordinal) ||
            source.Contains("Fact", StringComparison.Ordinal) || source.Contains("Theory", StringComparison.Ordinal) ||
            source.Contains("Test", StringComparison.Ordinal))
            return true;
        var count = 0;
        for (var i = 0; i + 1 < source.Length; i++)
        {
            if (source[i] == 'i' && source[i + 1] == 'f' &&
                (i == 0 || !WordChar(source[i - 1])) &&
                (i + 2 == source.Length || !WordChar(source[i + 2])) && ++count == 3)
                return true;
        }
        return false;
    }

    private static bool WordChar(char value) =>
        value is >= 'a' and <= 'z' or >= 'A' and <= 'Z' or >= '0' and <= '9' or '_';

    private static List<Finding> Scan(string path, string source)
    {
        var tree = CSharpSyntaxTree.ParseText(source);
        var root = tree.GetRoot();
        var findings = new List<Finding>();
        void Report(int position, string rule, string message)
        {
            var point = tree.GetLineSpan(new Microsoft.CodeAnalysis.Text.TextSpan(position, 0)).StartLinePosition;
            findings.Add(new Finding(path, point.Line + 1, point.Character + 1, rule, message));
        }

        foreach (var statement in root.DescendantNodes().OfType<IfStatementSyntax>())
        {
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
            if (!hasAssertion && !expectedException)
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
                        ((SyntaxNode?)candidate.Body ?? candidate.ExpressionBody) is { } helperBody && HasAssertion(helperBody))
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

    private static bool HasAssertion(SyntaxNode body) => body.DescendantTokens()
        .Any(token => token.IsKind(SyntaxKind.IdentifierToken) && IsAssertion(Identifier(token)));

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
        "Fact" or "Theory" or "Test" or "TestCase" or "TestCaseSource" or "TestMethod" or "DataTestMethod";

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
