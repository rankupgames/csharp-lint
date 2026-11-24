class Delays
{
    [Fact]
    void Fixed()
    {
        Assert();
        Thread.Sleep(100);
        System.Threading.Thread.Sleep(value);
        global::System.Threading.Thread.Sleep();
        @Thread.@Sleep(100);
        Task.Delay(100);
        System.Threading.Tasks.Task.Delay(1.5);
        Task.Delay(millisecondsDelay: 100);
        Task.Delay(TimeSpan.FromMilliseconds(100));
        Task.Delay(System.TimeSpan.FromSeconds(1.5));
        Task.Delay(TimeSpan.FromCustom(value: 100));
        @Task.@Delay(0x10);
        Task.Delay(100u);
        Task.Delay(1e2);
        Other.Sleep(100);
        Thread.sleep(100);
        Thread.Sleep<int>(100);
        (Thread).Sleep(100);
        Task.Delay();
        Task.Delay(100, token);
        Task.Delay(value);
        Task.Delay(-100);
        Task.Delay((100));
        Task.Delay("100");
        Task.Delay(TimeSpan.FromMilliseconds(value));
        Task.Delay(TimeSpan.FromMilliseconds(-100));
        Task.Delay(TimeSpan.FromMilliseconds(100, 200));
        Task.Delay(TimeSpan.FromMilliseconds<int>(100));
        Task.Delay(TimeSpan.Frommilliseconds(100));
        Task.Delay(Other.FromSeconds(100));
        Task.Delay((TimeSpan).FromSeconds(100));
        Task.Delay(TimeSpan.FromSeconds((100)));
        Task.Delay<int>(100);
        Task.Delay<float>.Delay(100);
        task.Delay(100);
        Task.delay(100);
        Task?.Delay(100);
        Thread?.Sleep(100);
        Action work = () => Thread.Sleep(100);
        void Local() { Task.Delay(100); }
    }
    [Fact]
    void Arrow() => Task.Delay(100);
    [Fact, ExpectedException]
    void Expected() { Thread.Sleep(100); }
    void NotATest() { Thread.Sleep(100); Task.Delay(100); }
}
