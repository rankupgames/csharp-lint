using System.Collections.Immutable;
using System.Runtime.InteropServices;
using Microsoft.CodeAnalysis;
using Microsoft.CodeAnalysis.CSharp;
using Microsoft.CodeAnalysis.Diagnostics;

internal static class TestOracleProbe
{
    private const string Rule = "RUG1009";

    internal static async Task Verify(DiagnosticAnalyzer analyzer)
    {
        var source = File.ReadAllText(Path.Combine(AppContext.BaseDirectory, "OracleCases.cs"));
        var references = new[]
        {
            typeof(object).Assembly.Location,
            typeof(Xunit.Assert).Assembly.Location,
            typeof(Xunit.FactAttribute).Assembly.Location,
            Path.Combine(RuntimeEnvironment.GetRuntimeDirectory(), "System.Runtime.dll"),
        }.Select(path => MetadataReference.CreateFromFile(path));
        var compilation = CSharpCompilation.Create("OracleFixture",
            [CSharpSyntaxTree.ParseText(source)], references,
            new CSharpCompilationOptions(OutputKind.DynamicallyLinkedLibrary));

        var errors = compilation.GetDiagnostics().Where(diagnostic => diagnostic.Severity == DiagnosticSeverity.Error).ToArray();
        if (errors.Length != 0)
        {
            throw new InvalidOperationException(string.Join(Environment.NewLine, errors.AsEnumerable()));
        }

        var analyzers = ImmutableArray.Create(analyzer);
        var defaults = await compilation.WithAnalyzers(analyzers).GetAnalyzerDiagnosticsAsync();
        if (!defaults.IsEmpty)
        {
            throw new InvalidOperationException("RUG1009 must be opt-in.");
        }

        compilation = compilation.WithOptions(compilation.Options.WithSpecificDiagnosticOptions(
            compilation.Options.SpecificDiagnosticOptions.Add(Rule, ReportDiagnostic.Warn)));
        var enabled = await compilation.WithAnalyzers(analyzers).GetAnalyzerDiagnosticsAsync();
        var actual = enabled.Select(diagnostic => (diagnostic.Id,
                diagnostic.Location.GetLineSpan().StartLinePosition.Line + 1))
            .OrderBy(item => item.Item2);
        var expected = source.Split('\n').Select((line, index) => (line, index))
            .Where(item => item.line.Contains("Expect RUG1009", StringComparison.Ordinal))
            .Select(item => (Rule, item.index + 1)).ToArray();
        if (!actual.SequenceEqual(expected))
        {
            throw new InvalidOperationException(string.Join(Environment.NewLine, enabled.AsEnumerable()));
        }

        Console.WriteLine($"RUG1009 reported the {expected.Length} expected xUnit assertions.");
    }
}
