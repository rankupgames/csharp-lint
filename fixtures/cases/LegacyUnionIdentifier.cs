class @union {}
class LegacyUnionUse
{
    [Fact] union Creates() { Thread.Sleep(1); return new union(); }
}
