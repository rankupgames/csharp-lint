using System;

[assembly: CLSCompliant(false)]

class ModernSyntax
{
    [Fact]
    unsafe void NativeSyntax(bool async, Node await, object candidate, int* pointer)
    {
        var value = Compute(candidate, async);
        value = await.Value;
        if (candidate is Node with && with.Value > 0)
        {
            Location(ref value) = with.Value;
            *pointer++ = value;
        }

        switch (candidate)
        {
            case (string Name, string Path)[] entries: Use(entries); break;
        }

        if (candidate is (Node or string) { Value.Length: 0 })
            Use($"");

        outer: while (true)
        {
            if (value == 0) break outer;
            continue outer;
        }

        var parse = static (input, [MaybeNullWhen(false)] out result) => TryParse(input, out result);
        Thread.Sleep(1);
    }

    void Constrained<T>() where T : IDisposable, allows ref struct {}
}

public union NativeUnion<T>(
    T,
    string
)
    where T : class
{
    [Fact] void UsesUnionHelper() => Check();
    void Check() => Assert.True(true);

    [UnityTest] void MissingUnionAssertion() => Thread.Sleep(1);
}
