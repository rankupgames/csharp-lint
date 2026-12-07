internal static class AwaitTaskCases
{
    private const string CompletedTask = "Task.CompletedTask";

    internal static Case[] All { get; } =
    [
        Completed("completed Task and single receiver evaluation", """
            static int reads;
            sealed class Peer { public Task Ready() => Task.CompletedTask; }
            static Peer? GetPeer(Peer? peer) { reads++; return peer; }
            static async Task Observe(Peer? peer) { GetPeer(peer)?.Ready(); }
            public static string Run()
            {
                var absent = Observe(null);
                var present = Observe(new Peer());
                return absent.IsCompletedSuccessfully && present.IsCompletedSuccessfully && reads == 2 ? "value" : "changed";
            }
            """, "GetPeer(peer)?.Ready()", CompletedTask),

        Completed("completed generic Task keeps argument evaluation", """
            static int reads;
            sealed class Peer { public Task<int> Ready() => Task.FromResult(++reads); }
            static async Task Observe(Peer? peer) { peer?.Ready(); }
            public static string Run()
            {
                var absent = Observe(null);
                var present = Observe(new Peer());
                return absent.IsCompletedSuccessfully && present.IsCompletedSuccessfully && reads == 1 ? "value" : "changed";
            }
            """, "peer?.Ready()", CompletedTask),

        Completed("shadowed Task name uses the framework namespace", """
            static class Task
            {
                public static System.Threading.Tasks.Task CompletedTask =>
                    throw new System.InvalidOperationException();
            }
            sealed class Peer
            {
                public System.Threading.Tasks.Task Ready() => System.Threading.Tasks.Task.CompletedTask;
            }
            static async System.Threading.Tasks.Task Observe(Peer? peer)
            {
                peer?.Ready();
            }
            public static string Run() => Observe(null).IsCompletedSuccessfully ? "value" : "changed";
            """, "peer?.Ready()", "System.Threading.Tasks.Task.CompletedTask"),

        new Case("both accepted Task names are shadowed", """
            sealed class Task { }
            sealed class System { }
            sealed class Peer { public FrameworkTask Ready() => FrameworkTask.CompletedTask; }
            static async FrameworkTask Observe(Peer? peer)
            {
                peer?.Ready();
            }
            public static string Run() => Observe(null).IsCompletedSuccessfully ? "value" : "changed";
            """, Rule: "RUG0009", AdditionalSource: "global using FrameworkTask = System.Threading.Tasks.Task;"),

        Completed("completed generic ValueTask", """
            sealed class Peer { public ValueTask<int> Ready() => ValueTask.FromResult(1); }
            static async ValueTask Observe(Peer? peer) { peer?.Ready(); }
            public static string Run()
            {
                var absent = Observe(null);
                var present = Observe(new Peer());
                return absent.IsCompletedSuccessfully && present.IsCompletedSuccessfully ? "value" : "changed";
            }
            """, "peer?.Ready()", "default"),

        Completed("default non-generic ValueTask in a local function", """
            sealed class Peer { public ValueTask Ready() => default; }
            public static string Run()
            {
                static async Task Observe(Peer? peer) { peer?.Ready(); }
                var absent = Observe(null);
                var present = Observe(new Peer());
                return absent.IsCompletedSuccessfully && present.IsCompletedSuccessfully ? "value" : "changed";
            }
            """, "peer?.Ready()", "default"),

        new Case("potentially incomplete Task", """
            static readonly TaskCompletionSource<int> Pending = new();
            sealed class Peer { public Task Ready() => Pending.Task; }
            static async Task Observe(Peer? peer) { peer?.Ready(); }
            public static string Run() =>
                Observe(new Peer()).IsCompletedSuccessfully && !Pending.Task.IsCompleted ? "value" : "changed";
            """, Rule: "RUG0009"),

        new Case("faulted Task", """
            sealed class Peer
            {
                public Task Ready() => Task.FromException(new System.InvalidOperationException());
            }
            static async Task Observe(Peer? peer) { peer?.Ready(); }
            public static string Run() => Observe(new Peer()).IsCompletedSuccessfully ? "value" : "changed";
            """, Rule: "RUG0009"),

        new Case("project-defined ValueTask has a different awaiter", """
            sealed class Peer { public ValueTask Ready() => default; }
            static async Task Observe(Peer? peer) { peer?.Ready(); }
            public static string Run() => Observe(new Peer()).IsCompletedSuccessfully ? "value" : "changed";
            """, Rule: "RUG0009", AdditionalSource: """
            namespace System.Threading.Tasks;

            public struct ValueTask
            {
                public System.Runtime.CompilerServices.TaskAwaiter GetAwaiter() =>
                    throw new System.InvalidOperationException();
            }
            """, ExpectsDiagnostic: false),

        new Case("virtual dispatch can return a different task", """
            static readonly TaskCompletionSource<int> Pending = new();
            class Peer { public virtual Task Ready() => Task.CompletedTask; }
            sealed class Derived : Peer { public override Task Ready() => Pending.Task; }
            static async Task Observe(Peer? peer) { peer?.Ready(); }
            public static string Run() =>
                Observe(new Derived()).IsCompletedSuccessfully && !Pending.Task.IsCompleted ? "value" : "changed";
            """, Rule: "RUG0009"),

        new Case("await is illegal inside lock", """
            static readonly object Gate = new();
            sealed class Peer { public Task Ready() => Task.CompletedTask; }
            static async Task Observe(Peer? peer) { lock (Gate) { peer?.Ready(); } }
            public static string Run() => Observe(new Peer()).IsCompletedSuccessfully ? "value" : "changed";
            """, Rule: "RUG0009"),

        new Case("sync local function inside async method", """
            sealed class Peer { public Task Ready() => Task.CompletedTask; }
            static async Task Observe(Peer? peer)
            {
                void Local() { peer?.Ready(); }
                Local();
            }
            public static string Run() => Observe(new Peer()).IsCompletedSuccessfully ? "value" : "changed";
            """, Rule: "RUG0009"),

        new Case("caller captures a lambda containing the async local function", """
            sealed class Peer { public Task Ready() => Task.CompletedTask; }
            public static string Run() => Record(() => {
                static async Task Observe(Peer? peer) { peer?.Ready(); }
                return Observe(null);
            });
            static string Record(System.Func<Task> action,
                [System.Runtime.CompilerServices.CallerArgumentExpression("action")] string text = "") =>
                text.Contains("peer?.Ready();") ? "value" : "changed";
            """, Rule: "RUG0009"),
    ];

    private static Case Completed(string name, string source, string call, string fallback) =>
        new(name, source, source.Replace(call, $"await ({call} ?? {fallback})"), Rule: "RUG0009");
}
