class Crlf
{
    [Fact]
    void Missing() { Thread.Sleep(100); }
    void Ordinary() { if (a) if (b) if (c) Run(); }
}
