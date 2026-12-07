extern alias Library;

global using System;
using System.Diagnostics.CodeAnalysis;
using Logger = global::System.Console;
using Alternate = Library::Other.Logger;
using @global = System;

#if DISABLED
using Hidden = global::System;
#endif

class QualificationAndAttributes
{
    [SuppressMessage(
        "Testing",
        "RUG1009",
        Justification = "The fixture compares two reads by design.")]
    static global::System.Threading.Tasks.Task Ready() =>
        global /* keep */ ::System.Threading.Tasks.Task.CompletedTask;

    [SuppressMessage("Testing", "RUG1009", Justification = "Already inline.")]
    static @global::String ViaAlias() => "global::System";

    [SuppressMessage(
        "Testing",
        "RUG1009",
        Justification = "This longer reason keeps the full attribute above the column limit when the arguments are joined.")]
    static void WithLongReason() {}

    [SuppressMessage(
        "Testing", // Keep this comment with the category.
        "RUG1009")]
    static void WithComment() {}
}
