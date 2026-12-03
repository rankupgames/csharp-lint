"""Build the analyzer package and verify an opt-in MSBuild consumer."""

from pathlib import Path
import re
import subprocess
import tempfile
import zipfile

import gardening_check

ROOT = Path(__file__).resolve().parents[1]
PROJECT = ROOT / "analyzers/RugScan.Analyzers.csproj"
SAMPLE = """#nullable enable
class Sample
{
    static string Direct(string value) => (string)(object)value;
    static object KeepObject(string value) => (object)value;
    static int Unbox(int value) => (int)(object)value;
    static string? TryCast(string value) => (object)value as string;
    static string Load(object value) => (string)value;
    static string ThroughLocal(string value)
    {
        object widened = value;
        return (string)widened;
    }
    static string ThroughExplicitLocal(string value)
    {
        var widened = (object)value;
        var restored = (string)widened;
        return restored;
    }
    static string AfterAssignment(string value)
    {
        object widened = value;
        widened = new object();
        return (string)widened;
    }
    static string AfterRefCall(string value)
    {
        object widened = value;
        return TakeSecond(Change(ref widened), (string)widened);
    }
    static string Captured(string value)
    {
        object widened = value;
        return Observe(() => (string)widened);
    }
    static bool Change(ref object value) { value = new object(); return true; }
    static string TakeSecond(bool _, string value) => value;
    static string Observe(System.Func<string> action) => action();

    sealed class Source { }
    sealed class Target { }
    class Parent { }
    sealed class Child : Parent { }
    interface IContract { }
    sealed class Convertible
    {
        public static explicit operator Target(Convertible _) => new Target();
    }

    static Target Unrelated(Source value) => (Target)(object)value;
    static Child Downcast(Parent value) => (Child)(object)value;
    static Target UserDefined(Convertible value) => (Target)(object)value;
    static object DynamicSource(dynamic value) => (Target)(object)value;
    static IContract InterfaceContract(Parent value) => (IContract)(object)value;
}
"""

CONTRACTS = """#nullable enable
using System;
using System.Collections.Generic;
using System.Threading.Tasks;
using Boxed = System.Object;

public sealed class Person { }
public sealed class NamedRouteValues : Dictionary<string, object?> { }
public sealed class GenericMap<TKey, TValue> : Dictionary<TKey, TValue> where TKey : notnull { }
internal sealed class JsonExtensionDataAttribute : Attribute { }
internal sealed class ParameterAttribute : Attribute
{
    public bool CaptureUnmatchedValues { get; set; }
}

public delegate dynamic DynamicCallback(
    dynamic callbackInput);
internal delegate IReadOnlyDictionary<string, object?> WeakMapCallback();
public delegate void MapConsumer(
    IDictionary<string, object?> callbackFields);
public delegate Person TypedCallback(Person value);
file delegate dynamic FileCallback(dynamic value);
[System.Runtime.InteropServices.UnmanagedFunctionPointer(System.Runtime.InteropServices.CallingConvention.Cdecl)]
public delegate dynamic NativeCallback(dynamic value);

public interface IDefaultContract
{
    object DefaultPerson() => new Person();
}

public readonly struct ManagedOperators
{
    public static ManagedOperators operator +(ManagedOperators item, Dictionary<string, object?> operatorData) => item;
    public static ManagedOperators operator +(ManagedOperators item, List<dynamic> operatorPayload) => item;
    public static ManagedOperators operator +(ManagedOperators item, NamedRouteValues namedData) => item;
    public static explicit operator Dictionary<string, object?>(ManagedOperators source) => new();
}

public interface IRuntimeOperators<T> where T : IRuntimeOperators<T>
{
    static abstract T operator +(T item, Dictionary<string, object?> interfaceData);
}

public readonly struct RuntimeOperators : IRuntimeOperators<RuntimeOperators>
{
    public static RuntimeOperators operator +(RuntimeOperators item, Dictionary<string, object?> inheritedData) => item;
}

public sealed class Contracts : RuntimeBase, IRuntime
{
    public dynamic DynamicValue { get; set; } = new Person();
    internal List<dynamic[]> NestedDynamic() => new();
    public void TakesDynamic(dynamic parameter) { }
    public object OneType(bool first)
    {
        if (first) return new Person();
        return new Person();
    }
    public object DifferentTypes(bool first)
    {
        if (first) return new Person();
        return 1;
    }
    public object? PossiblyNull(bool first)
    {
        if (first) return null;
        return new Person();
    }
    public object NestedReturn()
    {
        Func<object> nested = () => "ignored";
        nested();
        return new Person();
    }
    public override object FrameworkReturn() => new Person();
    public Boxed AliasedReturn() => new Person();
    public dynamic LegacyLookup() => new Person();
    [System.Runtime.InteropServices.DllImport("fixture")]
    public static extern void NativeCall(dynamic value);
    public Dictionary<string, object?> WeakDomainMap { get; } = new();
    public NamedRouteValues RouteValues { get; } = new();
    public GenericMap<string, object?> GenericWeakMap { get; } = new();
    [System.Text.Json.Serialization.JsonExtensionData]
    public IDictionary<string, object?> SerializationExtensions { get; set; } = new Dictionary<string, object?>();
    [JsonExtensionData]
    public IDictionary<string, object?> LookalikeMap { get; set; } = new Dictionary<string, object?>();
    [Microsoft.AspNetCore.Components.Parameter(CaptureUnmatchedValues = true)]
    public IReadOnlyDictionary<string, object> UnmatchedAttributes { get; set; } = new Dictionary<string, object>();
    [Microsoft.AspNetCore.Components.Parameter(CaptureUnmatchedValues = false)]
    public IReadOnlyDictionary<string, object> OrdinaryComponentMap { get; set; } = new Dictionary<string, object>();
    [Parameter(CaptureUnmatchedValues = true)]
    public IReadOnlyDictionary<string, object> LookalikeParameterMap { get; set; } = new Dictionary<string, object>();
    public Task<IReadOnlyDictionary<string, object>> NestedDomainMap() => throw new NotImplementedException();
    public Dictionary<string, Person> TypedDomainMap { get; } = new();
    private Dictionary<string, object> PrivateMap() => new();
    private delegate dynamic HiddenCallback(dynamic value);
    private sealed class Hidden
    {
        public dynamic HiddenValue { get; set; } = 1;
    }
}
"""

REQUEST_PARAMETERS = """#nullable enable
using System.Collections.Generic;
using System.Runtime.InteropServices;
using System.Threading;

public record Request(string Name, string Email, string Role, bool Enabled);

internal interface IFrameworkContract
{
    void Existing(string a, string b, string c, bool flag);
}

public class RequestMethods : IFrameworkContract
{
    public RequestMethods(string a, string b, string c, bool flag) { }
    public static void CreateUser(string name, string email, string role, bool enabled) { } // Expect RUG0011
    public static void ArchiveWithMap(string name, int? priority, object value, // Expect RUG0011
                                      IDictionary<string, object> data, CancellationToken cancellationToken) { }
    public static void WithOptions(Request options, string name, string value, bool active) { }
    public static void Split(string first, string second, Request options, string third, bool active) { }
    public static void SplitWithNamedMap(string first, string second, NamedRouteValues values, string third, bool active) { }
    public static void WithRef(string first, string second, ref string third, bool active) { }
    public static void WithParams(string first, string second, bool active, params object[] values) { }
    internal static void Internal(string name, string email, string role, bool enabled) { }
    public void Existing(string a, string b, string c, bool flag) { }
    [DllImport("fixture")]
    public static extern void Native(int a, int b, int c, int d);
    [UnmanagedCallersOnly]
    public static void Exported(int a, int b, int c, int d) { }
}

internal class InternalRequestType
{
    public static void Hidden(string a, string b, string c, bool flag) { }
}
"""

STRICT_REQUEST_PARAMETERS = """public static class StrictRequests
{
    public static void Send(string a, string b, bool flag) { } // Expect RUG0011
    public static void Short(string a, bool flag) { }
}
"""

BOUNDARY = """using System.Collections.Generic;
public interface IRuntime { dynamic LegacyLookup(); }
public abstract class RuntimeBase { public abstract object FrameworkReturn(); }
public sealed class SerializerBoundary
{
    public dynamic ReadValue() => null!;
    public object ReadObject() => new Person();
    public Dictionary<string, object> ReadAttributes() => new();
}
"""

TASK_CALLS = """using System;
using System.Threading.Tasks;

static class TaskCalls
{
    static Task Ready() => Task.CompletedTask;
    static Task<int> Number() => Task.FromResult(1);
    static ValueTask<int> Value() => new(1);
    static async Task Async() { await Task.Yield(); }
    static void Observe(Task task) => task.GetAwaiter().GetResult();

    static void Synchronous()
    {
        Ready(); // Expect RUG0009
        Number(); // Expect RUG0009
        Value(); // Expect RUG0009
        Async(); // CS4014
        Observe(Ready());
        _ = Ready();
    }

    static async Task Asynchronous()
    {
        Ready(); // CS4014
        await Async();
        void Local() { Ready(); } // Expect RUG0009
        Action callback = () => { Ready(); }; // Expect RUG0009
        Local();
        callback();
    }

    static Task PassThrough() => Ready();

    sealed class Peer
    {
        public Peer? Next { get; }
        public Task Ready() => Task.CompletedTask;
        public ValueTask Value() => ValueTask.CompletedTask;
        public async Task Pending() { await Task.Yield(); }
    }

    static void Conditional(Peer? peer)
    {
        peer?.Ready(); // Expect RUG0009
        peer?.Pending(); // Expect RUG0009
        peer?.Next?.Value(); // Expect RUG0009
        _ = peer?.Ready();
        peer?.Ready().GetAwaiter().GetResult();
    }

    static async Task ConditionalAsync(Peer? peer)
    {
        peer?.Pending(); // Expect RUG0009
        await (peer?.Ready() ?? Task.CompletedTask);
    }

    static Task? ReturnedConditional(Peer? peer) => peer?.Ready();
}
"""

CATCHES = """using System;
using System.Threading.Tasks;

static class Catches
{
    static void Work() { }
    static void Observe(Exception error) => Console.Error.WriteLine(error);

    static bool Broad()
    {
        try { Work(); return false; }
        catch (Exception) { return true; } // Expect RUG0008
    }

    static bool Bare()
    {
        try { Work(); return false; }
        catch { return !false; } // Expect RUG0008
    }

    static bool AlwaysFiltered()
    {
        try { Work(); return false; }
        catch (Exception) when (true) { return true; } // Expect RUG0008
    }

    static bool Filtered()
    {
        try { Work(); return false; }
        catch (Exception error) when (error is ArgumentException) { return true; }
    }

    static bool NeverFiltered()
    {
        try { Work(); return false; }
        catch (Exception) when (false) { return true; }
    }

    static bool Narrow()
    {
        try { Work(); return false; }
        catch (ArgumentException) { return true; }
    }

    static bool Failure()
    {
        try { Work(); return true; }
        catch (Exception) { return false; }
    }

    static bool Logged()
    {
        try { Work(); return false; }
        catch (Exception error) { Observe(error); return true; }
    }

    static bool Rethrow()
    {
        try { Work(); return false; }
        catch { throw; }
    }

    static int InvalidCount(string input)
    {
        try { return int.Parse(input); }
        catch (Exception) { return default; } // Expect RUG0010
    }

    static int StoredCount(string input)
    {
        try { var count = int.Parse(input); return count; }
        catch (Exception) { return default; } // Expect RUG0010
    }

    static int IndependentResult(string input)
    {
        var status = 7;
        try { var count = int.Parse(input); return status; }
        catch (Exception) { return default; }
    }

    static System.IO.MemoryStream Open() => new();

    static System.IO.MemoryStream? ResultWithDisposal()
    {
        try { using var stream = Open(); return stream; }
        catch (Exception) { return null; }
    }

    static string Read() => throw new InvalidOperationException();

    static string? Missing()
    {
        try { return Read(); }
        catch { return null; } // Expect RUG0010
    }

    static int TryCount(string input)
    {
        try { return int.Parse(input); }
        catch (Exception) { return default; }
    }

    static int NarrowCount(string input)
    {
        try { return int.Parse(input); }
        catch (FormatException) { return default; }
    }

    static int Observed(string input)
    {
        try { return int.Parse(input); }
        catch (Exception error) { Observe(error); return default; }
    }

    static Task<string[]> ReadAsync() => throw new InvalidOperationException();

    static async Task<string[]?> MissingAsync()
    {
        try { return await ReadAsync().ConfigureAwait(false); }
        catch (Exception) { return null; } // Expect RUG0010
    }

    static async Task<string[]?> AlwaysFilteredAsync()
    {
        const bool Always = true;
        try { return await ReadAsync(); }
        catch (Exception) when (Always) { return null; } // Expect RUG0010
    }

    static async Task<string[]> EmptyArrayFactory()
    {
        try { return await ReadAsync(); }
        catch { return Array.Empty<string>(); } // Expect RUG0010
    }

    static async Task<string[]> StoredAwaitedResult()
    {
        try { var result = await ReadAsync().ConfigureAwait(false); return result; }
        catch { return []; } // Expect RUG0010
    }

    static string[] ReadArray() => throw new InvalidOperationException();

    static string[] EmptyArrayAllocation()
    {
        try { return ReadArray(); }
        catch (Exception) { return new string[0]; } // Expect RUG0010
    }

    static string[] EmptyCollectionExpression()
    {
        try { return ReadArray(); }
        catch (Exception) { return []; } // Expect RUG0010
    }

    static string[] PreservedFailure()
    {
        try { return ReadArray(); }
        catch (Exception) { return ["read failed"]; }
    }

    static string[] Empty() => ["fallback"];

    static string[] NamedFallback()
    {
        try { return ReadArray(); }
        catch (Exception) { return Empty(); }
    }
}
"""

NULL_FORGIVING = """#nullable enable
using System;
using System.Diagnostics.CodeAnalysis;
using System.Text;

static class NullForgiving
{
    static int Unchecked(string? value) => value!.Length; // Expect RUG0006
    static string? Lookup() => null;
    static int Result() => Lookup()!.Length; // Expect RUG0006
    static int ValueDefault() => default!;
    static T StructDefault<T>() where T : struct => (default)!;
    static int? NullableDefault() => default!; // Expect RUG0006
    static string ReferenceDefault() => default!; // Expect RUG0006

    static int Guarded(string? value)
    {
        if (value is null)
            return 0;
        return value!.Length;
    }

    static bool Found([NotNullWhen(true)] string? value) => value is not null;
    static int Validated(string? value) => Found(value) ? value!.Length : 0;
    static int NonNullable(string value) => value!.Length;
    static bool LogicalNot(bool value) => !value;

    static Type? ArrayElement(Type type)
    {
        if (type.IsArray)
        {
            return type.GetElementType()!;
        }
        return null;
    }

    static string DescribeArrayElement(Type type)
    {
        if (type.IsArray)
        {
            return $"{DescribeArrayElement(type.GetElementType()!)}[]";
        }
        return type.Name;
    }

    static string DescribeChangedType(Type type, Type next)
    {
        if (type.IsArray)
        {
            return $"{type = next}{DescribeArrayElement(type.GetElementType()!)}"; // Expect RUG0006
        }
        return type.Name;
    }

    static Type UnwrapArray(Type type, StringBuilder suffix)
    {
        var element = type;
        while (element.IsArray)
        {
            element = element.GetElementType()!;
        }
        while (type.IsArray)
        {
            suffix.Append(type.GetArrayRank());
            type = type.GetElementType()!;
        }
        return element;
    }

    static Type? ChangedType(Type type, Type next)
    {
        if (type.IsArray)
        {
            type = next;
            return type.GetElementType()!; // Expect RUG0006
        }
        return null;
    }

    static Type? ChangedThroughReference(Type type)
    {
        ref var alias = ref type;
        if (type.IsArray)
        {
            alias = typeof(int);
            return type.GetElementType()!; // Expect RUG0006
        }
        return null;
    }

    static Type? ChangedByCapture(Type type)
    {
        void Change() => type = typeof(int);
        if (type.IsArray)
        {
            Change();
            return type.GetElementType()!; // Expect RUG0006
        }
        return null;
    }

    static Type? OtherBranch(Type type)
    {
        if (type.IsArray) { return null; }
        else { return type.GetElementType()!; } // Expect RUG0006
    }

    static Type? OtherReceiver(Type type, Type other)
    {
        if (type.IsArray) { return other.GetElementType()!; } // Expect RUG0006
        return null;
    }

    static void JumpInsideGuard(Type type, bool repeat)
    {
        if (type.IsArray)
        {
        again: _ = 0;
            _ = type.GetElementType()!; // Expect RUG0006
            type = typeof(int);
            if (repeat) { repeat = false; goto again; }
        }
    }

#nullable disable
    static int Oblivious(string value) => value!.Length;
}
"""

PRAGMAS = """#pragma warning disable RUG0007
#pragma warning restore RUG0007

#pragma warning disable RUG0008, RUG1009, CS0168
#pragma warning restore RUG0008, RUG1009, CS0168

#pragma warning disable RUG0009 //
#pragma warning restore RUG0009

#pragma warning disable RUG0007 // The serializer requires reflection for this contract.
#pragma warning restore RUG0007

// The profile test runs before the plugin's task scheduler starts.
#pragma warning disable RUG0009
#pragma warning restore RUG0009

/* The bridge still receives dynamic payloads from the host. */
#pragma warning disable RUG0003
#pragma warning restore RUG0003

// General notes about this fixture.

#pragma warning disable RUG0005
#pragma warning restore RUG0005

#if false
#pragma warning disable RUG0006
#endif

#pragma warning disable CA1000, CS0618
#pragma warning restore CA1000, CS0618

#pragma warning disable RUG0014, RUG0013, RUG0099
#pragma warning restore RUG0014, RUG0013, RUG0099

internal static class PragmaCases { }
"""

SUPPRESSIONS = """using System;
using System.Diagnostics.CodeAnalysis;
using Waiver = System.Diagnostics.CodeAnalysis.SuppressMessageAttribute;

[assembly: SuppressMessage("Reliability", "RUG0008", Scope = "type", Target = "~T:Suppressions")] // Expect RUG0012

static class Suppressions
{
    [Waiver(checkId: "RUG0006: Guard a possibly null value", category: "Reliability", Justification = " ")] // Expect RUG0012
    static void EmptyReason() { }

    [UnconditionalSuppressMessage("Reliability", "RUG0009")] // Expect RUG0012
    static void MissingReason() { }

    [SuppressMessage("Testing", "RUG1009")] // Expect RUG0012
    static void MissingTestingReason() { }

    [SuppressMessage("Reliability", "RUG0006", Justification = "The serializer initializes this field.")]
    static void Boundary() { }

    [SuppressMessage("Design", "CA1000")]
    static void UnrelatedRule() { }

    [SuppressMessage("Style", "RUG0013")]
    [SuppressMessage("Style", "RUG0099")]
    static void RuleOutsidePackage() { }

    [LocalAttribute("Reliability", "RUG0006")]
    static void DifferentAttribute() { }

    sealed class LocalAttribute(string category, string id) : Attribute
    {
        public string Category { get; } = category;
        public string Id { get; } = id;
    }
}
"""

REFLECTION = """#nullable enable
using System;
using System.Reflection;

class ReflectionSubject
{
    public string Label { get; } = "";
    public static string TypeLabel { get; } = "";
    public string Format() => Label;
    public string Overloaded() => Label;
    public string Overloaded(string value) => value;
    public string Optional(string value = "") => value;
}

sealed class HiddenProperty : ReflectionSubject
{
    public new int Label { get; }
}

static class ReflectionCalls
{
    static object? Read(ReflectionSubject subject) =>
        typeof(ReflectionSubject).GetProperty(nameof(ReflectionSubject.Label))!.GetValue(subject); // Expect RUG0007
    static object? ReadUnknown(ReflectionSubject subject, string property) =>
        typeof(ReflectionSubject).GetProperty(property)?.GetValue(subject);
    static object? ReadUntyped(object subject) =>
        typeof(ReflectionSubject).GetProperty("Label")!.GetValue(subject);
    static PropertyInfo? Discover() => typeof(ReflectionSubject).GetProperty("Label");
    static object? ReadExternal(string subject) =>
        typeof(string).GetProperty("Length")!.GetValue(subject);
    static object? ReadStatic() =>
        typeof(ReflectionSubject).GetProperty("TypeLabel")!.GetValue(null);
    static object? ReadHidden(HiddenProperty subject) =>
        typeof(HiddenProperty).GetProperty("Label")!.GetValue(subject);
    static object? Call(ReflectionSubject subject) =>
        typeof(ReflectionSubject).GetMethod(nameof(ReflectionSubject.Format))!.Invoke(subject, null); // Expect RUG0007
    static object? CallNamed(ReflectionSubject subject) =>
        typeof(ReflectionSubject).GetMethod("Format")!.Invoke(parameters: new object[0] { }, obj: subject); // Expect RUG0007
    static object? CallOverloaded(ReflectionSubject subject) =>
        typeof(ReflectionSubject).GetMethod("Overloaded")!.Invoke(subject, null);
    static object? CallOptional(ReflectionSubject subject) =>
        typeof(ReflectionSubject).GetMethod("Optional")!.Invoke(subject, null);
    static MethodInfo? DiscoverMethod() => typeof(ReflectionSubject).GetMethod("Format");
    static object? InvokeOwnedDelegate(ReflectionSubject subject) =>
        new Func<string>(subject.Format).DynamicInvoke(); // Expect RUG0007
    static object? InvokeUnknownDelegate(Delegate callback) => callback.DynamicInvoke();
}
"""

DECISIONS = """static class Decisions
{
    static void Act() { }

    static void Left(bool ready, bool paid, bool open)
    {
        if (ready && paid && open) // Expect RUG0014
            Act();
    }

    static void Right(bool ready, bool paid, bool open)
    {
        if (ready && (paid || open)) // Expect RUG0014
            Act();
    }

    static void Named(bool ready, bool paid, bool open)
    {
        if (CanAct(ready, paid, open))
            Act();
    }

    static bool CanAct(bool ready, bool paid, bool open) => ready && paid && open;

    static void TwoTerms(bool ready, bool paid, bool open)
    {
        if (ready && !(paid || open))
            Act();
    }
}
"""


def dotnet(*args, cwd=ROOT, status=0):
    command = ["dotnet", *map(str, args)]
    print("+", " ".join(command), flush=True)
    result = subprocess.run(command, cwd=cwd, capture_output=True, text=True, encoding="utf-8")
    output = result.stdout + result.stderr
    if result.returncode != status:
        raise SystemExit(output)
    return output


def build_consumer(project, source, *, references=""):
    project.write_text(
        '<Project Sdk="Microsoft.NET.Sdk"><PropertyGroup><TargetFramework>net10.0</TargetFramework>'
        '<Nullable>enable</Nullable></PropertyGroup><ItemGroup>'
        '<FrameworkReference Include="Microsoft.AspNetCore.App" />'
        f'{references}</ItemGroup></Project>',
        encoding="utf-8",
    )
    # A local rebuild may keep the preview version. Restore its exact package into this run's cache.
    dotnet("restore", "--source", source, "--packages", source.parent / "consumer-packages",
           "--disable-build-servers", cwd=project.parent)
    return dotnet("build", "--no-restore", "--no-incremental", "--disable-build-servers",
                  "--verbosity", "quiet", cwd=project.parent)


def main():
    with tempfile.TemporaryDirectory(prefix="rug-analyzer-") as temporary:
        work = Path(temporary)
        packages = work / "packages"
        packages.mkdir()
        dotnet("restore", PROJECT, "--locked-mode", "--disable-build-servers")
        dotnet("pack", PROJECT, "-c", "Release", "--no-restore",
               "--disable-build-servers", "-o", packages)
        package, = packages.glob("RugScan.Analyzers.*.nupkg")
        version = package.name.removeprefix("RugScan.Analyzers.").removesuffix(".nupkg")
        with zipfile.ZipFile(package) as bundle:
            assemblies = {
                "analyzers/dotnet/cs/RugScan.Analyzers.dll",
                "analyzers/dotnet/cs/RugScan.CodeFixes.dll",
            }
            assert {name for name in bundle.namelist() if name.endswith(".dll")} == assemblies
            for assembly in assemblies:
                bundle.extract(assembly, work)
        consumer = work / "consumer"
        consumer.mkdir()
        (consumer / "global.json").write_bytes((ROOT / "global.json").read_bytes())
        (consumer / "Sample.cs").write_text(SAMPLE, encoding="utf-8")
        (consumer / "Ignored.g.cs").write_text(SAMPLE.replace("class Sample", "class Generated"), encoding="utf-8")
        (consumer / "Contracts.cs").write_text(CONTRACTS, encoding="utf-8")
        (consumer / "RequestParameters.cs").write_text(REQUEST_PARAMETERS, encoding="utf-8")
        (consumer / "StrictRequestParameters.cs").write_text(STRICT_REQUEST_PARAMETERS, encoding="utf-8")
        (consumer / "RuntimeBoundary.cs").write_text(BOUNDARY, encoding="utf-8")
        (consumer / "TaskCalls.cs").write_text(TASK_CALLS, encoding="utf-8")
        (consumer / "Catches.cs").write_text(CATCHES, encoding="utf-8")
        (consumer / "NullForgiving.cs").write_text(NULL_FORGIVING, encoding="utf-8")
        (consumer / "GlobalSuppressions.cs").write_text(SUPPRESSIONS, encoding="utf-8")
        (consumer / "PragmaCases.cs").write_text(PRAGMAS, encoding="utf-8")
        (consumer / "PragmaIgnored.g.cs").write_text(PRAGMAS.splitlines()[0] + "\n", encoding="utf-8")
        (consumer / "ReflectionCalls.cs").write_text(REFLECTION, encoding="utf-8")
        (consumer / "Decisions.cs").write_text(DECISIONS, encoding="utf-8")
        consumer_project = consumer / "Consumer.csproj"
        opt_out = build_consumer(consumer_project, packages)
        assert not re.search(r"\bRUG00(?:0[1-9]|1[0124])\b", opt_out), opt_out
        opt_in = build_consumer(
            consumer_project, packages,
            references=f'<PackageReference Include="RugScan.Analyzers" Version="[{version}]" PrivateAssets="all" />',
        )
        positions = set(re.findall(r"([^/\\]+\.cs)\((\d+),(\d+)\): warning RUG0001\b", opt_in))
        assert positions == {("Sample.cs", "4", "43"), ("Sample.cs", "12", "16"), ("Sample.cs", "17", "24")}, opt_in
        assert not re.search(r"\bRUG00(?:0[2-9]|1[0124])\b", opt_in), opt_in
        assert not re.search(r"\b(?:AD0001|CS803[2-4]|CS9057)\b", opt_in), opt_in
        downstream = work / "downstream"
        downstream.mkdir()
        (downstream / "global.json").write_bytes((ROOT / "global.json").read_bytes())
        (downstream / "DownstreamOnly.cs").write_text(
            'static class DownstreamOnly { internal static string Copy(string value) => (string)(object)value; }\n',
            encoding="utf-8",
        )
        downstream_output = build_consumer(
            downstream / "Downstream.csproj", packages,
            references='<ProjectReference Include="../consumer/Consumer.csproj" />',
        )
        assert not re.search(r"DownstreamOnly\.cs\(\d+,\d+\): warning RUG0001\b", downstream_output), downstream_output
        assert not re.search(r"\b(?:AD0001|CS803[2-4]|CS9057)\b", downstream_output), downstream_output
        (consumer / ".editorconfig").write_text(
            "root = true\n[*.cs]\ndotnet_diagnostic.RUG0001.severity = none\n"
            "dotnet_diagnostic.RUG0002.severity = warning\n"
            "dotnet_diagnostic.RUG0003.severity = warning\n"
            "dotnet_diagnostic.RUG0004.severity = warning\n"
            "dotnet_diagnostic.RUG0005.severity = warning\n"
            "dotnet_diagnostic.RUG0006.severity = warning\n"
            "dotnet_diagnostic.RUG0007.severity = warning\n"
            "dotnet_diagnostic.RUG0008.severity = warning\n"
            "dotnet_diagnostic.RUG0009.severity = warning\n"
            "dotnet_diagnostic.RUG0010.severity = warning\n"
            "dotnet_diagnostic.RUG0011.severity = warning\n"
            "dotnet_diagnostic.RUG0012.severity = warning\n"
            "dotnet_diagnostic.RUG0014.severity = warning\n"
            "[RequestParameters.cs]\ndotnet_diagnostic.RUG0005.severity = none\n"
            "[StrictRequestParameters.cs]\ndotnet_code_quality.RUG0011.max_weak_parameters = 2\n"
            "[RuntimeBoundary.cs]\ndotnet_diagnostic.RUG0003.severity = none\n"
            "dotnet_diagnostic.RUG0004.severity = none\n"
            "dotnet_diagnostic.RUG0005.severity = none\n"
            "dotnet_diagnostic.RUG0006.severity = none\n",
            encoding="utf-8",
        )
        configured = dotnet("build", "--no-restore", "--no-incremental", "--disable-build-servers",
                            "--verbosity", "quiet", cwd=consumer)
        assert "RUG0001" not in configured, configured
        line, = (index for index, row in enumerate(SAMPLE.splitlines(), 1) if "Unrelated(Source" in row)
        column = SAMPLE.splitlines()[line - 1].index("(Target)(object)") + 1
        positions = set(re.findall(r"([^/\\]+\.cs)\((\d+),(\d+)\): warning RUG0002\b", configured))
        assert positions == {("Sample.cs", str(line), str(column))}, configured
        expected = {
            ("RUG0003", "DynamicCallback"),
            ("RUG0003", "callbackInput"),
            ("RUG0003", "operatorPayload"),
            ("RUG0003", "DynamicValue"),
            ("RUG0003", "NestedDynamic"),
            ("RUG0003", "TakesDynamic"),
            ("RUG0004", "OneType"),
            ("RUG0004", "NestedReturn"),
            ("RUG0004", "DefaultPerson"),
            ("RUG0004", "AliasedReturn"),
            ("RUG0005", "WeakDomainMap"),
            ("RUG0005", "operatorData"),
            ("RUG0005", "explicit operator Dictionary"),
            ("RUG0005", "interfaceData"),
            ("RUG0005", "GenericWeakMap"),
            ("RUG0005", "LookalikeMap"),
            ("RUG0005", "OrdinaryComponentMap"),
            ("RUG0005", "LookalikeParameterMap"),
            ("RUG0005", "NestedDomainMap"),
            ("RUG0005", "WeakMapCallback"),
            ("RUG0005", "callbackFields"),
        }
        positions = {(rule, filename, int(line)) for filename, line, rule in re.findall(
            r"([^/\\]+\.cs)\((\d+),\d+\): warning (RUG000[3-5])\b", configured
        )}
        assert positions == {
            (rule, "Contracts.cs", next(i for i, row in enumerate(CONTRACTS.splitlines(), 1) if marker in row))
            for rule, marker in expected
        }, configured
        requests = {(filename, int(line)) for filename, line in re.findall(
            r"([^/\\]+\.cs)\((\d+),\d+\): warning RUG0011\b", configured
        )}
        assert requests == {
            (filename, i)
            for filename, source in (("RequestParameters.cs", REQUEST_PARAMETERS),
                                     ("StrictRequestParameters.cs", STRICT_REQUEST_PARAMETERS))
            for i, row in enumerate(source.splitlines(), 1) if "Expect RUG0011" in row
        }, configured
        tasks = {int(line) for line in re.findall(r"TaskCalls\.cs\((\d+),\d+\): warning RUG0009\b", configured)}
        compiler = {int(line) for line in re.findall(r"TaskCalls\.cs\((\d+),\d+\): warning CS4014\b", configured)}
        assert tasks == {i for i, row in enumerate(TASK_CALLS.splitlines(), 1) if "Expect RUG0009" in row}, configured
        assert compiler == {i for i, row in enumerate(TASK_CALLS.splitlines(), 1) if "// CS4014" in row}, configured
        catches = {(int(line), rule) for line, rule in re.findall(
            r"Catches\.cs\((\d+),\d+\): warning (RUG0008|RUG0010)\b", configured
        )}
        assert catches == {
            (i, row.rsplit("Expect ", 1)[1]) for i, row in enumerate(CATCHES.splitlines(), 1)
            if "Expect RUG" in row
        }, configured
        null_forgiving = {(int(line), int(column)) for line, column in re.findall(
            r"NullForgiving\.cs\((\d+),(\d+)\): warning RUG0006\b", configured
        )}
        assert null_forgiving == {
            (i, row.index("!") + 1) for i, row in enumerate(NULL_FORGIVING.splitlines(), 1)
            if "Expect RUG0006" in row
        }, configured
        assert not re.search(r"RuntimeBoundary\.cs\(\d+,\d+\): warning RUG0006\b", configured), configured
        reflection = {int(line) for line in re.findall(
            r"ReflectionCalls\.cs\((\d+),\d+\): warning RUG0007\b", configured
        )}
        assert reflection == {
            i for i, row in enumerate(REFLECTION.splitlines(), 1) if "Expect RUG0007" in row
        }, configured
        suppressions = {int(line) for line in re.findall(
            r"GlobalSuppressions\.cs\((\d+),\d+\): warning RUG0012\b", configured
        )}
        assert suppressions == {
            i for i, row in enumerate(SUPPRESSIONS.splitlines(), 1) if "Expect RUG0012" in row
        }, configured
        bare_pragmas = {
            "#pragma warning disable RUG0007": ("RUG0007",),
            "#pragma warning disable RUG0008, RUG1009, CS0168": ("RUG0008", "RUG1009"),
            "#pragma warning disable RUG0009 //": ("RUG0009",),
            "#pragma warning disable RUG0005": ("RUG0005",),
            "#pragma warning disable RUG0014, RUG0013, RUG0099": ("RUG0014",),
        }
        pragma_warnings = {(int(line), int(column)) for line, column in re.findall(
            r"PragmaCases\.cs\((\d+),(\d+)\): warning RUG0012\b", configured
        )}
        assert pragma_warnings == {
            (number, row.index(rule) + 1) for number, row in enumerate(PRAGMAS.splitlines(), 1)
            for rule in bare_pragmas.get(row, ())
        }, configured
        assert not re.search(r"PragmaIgnored\.g\.cs\(\d+,\d+\): warning RUG0012\b", configured), configured
        decisions = {int(line) for line in re.findall(
            r"Decisions\.cs\((\d+),\d+\): warning RUG0014\b", configured
        )}
        assert decisions == {
            i for i, row in enumerate(DECISIONS.splitlines(), 1) if "Expect RUG0014" in row
        }, configured
        assert not re.search(r"\b(?:AD0001|CS803[2-4]|CS9057)\b", configured), configured
        probe = ROOT / "bench/codefix-probe/CodeFixProbe.csproj"
        dotnet("restore", probe, "--locked-mode", "--disable-build-servers")
        print(dotnet("run", "--project", probe, "--no-restore", "--disable-build-servers",
                     "--", work / "analyzers/dotnet/cs").strip())
        verify_root = work / "gardening"
        verify_root.mkdir()
        gardening_check.verify(verify_root, work / "analyzers/dotnet/cs/RugScan.Analyzers.dll",
                               probe.parent / "bin/Debug/net10.0", dotnet)
    print("MSBuild verified the opt-in analyzer package and diagnostic fixtures.")


if __name__ == "__main__":
    main()
