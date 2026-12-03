internal static class DecisionCases
{
    internal static Case[] All { get; } =
    [
        Extracted("stable boolean inputs and unique predicate name", """
            static bool ShouldProceed() => true;
            static bool Decide(bool ready, bool paid, bool open)
            {
                if (ready && (paid || open)) { return true; }
                return false;
            }
            public static string Run() =>
                ShouldProceed() && Decide(true, true, false) && Decide(true, false, true) &&
                !Decide(false, true, true) && !Decide(true, false, false) ? "value" : "changed";
            """, "ready && (paid || open)", "ShouldProceed1(ready, paid, open)",
            "static bool ShouldProceed1(bool ready, bool paid, bool open) => ready && (paid || open);"),

        Extracted("local and constant stay scoped to the nested block", """
            static bool Decide(bool check, bool paid, bool open)
            {
                if (check)
                {
                    const bool required = true;
                    var ready = paid && open;
                    if (required && ready && check) { return true; }
                }
                return false;
            }
            public static string Run() => Decide(true, true, true) && !Decide(true, false, true) ? "value" : "changed";
            """, "required && ready && check", "ShouldProceed(required, ready, check)",
            "static bool ShouldProceed(bool required, bool ready, bool check) => required && ready && check;"),

        Extracted("auto property read remains short-circuited", """
            sealed class Plan { public bool Paid { get; } = true; }
            static bool Decide(bool ready, Plan plan, bool open)
            {
                if (ready && plan.Paid && open) { return true; }
                return false;
            }
            public static string Run() => !Decide(false, null!, true) && Decide(true, new Plan(), true) ? "value" : "changed";
            """, "ready && plan.Paid && open", "ShouldProceed(ready, plan, open)",
            "static bool ShouldProceed(bool ready, global::Probe.Plan plan, bool open) => ready && plan.Paid && open;"),

        new Case("body relies on nullable flow from the original decision", """
            sealed class Plan { public bool Paid { get; } = true; public string Label { get; } = "value"; }
            static string Decide(Plan? plan, bool open)
            {
                if (plan != null && plan.Paid && open) { return plan.Label; }
                return "blocked";
            }
            public static string Run() => Decide(new Plan(), true);
            """, Rule: "RUG0014"),

        new Case("computed getter can change state", """
            sealed class Plan { public int Reads; public bool Paid => ++Reads > 0; }
            static bool Decide(bool ready, Plan plan, bool open)
            {
                if (ready && plan.Paid && open) { return true; }
                return false;
            }
            public static string Run()
            {
                var plan = new Plan();
                return !Decide(false, plan, true) && plan.Reads == 0 && Decide(true, plan, true) &&
                    plan.Reads == 1 ? "value" : "changed";
            }
            """, Rule: "RUG0014"),

        new Case("pattern declaration supplies a value to the branch", """
            static string Decide(object input, bool open)
            {
                if (input is string label && label.Length > 0 && open) { return label; }
                return "blocked";
            }
            public static string Run() => Decide("value", true);
            """, Rule: "RUG0014"),

        new Case("condition contains a captured parameter", """
            static bool Decide(bool ready, bool paid, bool open)
            {
                System.Action change = () => ready = false;
                change();
                if (ready && paid && open) { return true; }
                return false;
            }
            public static string Run() => !Decide(true, true, true) ? "value" : "changed";
            """, Rule: "RUG0014"),

        new Case("caller captures a lambda containing the condition", """
            public static string Run() => Record(() => {
                var ready = true;
                var paid = true;
                var open = true;
                if (ready && paid && open) { return true; }
                return false;
            });
            static string Record(System.Func<bool> action,
                [System.Runtime.CompilerServices.CallerArgumentExpression("action")] string text = "") =>
                text.Contains("if (ready && paid && open)") ? "value" : "changed";
            """, Rule: "RUG0014"),
    ];

    private static Case Extracted(string name, string source, string condition, string replacement, string predicate) =>
        new(name, source, source.Replace($"if ({condition})", $"{predicate}\nif ({replacement})"), Rule: "RUG0014");
}
