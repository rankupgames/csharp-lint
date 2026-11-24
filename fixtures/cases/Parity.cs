#define X
class Parity
{
#if X
    [Fact] void Defined() { Run(); }
#endif
    [Fact] void Verbatim()
    {
        var text = @"hello
#if false
        world";
        Task.Delay(100);
    }
    [Fact] void Raw()
    {
        var text = """
#if false
        """;
        Task.Delay(100);
    }
#if false
    broken " unterminated { if ( (
#else
    [Fact] void Recovered() { Run(); }
#endif
    void Split()
    {
        if (a) {
#if X
            Run();
        } else {
#else
            Other();
        } else {
#endif
            if (b) if (c) Run();
        }
    }
    [Fact] void NewSyntax()
    {
        a?.B = 1;
        Task.Delay(100);
    }
}
