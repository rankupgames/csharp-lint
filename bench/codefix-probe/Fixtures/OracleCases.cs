using System;
using System.Collections.Generic;
using System.Threading.Tasks;
using Xunit;
using ResultSource = EqualityTests.FirstSource;
using ResultType = System.Int32;

public class EqualityTests
{
    [Theory]
    [InlineData("Alice", "alice@example.test", "reader", true)]
    public void UsesTheoryData(string name, string email, string role, bool enabled) { }

    public static void Configure(string name, string email, string role, bool enabled) { } // Expect RUG0011

    public static string Copy(string value) => (string)(object)value;

    private int sequence;
    private int Read() => ++sequence;
    private Task<int> ReadAsync() => Task.FromResult(Read());
    private int Next => ++sequence;

    [Fact]
    public void UsesCopy()
    {
        var actual = Read();
        var expected = actual;
        Assert.Equal(expected, actual); // Expect RUG1009
    }

    [Fact]
    public void UsesSameLocal()
    {
        var count = ResultSource.Read<ResultType>();
        Assert.Equal(count, count); // Expect RUG1009
    }

    [Fact]
    public async Task UsesAwaitedCopy()
    {
        var actual = await ReadAsync();
        var expected = actual;
        Assert.Equal(expected, actual); // Expect RUG1009
    }

    [Feature]
    public void UsesCopyWithNamedArguments()
    {
        var actual = Next;
        var expected = (actual);
        Assert.Equal(actual: actual, expected: expected); // Expect RUG1009
    }

    [Fact]
    public void UsesKnownResult()
    {
        var actual = Read();
        var expected = 1;
        Assert.Equal(expected, actual);
    }

    [Fact]
    public void ComparesSeparateExecutions()
    {
        var actual = Read();
        var expected = Read();
        Assert.Equal(expected, actual);
        Assert.Equal(Read(), Read());
    }

    [Fact]
    public async Task ComparesSeparateAwaitedExecutions()
    {
        var actual = await ReadAsync();
        var expected = await ReadAsync();
        Assert.Equal(expected, actual);
    }

    [Fact]
    public void CopiesThenChangesValue()
    {
        var actual = Read();
        var expected = actual;
        actual++;
        Assert.Equal(expected, actual);
    }

    [Fact]
    public void UsesCapturedValue()
    {
        var actual = Read();
        var expected = actual;
        Assert.Equal(expected, actual);
        void Change() => actual++;
        Change();
    }

    [Fact]
    public void UsesComparer()
    {
        var actual = Read();
        Assert.Equal(actual, actual, EqualityComparer<int>.Default);
    }

    [Fact]
    public void UsesCustomValue()
    {
        var actual = NewResult();
        Assert.Equal(actual, actual);
    }

    private void UsesSameLocalOutsideTest()
    {
        var actual = Read();
        Assert.Equal(actual, actual);
    }

    private static Result NewResult() => new();
    public static class FirstSource
    {
        public static int Read<T>() => 1;
    }

    public static class SecondSource
    {
        public static int Read<T>() => 2;
    }

    private sealed class Result { }
    private sealed class FeatureAttribute : FactAttribute { }
}
