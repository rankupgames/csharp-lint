MapGet("/", (string groupName, string nestedName) =>
{
    return $"{groupName}:{nestedName}";
});

public union NativeResult(int, string);

class UnionLambdaTests
{
    [Fact] void MissingAfterLambda() => Thread.Sleep(1);
}
