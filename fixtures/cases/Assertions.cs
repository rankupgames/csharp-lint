class Assertions
{
    [Fact]
    void FactMissing() { Run(); }
    [Theory]
    void TheoryMissing() => Run();
    [Test]
    void TestMissing() { Run(); }
    [TestCase(1)]
    void TestCaseMissing() { Run(); }
    [TestCaseSource("Cases")]
    void SourceMissing() { Run(); }
    [TestMethod]
    void MethodMissing() { Run(); }
    [DataTestMethod]
    void DataMissing() { Run(); }
    [Xunit.Fact]
    void QualifiedMissing() { Run(); }
    [FactAttribute]
    void SuffixMissing() { Run(); }
    [global::Xunit.Fact]
    void AliasMissing() { Run(); }
    [Xunit.@FactAttribute]
    void EscapedMissing() { Run(); }
    [Fact<int>]
    void GenericMissing() { Run(); }
    [Fact, ExpectedException(typeof(Exception))]
    void Expected() { Run(); }
    [Fact, global::N.@ExpectedExceptionAttribute]
    void QualifiedExpected() => Run();
    [Fact, ExpectedException<int>]
    void GenericExpected() { Run(); }
    [Fact]
    void NoBody();
    [Fact]
    void PrefixAssert() { AssertEqual(); }
    [Fact]
    void SuffixAssert() { CustomAssert(); }
    [Fact]
    void PrefixShould() { ShouldWork(); }
    [Fact]
    void PrefixVerify() { VerifyWork(); }
    [Fact]
    void EscapedAssert() { @Assert(); }
    [Fact]
    void IdentifierOnly() { var ShouldPass = false; }
    [Fact]
    void LocalAssertion() { void Check() { Assert(); } }
    [Fact]
    void ArrowAssertion() => Assert();
    [Fact]
    void TextOnly() { Log("Assert"); /* Should Verify */ }
    [Fact]
    void WrongCase() { assert(); should(); verify(); }
    [Fact]
    void WrongSuffix() { CustomAsserts(); }
    [Facts]
    void WrongAttribute() { Run(); }
    [fact]
    void WrongAttributeCase() { Run(); }
    [FactAttributeAttribute]
    void RepeatedSuffix() { Run(); }
    void NotATest() { Run(); }
    void Outer() { [Fact] void LocalTest() { Run(); } }
}

class SubstituteAssertions
{
    [Fact]
    void ReceivedCall() { substitute.Received().Run(); }
    [Fact]
    void AbsentCall() { substitute.DidNotReceive().Run(); }
    [Fact]
    void AnyReceivedCall() { substitute.ReceivedWithAnyArgs().Run(); }
    [Fact]
    void AnyAbsentCall() { substitute.DidNotReceiveWithAnyArgs().Run(); }
    [Fact]
    void ReceivedPrefix() { substitute.ReceivedCount(); }
    [Fact]
    void AbsentPrefix() { substitute.DidNotReceiveCount(); }
    [Fact]
    void AnyReceivedPrefix() { substitute.ReceivedWithAnyArgsCount(); }
    [Fact]
    void AnyAbsentPrefix() { substitute.DidNotReceiveWithAnyArgsCount(); }
}

class HelperAssertions
{
    [Fact]
    void LaterHelper() { Check(); }
    [Fact]
    void ArrowHelper() => Check();
    [Fact]
    void ThisHelper() { this.Check(); }
    [Fact]
    void GenericHelper() { Check<int>(); }
    [Fact]
    void ThisGenericHelper() => this.Check<int>();
    [Fact]
    async Task AwaitHelper() { await CheckAsync(); }
    [Fact]
    void EmptyHelper() { Empty(); }
    [Fact]
    void TwoLevels() { Indirect(); }
    [Fact]
    void OtherTypeHelper() { OtherHelpers.Check(); }
    [Fact]
    void OtherTypeName() { Elsewhere(); }
    [Fact]
    void NestedTypeName() { NestedOnly(); }
    [Fact]
    void HelperReference() { var check = Check; }
    [Fact]
    void ConfigurableHelper() { Browser.Equal(1, 1); }
    [Fact]
    void OverloadedHelper() { Overload(); }
    [Fact]
    void SubstituteHelper() { CheckSubstitute(); }
    void Check() { Assert.Equal(1, 1); }
    void Check<T>() => Assert.Equal(1, 1);
    Task CheckAsync() { Assert.True(true); return Task.CompletedTask; }
    void Empty() { Run(); }
    void Indirect() { Check(); }
    void Overload() { Run(); }
    void Overload(int value) { Assert.True(true); }
    void CheckSubstitute() { substitute.DidNotReceive().Run(); }
    class Nested
    {
        void NestedOnly() { Assert.True(true); }
        [Fact]
        void OuterTypeName() { Check(); }
    }
}

class OtherHelpers
{
    void Check() { Assert.True(true); }
    void Elsewhere() { Assert.True(true); }
}

partial class PartialHelpers
{
    [Fact]
    void SeparateDeclaration() { Check(); }
}
partial class PartialHelpers
{
    void Check() { Assert.True(true); }
}

class DerivedHelpers : OtherHelpers
{
    [Fact]
    void BaseHelper() { Check(); }
    [Fact]
    void ExplicitBaseHelper() { base.Check(); }
}

struct StructHelpers
{
    [Fact]
    void StructHelper() => Check();
    void Check() { Assert.True(true); }
}
record RecordHelpers
{
    [Fact]
    void RecordHelper() => Check();
    void Check() { Assert.True(true); }
}
interface InterfaceHelpers
{
    [Fact]
    void InterfaceHelper() => Check();
    void Check() { Assert.True(true); }
}
