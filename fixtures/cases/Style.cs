using System;
using System.Collections.Generic;
using System.Threading.Tasks;

class Style
{
    Style(bool enabled)
    {
        if (enabled) { Use(1, 2); }
    }

    bool Value
    {
        get
        {
            if (Ready()) { return Ready(); }
            return false;
        }
        set
        {
            if (value) { Use(1, 2); }
        }
    }

    void FinalIf()
    {
        if (Ready()) { Use(1, 2); }
        void Local()
        {
            if (Ready()) { Use(1, 2); }
        }
    }

    async Task Async()
    {
        if (Ready()) { await Task.Yield(); }
    }

    IEnumerable<int> Items()
    {
        if (Ready()) { yield return 1; }
    }

    Action Handler = () =>
    {
        if (Ready()) { Use(1, 2); }
    };

    void GuardExclusions()
    {
        if (Ready()) { Use(1, 2); }
        if (Ready()) { } else { Use(1, 2); }
        while (Ready())
        {
            if (Ready()) { Use(1, 2); }
        }
        if (Ready()) { int local = 1; Use(local, 2); }
        if (Ready()) { int local = 2; Use(local, 1); }
    }

    bool AlreadyGuarded()
    {
        if (Ready()) { return true; }
        return false;
    }

    bool ReturnValue()
    {
        if (Ready()) { return Ready(); }
        return Ready();
    }

    static void Use(
        int first,
        params int[] rest) { }

    static bool Ready() => true;

    void WrappedLists()
    {
        Use(
            1,
            2);
        Use(1,
            2);
        Use(1, 2
        );
        Use(
            1);
        Use(
            1, // Records the first input.
            2);
        Use(
#if true
            1,
#endif
            2);
        Use(
            1 +
            2,
            3);
        IntentionallyLongMethodNameThatLeavesRoomForItsFirstArgumentAndRequiresWrappingItsSecondArgument(
            firstArgumentWithAName,
            secondArgumentWithAName);
    }

    object? MaybeThis()
    {
        if (Ready()) { return this; }
        return null;
    }

    void RepeatedLambdaParameter()
    {
        Func<int, int> first = value => value + 1;
        if (Ready())
        {
            Func<int, int> second = value => value + 2;
            Use(first(1), second(2));
        }
    }

    void RepeatedLoopVariable(int[] values)
    {
        foreach (var value in values) { Use(value); }
        if (Ready())
        {
            foreach (var value in values) { Use(value); }
        }
    }

    void RepeatedPatternVariable(object? input)
    {
        if (Ready()) { if (input is { } value) { Use(value.GetHashCode()); } }
        if (Ready()) { if (input is { } value) { Use(value.GetHashCode()); } }
    }
}
