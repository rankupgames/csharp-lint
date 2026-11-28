public union Pet(Cat, Dog)
{
    [Fact] void Missing() => Thread.Sleep(1);
}

class Container
{
    public union Result(Success, Failure)
    {
        [Fact] void Missing() => Thread.Sleep(1);
    }
}
