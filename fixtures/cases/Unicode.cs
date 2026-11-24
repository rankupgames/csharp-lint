class Unicode
{
    string Earlier = "é漢😀";
    [Fact]
    void Missing() { var text = "😀"; Thread.Sleep(100); }
    void Ordinary() { var text = "é😀"; if (a) if (b) if (c) Run(); }
}
