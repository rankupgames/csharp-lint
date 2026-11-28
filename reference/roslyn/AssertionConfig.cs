using System.Text.Json;
using System.Text.RegularExpressions;
using Microsoft.CodeAnalysis.CSharp.Syntax;

internal sealed partial class AssertionConfig
{
    private const string FileName = ".rugscan.json";
    private readonly HashSet<string> assertions = new(StringComparer.Ordinal);

    public static AssertionConfig Load(string? path)
    {
        byte[] bytes;
        try
        {
            bytes = File.ReadAllBytes(path ?? FileName);
        }
        catch (FileNotFoundException) when (path == null)
        {
            return new AssertionConfig();
        }
        ReadOnlyMemory<byte> json = bytes;
        if (json.Span.StartsWith("\uFEFF"u8))
            json = json[3..];
        return Parse(JsonDocument.Parse(json));
    }

    public static AssertionConfig Parse(string json) => Parse(JsonDocument.Parse(json));

    private static AssertionConfig Parse(JsonDocument document)
    {
        using (document)
        {
            var config = new AssertionConfig();
            var root = document.RootElement;
            if (root.ValueKind != JsonValueKind.Object)
                throw new InvalidDataException("config must be a JSON object");
            var seen = false;
            foreach (var entry in root.EnumerateObject())
            {
                if (seen || entry.Name != "assertions" || entry.Value.ValueKind != JsonValueKind.Array)
                    throw new InvalidDataException("config accepts one assertions array");
                seen = true;
                foreach (var item in entry.Value.EnumerateArray())
                {
                    if (item.ValueKind != JsonValueKind.String || item.GetString() is not { } name ||
                        !AssertionName().IsMatch(name))
                        throw new InvalidDataException("invalid assertion name");
                    config.assertions.Add(name);
                }
            }
            return config;
        }
    }

    public bool Matches(InvocationExpressionSyntax invocation)
    {
        if (assertions.Count == 0)
            return false;
        var target = invocation.Expression;
        var simple = target as SimpleNameSyntax ?? (target as MemberAccessExpressionSyntax)?.Name;
        if (simple == null)
            return false;
        var name = simple.Identifier.Text.TrimStart('@');
        if (assertions.Contains(name))
            return true;
        return target is MemberAccessExpressionSyntax member && Receiver(member.Expression) is { } receiver &&
            assertions.Contains($"{receiver}.{name}");
    }

    private static string? Receiver(ExpressionSyntax expression) => expression switch
    {
        IdentifierNameSyntax name => name.Identifier.Text.TrimStart('@'),
        ThisExpressionSyntax => "this",
        MemberAccessExpressionSyntax { Name: IdentifierNameSyntax name } member
            when Receiver(member.Expression) is { } parent => $"{parent}.{name.Identifier.Text.TrimStart('@')}",
        _ => null,
    };

    [GeneratedRegex(@"\A[A-Za-z_][A-Za-z_0-9]*(\.[A-Za-z_][A-Za-z_0-9]*)*\z")]
    private static partial Regex AssertionName();
}
