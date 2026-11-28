class MissingDelimiters
{
    [Fact]
    void WaitsWithoutSemicolon() { Thread.Sleep(1) }

    void Wrap(bool ready)
    {
        Use((Action)(() => {
            if (ready) { Run(); Other(); }
        ));
    }
}
