using System.Collections.Immutable;
using System.Composition.Hosting;
using System.Reflection;
using Microsoft.CodeAnalysis;
using Microsoft.CodeAnalysis.CodeActions;
using Microsoft.CodeAnalysis.CodeFixes;
using Microsoft.CodeAnalysis.CSharp;
using Microsoft.CodeAnalysis.Diagnostics;

var package = Path.GetFullPath(args.Single());
var analyzerAssembly = Assembly.LoadFrom(Path.Combine(package, "RugScan.Analyzers.dll"));
var analyzers = new Dictionary<string, DiagnosticAnalyzer>
{
    ["RUG0001"] = LoadAnalyzer("ObjectCastAnalyzer"),
    ["RUG0007"] = LoadAnalyzer("ReflectionAccessAnalyzer"),
    ["RUG0009"] = LoadAnalyzer("UnobservedTaskAnalyzer"),
    ["RUG0014"] = LoadAnalyzer("CompoundDecisionAnalyzer"),
};
var fixAssembly = Assembly.LoadFrom(Path.Combine(package, "RugScan.CodeFixes.dll"));
using var exports = new ContainerConfiguration().WithAssembly(fixAssembly).CreateContainer();
var providers = exports.GetExports<CodeFixProvider>().ToArray();

var cases = new[]
{
    new Case("expression body",
        "static string Copy(string input) => (string)(object)input;",
        "static string Copy(string input) => input;"),
    new Case("null suppression on the operand",
        "static string Copy([System.Diagnostics.CodeAnalysis.AllowNull] string input) => (string)(object)input!;",
        "static string Copy([System.Diagnostics.CodeAnalysis.AllowNull] string input) => input!;"),
    new Case("statement return",
        "static string Copy(string input) { return ((string)(object)input); }",
        "static string Copy(string input) { return (input); }"),
    new Case("typed variable",
        "static string Copy(string input) { string copy = (string)(object)input; return copy; }",
        "static string Copy(string input) { string copy = input; return copy; }"),
    new Case("adjacent local with implicit widening",
        "static string Copy(string input) { object copy = input; return (string)copy; }",
        "static string Copy(string input) { string copy = input; return copy; }"),
    new Case("adjacent local with null suppression",
        "static string Copy([System.Diagnostics.CodeAnalysis.AllowNull] string input) { object copy = input!; return (string)copy; }",
        "static string Copy([System.Diagnostics.CodeAnalysis.AllowNull] string input) { string copy = input!; return copy; }"),
    new Case("adjacent local with explicit widening",
        "static string Copy(string input) { object copy = (object)input; return (string)copy; }",
        "static string Copy(string input) { string copy = input; return copy; }"),
    new Case("adjacent local with explicit widening and null suppression",
        "static string Copy([System.Diagnostics.CodeAnalysis.AllowNull] string input) { object copy = (object)input!; return (string)copy; }",
        "static string Copy([System.Diagnostics.CodeAnalysis.AllowNull] string input) { string copy = input!; return copy; }"),
    new Case("inferred declaration",
        "static string Copy(string input) { var copy = (string)(object)input; return copy; }"),
    new Case("interior comment",
        "static string Copy(string input) => (string)/* keep */(object)input;"),
    new Case("interior newline",
        "static string Copy(string input) => (string)\n    (object)input;"),
    new Case("follow-up use from a local function",
        "static string Copy(string input) { object copy = input; return (string)copy; object Read() => copy; }"),
    new Case("caller argument spelling",
        """
        static string Copy(string input) => Record((string)(object)input);
        static string Record(string input, [System.Runtime.CompilerServices.CallerArgumentExpression("input")] string text = "") => text;
        """,
        Result: "(string)(object)input"),
    new Case("caller captures a lambda containing the cast",
        """
        static string Copy(string input) => Record(() => { return (string)(object)input; });
        static string Record(System.Func<string> action,
            [System.Runtime.CompilerServices.CallerArgumentExpression("action")] string text = "") => text;
        """,
        Result: "() => { return (string)(object)input; }"),
    new Case("explicit caller text leaves the lambda editable",
        """
        static string Copy(string input) => Record(() => { return (string)(object)input; }, "value");
        static string Record(System.Func<string> action,
            [System.Runtime.CompilerServices.CallerArgumentExpression("action")] string text = "") => text;
        """,
        """
        static string Copy(string input) => Record(() => { return input; }, "value");
        static string Record(System.Func<string> action,
            [System.Runtime.CompilerServices.CallerArgumentExpression("action")] string text = "") => text;
        """),
    new Case("extension method captures the receiver containing the cast",
        """
        static string Copy(string input) => ((System.Func<string>)(() => { return (string)(object)input; })).Record();
        """,
        AdditionalSource: """
        static class Captures
        {
            public static string Record(this System.Func<string> action,
                [System.Runtime.CompilerServices.CallerArgumentExpression("action")] string text = "") =>
                text.Contains("(string)(object)") ? "value" : "changed";
        }
        """),
    new Case("automatic getter",
        """public string Label { get; } = "value"; public object? Copy() => typeof(Probe).GetProperty(nameof(Label))!.GetValue(this);""",
        """public string Label { get; } = "value"; public object? Copy() => (object?)this.Label;""",
        Rule: "RUG0007"),
    new Case("automatic getter with an escaped name",
        """public int @event { get; } = 42; public object? Copy() => typeof(Probe).GetProperty("event")!.GetValue(this);""",
        """public int @event { get; } = 42; public object? Copy() => (object?)this.@event;""",
        Result: "42", Rule: "RUG0007"),
    new Case("constant method",
        """public string Label() => "value"; public object? Copy() => typeof(Probe).GetMethod(nameof(Label))!.Invoke(this, null);""",
        """public string Label() => "value"; public object? Copy() => (object?)this.Label();""",
        Rule: "RUG0007"),
    new Case("constant method with named arguments and an escaped name",
        """public int @event() { return 42; } public object? Copy() => typeof(Probe).GetMethod("event")!.Invoke(parameters: null, obj: this);""",
        """public int @event() { return 42; } public object? Copy() => (object?)this.@event();""",
        Result: "42", Rule: "RUG0007"),
    new Case("obsolete getter would add a compiler error",
        """[System.Obsolete("Use the current label", true)] public string Label { get; } = "value"; public object? Copy() => typeof(Probe).GetProperty("Label")!.GetValue(this);""",
        Rule: "RUG0007"),
    new Case("obsolete getter would add a compiler warning",
        """[System.Obsolete("Use the current label")] public string Label { get; } = "value"; public object? Copy() => typeof(Probe).GetProperty("Label")!.GetValue(this);""",
        Rule: "RUG0007"),
    new Case("method exception translation",
        """
        public string Label() => throw new System.InvalidOperationException();
        public object? Copy() {
            try { return typeof(Probe).GetMethod(nameof(Label))!.Invoke(this, null); }
            catch (System.Reflection.TargetInvocationException) { return "wrapped"; }
        }
        """,
        Result: "wrapped", Rule: "RUG0007"),
    new Case("method with an argument array",
        """public string Label() => "value"; public object? Copy() => typeof(Probe).GetMethod("Label")!.Invoke(this, new object[0] { });""",
        Rule: "RUG0007"),
    new Case("getter exception translation",
        """
        public string Label => throw new System.InvalidOperationException();
        public object? Copy() {
            try { return typeof(Probe).GetProperty(nameof(Label))!.GetValue(this); }
            catch (System.Reflection.TargetInvocationException) { return "wrapped"; }
        }
        """,
        Result: "wrapped", Rule: "RUG0007"),
    new Case("receiver can be null",
        """
        public string Label { get; } = "value";
        public object? Copy() {
            try { return Read(null); }
            catch (System.Reflection.TargetException) { return "missing receiver"; }
        }
        static object? Read(Probe? peer) => typeof(Probe).GetProperty("Label")!.GetValue(peer);
        """,
        Result: "missing receiver", Rule: "RUG0007"),
    new Case("constructor captures the reflected property read",
        """
        public string Label { get; } = "value";
        public object? Copy() => new Capture(() => { return typeof(Probe).GetProperty(nameof(Label))!.GetValue(this); }).Text;
        sealed class Capture
        {
            public string Text { get; }
            public Capture(System.Func<object?> action,
                [System.Runtime.CompilerServices.CallerArgumentExpression("action")] string text = "") =>
                Text = text.Contains(".GetValue(this)") ? "value" : "changed";
        }
        """, Rule: "RUG0007"),
}.Concat(AwaitTaskCases.All).Concat(DecisionCases.All).ToArray();

foreach (var test in cases)
{
    using var workspace = new AdhocWorkspace();
    var analyzer = analyzers[test.Rule];
    var project = workspace.AddProject("Probe", LanguageNames.CSharp)
        .WithCompilationOptions(new CSharpCompilationOptions(OutputKind.DynamicallyLinkedLibrary,
            nullableContextOptions: NullableContextOptions.Enable,
            specificDiagnosticOptions: ImmutableDictionary<string, ReportDiagnostic>.Empty.Add(test.Rule, ReportDiagnostic.Warn)))
        .AddMetadataReference(MetadataReference.CreateFromFile(typeof(object).Assembly.Location));
    var document = project.AddDocument("Probe.cs", Wrap(test, test.Source));
    if (test.AdditionalSource is { } additionalSource)
    {
        document = document.Project.AddDocument("Additional.cs", additionalSource).Project.GetDocument(document.Id)!;
    }
    var compilation = (await document.Project.GetCompilationAsync())!;
    Check(CompileAndRun(compilation) == test.Result, test.Name, "unexpected original behavior");
    var diagnostics = (await compilation.WithAnalyzers(ImmutableArray.Create(analyzer)).GetAnalyzerDiagnosticsAsync())
        .Where(finding => finding.Id == test.Rule).ToArray();
    var expectedCount = test.ExpectsDiagnostic ? 1 : 0;
    Check(diagnostics.Length == expectedCount, test.Name,
        $"expected {expectedCount} diagnostic(s), found {diagnostics.Length}");
    if (!test.ExpectsDiagnostic)
    {
        continue;
    }
    var diagnostic = diagnostics[0];
    var provider = providers.SingleOrDefault(fix => fix.FixableDiagnosticIds.Contains(test.Rule));
    Check(provider is not null, test.Name, "missing provider");
    var actions = new List<CodeAction>();
    await provider!.RegisterCodeFixesAsync(new CodeFixContext(
        document, diagnostic, (action, _) => actions.Add(action), CancellationToken.None));
    if (test.Fixed is null)
    {
        Check(actions.Count == 0, test.Name, "a fix was offered");
        continue;
    }

    Check(actions.Count == 1, test.Name, "expected one fix");
    var change = (await actions[0].GetOperationsAsync(CancellationToken.None)).OfType<ApplyChangesOperation>().Single();
    var changed = change.ChangedSolution.GetDocument(document.Id)!;
    var actualText = (await changed.GetTextAsync()).ToString();
    var expectedText = Wrap(test, test.Fixed);
    if (test.Rule == "RUG0014")
    {
        actualText = Normalize(actualText);
        expectedText = Normalize(expectedText);
    }
    Check(actualText == expectedText, test.Name, "unexpected rewrite");
    var fixedCompilation = (await changed.Project.GetCompilationAsync())!;
    Check(CompileAndRun(fixedCompilation) == test.Result, test.Name, "behavior changed");
    var remaining = await fixedCompilation.WithAnalyzers(ImmutableArray.Create(analyzer)).GetAnalyzerDiagnosticsAsync();
    Check(remaining.All(finding => finding.Id != test.Rule), test.Name, "the fix left the diagnostic");
}

Console.WriteLine($"The packaged code fixes passed {cases.Length} before-and-after or no-fix cases.");
await TestOracleProbe.Verify(LoadAnalyzer("TestOracleAnalyzer"));

DiagnosticAnalyzer LoadAnalyzer(string name) =>
    (DiagnosticAnalyzer)Activator.CreateInstance(analyzerAssembly.GetExportedTypes().Single(type => type.Name == name))!;

static string Wrap(Case test, string members) => test.Rule switch
{
    "RUG0007" => "public class Probe { public static string Run() => new Probe().Copy()!.ToString()!; " + members + " }",
    "RUG0009" => "using System.Threading.Tasks; public static class Probe { " + members + " }",
    "RUG0014" => Normalize("public static class Probe { " + members + " }"),
    _ => "public static class Probe { public static string Run() => Copy(\"value\"); " + members + " }",
};

static string Normalize(string source) => SyntaxFactory.ParseCompilationUnit(source).NormalizeWhitespace().ToFullString();

static string CompileAndRun(Compilation compilation)
{
    using var image = new MemoryStream();
    var result = compilation.Emit(image);
    if (!result.Success)
    {
        throw new InvalidOperationException(string.Join(Environment.NewLine, result.Diagnostics));
    }

    return (string)Assembly.Load(image.ToArray()).GetType("Probe")!.GetMethod("Run")!.Invoke(null, null)!;
}

static void Check(bool condition, string name, string error)
{
    if (!condition)
    {
        throw new InvalidOperationException($"{name}: {error}");
    }
}

record Case(string Name, string Source, string? Fixed = null, string Result = "value", string Rule = "RUG0001",
    string? AdditionalSource = null, bool ExpectsDiagnostic = true);
