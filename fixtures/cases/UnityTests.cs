internal sealed class UnityTests
{
    [UnityTest]
    public System.Collections.IEnumerator MissingAssertion() { yield return null; }

    [global::UnityEngine.TestTools.UnityTestAttribute]
    public System.Collections.IEnumerator FixedDelay()
    {
        Thread.Sleep(5);
        Assert.That(true);
        yield return null;
    }
}
