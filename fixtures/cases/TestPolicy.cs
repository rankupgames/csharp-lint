namespace RankUpGamesLLC.Scanner.Tests;

internal sealed class TestPolicy
{
    [Fact]
    public void QualifiedCall() => Browser.Equal(1, 1);

    [Fact]
    public void BareNameCall() => response.EnsureSuccessStatusCode();

    [Fact]
    public void GenericCall() => Browser.Equal<int>(1, 1);

    [Fact]
    public void QualifiedChain() => Services.Browser.Exists();

    [Fact]
    public void HelperCall() => CheckBrowser();

    private void CheckBrowser() => Browser.Equal(1, 1);

    [Fact]
    public void DifferentReceiver() => Other.Equal(1, 1);

    [Fact]
    public void LongerReceiver() => Services.Browser.Equal(1, 1);

    [Fact]
    public void DifferentCase() => Browser.equal(1, 1);

    [Fact]
    public void NameWithoutCall() => Consume(nameof(EnsureSuccessStatusCode));

    // rug-ignore RUG1001: Completion without throwing is the assertion.
    [Fact]
    public void CompletionOnly()
    {
        Thread.Sleep(10);
    }

    [Fact]
    public void NearbyTest() => Run();

    // rug-ignore RUG1001:
    [Fact]
    public void EmptyReason() => Run();

    // rug-ignore RUG1003: This targets a different rule.
    [Fact]
    public void WrongRule() => Run();

    // rug-ignore RUG1001: The blank line below breaks the link.

    [Fact]
    public void DetachedComment() => Run();

    private void Setup() { } // rug-ignore RUG1001: This is a trailing comment.
    [Fact]
    public void TrailingComment() => Run();
}
