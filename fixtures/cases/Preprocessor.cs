class Preprocessor
{
#if X
    [Fact] void Disabled() { Thread.Sleep(100); if (a) if (b) if (c) Run(); }
#else
    [Fact]
    void Active()
    {
#if X
        Assert(); Thread.Sleep(100);
#elif Y
        Assert(); Task.Delay(100);
#else
        Task.Delay(100);
#endif
    }
#endif
#if X || Y
    [Fact] void DisabledOr() { Run(); }
#elif !X && (Y == false) && (X != true)
    [Fact]
    void ElifActive() { Assert(); Thread.Sleep(100); }
#else
    [Fact] void DisabledElse() { Run(); }
#endif
#if true == false
    [Fact] void DisabledEquality() { Run(); }
#elif (true || X) && !(false || Y)
    [Fact]
    void TrueActive() => Assert();
#endif
#if false
    [Fact] void DisabledFalse() { Run(); }
#elif true != true
    [Fact] void DisabledInequality() { Run(); }
#else
#if !false
    [Fact]
    void NestedActive() { if (a) if (b) if (c) Run(); }
#endif
#endif
#if X
    [Fact] void DisabledLast() { Run(); }
#endif
}
