# Rules

The project emits 21 diagnostic IDs from two tools.

| Tool | Runs in | IDs |
|---|---|---|
| Native scanner `rug-scan` | Path scans and `--lsp`. No .NET needed. | RUG0013, RUG0015–RUG0018, RUG1001, RUG1003 |
| Roslyn package `RugScan.Analyzers` | The compiler, the IDE, and `rug-scan --project` or `--solution` | RUG0001–RUG0012, RUG0014, RUG1009 |

Each diff shows how to change flagged code. A `-` marks a removal. A `+` marks an addition.

## Native scanner rules

Native rules run at warning severity. Use a [source suppression](usage.md#suppression) for RUG1001 and a [reviewed baseline](usage.md#reviewed-baselines) for other accepted findings.

RUG0017 and RUG0018 are available in builds from this checkout.

| ID | Message |
|---|---|
| [RUG0013](#rug0013) | `if nesting depth N exceeds 2; return early` |
| [RUG0015](#rug0015) | `use a guard clause to reduce nesting` |
| [RUG0016](#rug0016) | `keep this list on one line (120 columns)` |
| [RUG0017](#rug0017) | `use a namespace or type name without global::` |
| [RUG0018](#rug0018) | `keep these attribute arguments on one line (120 columns)` |
| [RUG1001](#rug1001) | `test 'NAME' has no assertion` |
| [RUG1003](#rug1003) | `test 'NAME' waits on a fixed delay; await a condition` |

### RUG0013

An `if` nests more than two levels deep.

```diff
- if (hasWork)
- {
-     if (isReady)
-     {
-         if (canRun)
-         {
-             Run();
-         }
-     }
- }
+ if (!hasWork)
+ {
+     return;
+ }
+
+ if (!isReady)
+ {
+     return;
+ }
+
+ if (!canRun)
+ {
+     return;
+ }
+
+ Run();
```

An `if` with an `else` leaves the depth of its children unchanged. Lambdas, anonymous methods, and local functions start at depth zero.

### RUG0015

A block-bodied `if` at the end of a function can become a guard clause.

```diff
  public Sample(bool enabled)
  {
-     if (enabled)
-     {
-         Use(1, 2);
-     }
+     if (!enabled)
+     {
+         return;
+     }
+
+     Use(1, 2);
  }
```

The rule also checks an `if` before a fallback return. It skips a body that only returns `true`, `false`, `null`, or `default`.

### RUG0016

A wrapped argument or parameter list fits on one line. The finding is at the opening parenthesis.

```diff
- Use(
-     1,
-     2);
+ Use(1, 2);
```

- The joined line must stay within 120 columns. Tabs count as four columns.
- Leave lists multiline when they exceed the limit, have a multiline item, or contain a comment or directive between items.

### RUG0017

A name uses the explicit `global::` qualifier.

```diff
- await (peer?.Ready() ?? global::System.Threading.Tasks.Task.CompletedTask);
+ await (peer?.Ready() ?? System.Threading.Tasks.Task.CompletedTask);
```

Use `Task.CompletedTask` when the framework type is in scope. Use a named using alias to resolve a name collision.

### RUG0018

A wrapped attribute argument list fits on one line.

```diff
- [SuppressMessage(
-     "Testing",
-     "RUG1009",
-     Justification = "The fixture compares two reads by design.")]
+ [SuppressMessage("Testing", "RUG1009", Justification = "The fixture compares two reads by design.")]
```

The full line, including the attribute name and brackets, must fit within 120 columns. Comments, directives, and multiline arguments keep the list wrapped.

### RUG1001

A test has no recognized assertion.

```diff
  [Fact]
  public void CompletesWork()
  {
      Run();
+     Assert.True(Done);
  }
```

Test attributes: `Fact`, `Theory`, `Test`, `TestCase`, `TestCaseSource`, `TestMethod`, `DataTestMethod`, and `UnityTest`.

- Names that start with `Assert`, `Should`, or `Verify`, or end with `Assert`. Matching is case-sensitive.
- `Received`, `DidNotReceive`, `ReceivedWithAnyArgs`, and `DidNotReceiveWithAnyArgs`.
- A [configured assertion call](usage.md#configuration) or a direct call to an asserting helper in the same type declaration.
- `[ExpectedException]`.

For a test that passes when it completes without throwing, add a suppression with a reason directly above the first attribute.

```csharp
// rug-ignore RUG1001: Completion without throwing is the assertion.
[Fact]
public void Completes() => Run();
```

### RUG1003

A test waits on a fixed delay.

```diff
  [Fact]
  public async Task Fixed()
  {
-     await Task.Delay(100);
+     await ready.Task.WaitAsync(timeout);
      Assert.True(Ready);
  }
```

The rule checks `Thread.Sleep(...)` and one-argument `Task.Delay` calls with a numeric literal or `TimeSpan.FromX(literal)` in tests.

## Roslyn package rules

Install the package as the [analyzer README](../analyzers/README.md) describes. Only RUG0001 is on by default. Turn on other rules with `dotnet_diagnostic.ID.severity` in `.editorconfig` or with a [severity profile](../analyzers/README.md#severity-profiles).

| ID | Title | Category | Fix | `recommended` | `strict` |
|---|---|---|---|---|---|
| [RUG0001](#rug0001) | Remove a direct round trip through object | Maintainability | Yes | warning | error |
| [RUG0002](#rug0002) | Avoid forcing an unrelated reference type through object | Maintainability | | error | error |
| [RUG0003](#rug0003) | Use a named type in the owned API | Maintainability | | error | error |
| [RUG0004](#rug0004) | Use the known return type in the owned API | Maintainability | | | |
| [RUG0005](#rug0005) | Use a named contract for the domain map | Maintainability | | warning | error |
| [RUG0006](#rug0006) | Guard a possibly null value | Reliability | | | |
| [RUG0007](#rug0007) | Use typed access to an owned member | Reliability | Yes | warning | error |
| [RUG0008](#rug0008) | Preserve failure in a broad catch | Reliability | | error | error |
| [RUG0009](#rug0009) | Observe the task returned by the call | Reliability | Yes | warning | error |
| [RUG0010](#rug0010) | Preserve failure during recovery | Reliability | | | |
| [RUG0011](#rug0011) | Use a named request type for related parameters | Maintainability | | | |
| [RUG0012](#rug0012) | Explain the suppression | Reliability | | warning | error |
| [RUG0014](#rug0014) | Name the compound decision | Maintainability | Yes | | |
| [RUG1009](#rug1009) | Compare with an independent expected value | Testing | | | |

The `audit` profile sets every rule to suggestion. The `legacy` profile keeps RUG0001 as a warning and disables the others. An empty cell means the profile disables the rule.

The owned API rules (RUG0003, RUG0004, RUG0005) skip generated code, extern declarations, unmanaged delegates, COM imports, overrides, and interface implementations. Code fixes preserve source text captured by `CallerArgumentExpression`.

### RUG0001

A reference cast goes through `object` and back to the same type. On by default.

```diff
- static string Direct(string value) => (string)(object)value;
+ static string Direct(string value) => value;
```

- Also flagged: an immediately preceding local, such as `object widened = value; return (string)widened;`.
- The rule excludes unboxing and locals that can change between the conversion and the cast.
- Code fix: "Remove the casts through object", in a value return or typed initializer.

### RUG0002

A direct cast through `object` forces one reference class into an unrelated class.

```diff
  sealed record Source(string Name);
  sealed record Target(string Name);

  static Target Convert(Source value)
  {
-     return (Target)(object)value;
+     return new Target(value.Name);
  }
```

The rule excludes related reference types, interface casts, and user-defined conversions between the types.

### RUG0003

A public or internal signature uses `dynamic`, including delegates, operators, and conversions.

```diff
- public string DisplayName(dynamic person)
+ public string DisplayName(Person person)
  {
      return person.Name;
  }
```

### RUG0004

A method declares `object` but returns values of one known type.

```diff
- public object CreatePerson(bool useGuest)
+ public Person CreatePerson(bool useGuest)
  {
      if (useGuest)
      {
          return new Person("Guest");
      }

      return new Person("Owner");
  }
```

All return expressions must agree on a class, struct, or enum type.

### RUG0005

A public or internal contract uses a generic string-to-object map.

```diff
- public Dictionary<string, object?> WeakDomainMap { get; } = new();
+ public NamedRouteValues RouteValues { get; } = new();
```

`NamedRouteValues` is a named non-generic type such as `sealed class NamedRouteValues : Dictionary<string, object?> { }`.

The rule allows System.Text.Json `[JsonExtensionData]` and Blazor `[Parameter(CaptureUnmatchedValues = true)]`. Use a per-file `.editorconfig` section for other runtime contracts, such as method proxy argument maps.

### RUG0006

A null-forgiving operator hides a value that flow analysis finds possibly null.

```diff
  static int NameLength(string? value)
  {
-     return value!.Length;
+     return value?.Length ?? 0;
  }
```

- The rule accepts `type.GetElementType()!` after a `type.IsArray` guard when the checked variable stays the same.
- When a caller contract guarantees a value that flow analysis cannot see, use a suppression with a reason.

### RUG0007

Reflection reads or invokes a member of an owned type that typed code can reach.

```diff
- typeof(ReflectionSubject)
-     .GetMethod(nameof(ReflectionSubject.Format))!
-     .Invoke(subject, null)
+ subject.Format()
```

- Also flagged: `new Func<string>(subject.Format).DynamicInvoke()`.
- The rule requires a unique target with zero method parameters. It checks member access and invocation.
- Code fix: rewrites an automatic property read on `this` and a parameterless call on `this` that returns a constant. The fix applies only when compiler warnings and errors stay the same.

```diff
- typeof(Probe)
-     .GetProperty(nameof(Label))!
-     .GetValue(this)
+ (object?)this.Label
```

At a real reflection boundary, record why typed access is unavailable in the suppression reason.

### RUG0008

A bare or `Exception` catch returns `true` as its only action.

```diff
- try
- {
-     Work();
-     return true;
- }
- catch (Exception)
- {
-     return true;
- }
+ Work();
+ return true;
```

- Also flagged: `catch { return !false; }` and a filter that the compiler folds to `true`.
- The rule excludes narrow catches and filters that can reject an exception.

### RUG0009

A bare statement discards a `Task` or `ValueTask`, including a null-conditional call.
The rule recognizes framework tasks, including `ValueTask` from `System.Threading.Tasks.Extensions` on .NET Standard.

```diff
  static void Synchronous()
  {
-     Ready();
+     _ = Ready();
  }
```

- For ordinary calls, the rule checks synchronous methods called from synchronous bodies. It also checks null-conditional calls in async bodies.
- Return, await, or pass the task to its owner. Use `_ =` when discarding it is deliberate.
- Code fix: "Await the completed task". It applies to a null-conditional call at the start of an async body when the method returns a completed core-library task.
- The fix selects a name that resolves to the framework property. It tries `Task.CompletedTask` first, followed by `System.Threading.Tasks.Task.CompletedTask`.

```diff
  using System.Threading.Tasks;

  static async Task ConditionalAsync(Peer? peer)
  {
-     peer?.Ready();
+     await (peer?.Ready() ?? Task.CompletedTask);
  }
```

### RUG0010

A broad catch hides a failed call behind `null`, `default`, or an empty array. The try block returns the call result directly or through a local it returns immediately.

```diff
  try
  {
      return int.Parse(input);
  }
- catch (Exception)
+ catch (FormatException error)
  {
-     return default;
+     throw new InvalidDataException("Expected an integer.", error);
  }
```

- Also flagged: `catch { return null; }`, `return Array.Empty<string>();`, `return [];`, and `return new string[0];`.
- The rule excludes narrow catches and methods with a `Try` name such as `TryParse`.

### RUG0011

A public method has a run of weak parameters that could form a named request type. Severity is suggestion.

```diff
- public static void Configure(string name, string email, string role, bool enabled)
+ public static void Configure(UserSettings settings)
  {
  }
```

- Weak types: `string`, `object`, `bool`, `char`, integer and floating-point types, `decimal`, their nullable forms, `dynamic`, and weak maps.
- The rule reports a run longer than `dotnet_code_quality.RUG0011.max_weak_parameters`. The default limit is 3, so four weak parameters in a row are flagged. A missing or invalid value uses the default.
- Typed inputs, `ref` and `out` parameters, and `params` arrays break a run.
- The rule excludes constructors, non-public types, unmanaged entry points, and xUnit tests.

### RUG0012

A suppression of a package rule has no reason.

```diff
- [SuppressMessage("Testing", "RUG1009")]
+ [SuppressMessage("Testing", "RUG1009", Justification = "The fixture compares two reads by design.")]
  static void Compare()
  {
  }
```

```diff
- #pragma warning disable RUG0009 //
+ // The profile test runs before the plugin's task scheduler starts.
+ #pragma warning disable RUG0009
```

- Put a pragma reason on the directive or on the line immediately before it.
- Applies to `SuppressMessage` and `UnconditionalSuppressMessage`, including assembly-level attributes.
- The rule checks the 14 package IDs.

### RUG0014

An `if` condition joins three or more operands with `&&` or `||`.

```diff
- if (ready && (paid || open))
+ if (ShouldProceed(ready, paid, open))
  {
      Act();
  }
+
+ static bool ShouldProceed(bool ready, bool paid, bool open)
+ {
+     return ready && (paid || open);
+ }
```

- The rule counts a negated subexpression such as `!(paid || open)` as one operand.
- Code fix: "Extract a named predicate", on C# 8 or later. It keeps short-circuit evaluation and requires the same compiler warnings and errors. Computed getters and pattern declarations require a manual edit.

### RUG1009

An xUnit equality assertion uses one captured result as both operands. The assertion passes for any value.

```diff
  var actual = Read();
- var expected = actual;
+ var expected = 1;
  Assert.Equal(expected, actual);
```

- Also flagged: `Assert.Equal(count, count);` and results captured with `await`.
- The rule tracks a single captured value, including an immediate alias.
- Off in every profile except `audit`. Turn it on for an xUnit project with the [test-gardening pilot](../analyzers/README.md#test-gardening-pilot).

## Proposals

RUG1002, RUG1004 through RUG1008, and RUG1010 are pilot proposals. No tool emits them. See the [pilot review scope](../analyzers/README.md#pilot-review-scope).
