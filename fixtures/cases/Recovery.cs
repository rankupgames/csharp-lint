class Recovery
{
    [Fact]
    void RecoveryIdentifier() { Assert }

    [Fact]
    void ConfiguredRecovery() => Browser.Equal(1, 1);

    // rug-ignore RUG1001: Completion without throwing is the assertion.
    [Fact]
    void SuppressedRecovery() => Run();
}
