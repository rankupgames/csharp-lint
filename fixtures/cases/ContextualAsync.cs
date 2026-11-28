static class ContextualAsync
{
    static void Condition(bool async)
    {
        if (async)
        {
            Invoke(async: true);
        }
    }

    [Fact]
    static async Task AwaitStillWorks()
    {
        await Task.Delay(1);
        Assert.True(true);
    }

    static void Invoke(bool async) { }
}
