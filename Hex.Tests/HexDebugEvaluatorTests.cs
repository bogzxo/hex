using Hex.Dawn;

using Horizon.UI.Scripting;

namespace Hex.Tests;

/// <summary>
/// C# got past netcoredbg the way the file it's stopped in would read it, against a netcoredbg played by a table of what
/// it answers, the answers the real one gave. A short name found through the usings, a const local put in, a cast worked
/// out, whole numbers widened for a call, and a call given an enum's member refused rather than answered wrong.
/// </summary>
public sealed class HexDebugEvaluatorTests
{
    private static readonly HexDebugScope Tweening = HexDebugScope.Of("""
        using Horizon.Core.Tweening;
        using static Horizon.Core.Tweening.Ease;
        using Pad = Horizon.Input.Gamepad;

        namespace Horizon.Testing.Examples;

        internal sealed class Example
        {
            private const float Speed = 2;
            void Go()
            {
                const int Limit = 7;
            }
        }
        """, ["System"]);

    // What netcoredbg says to each expression, anything not in the table a name it doesn't know
    private static Func<string, int, string, Task<DebugEvaluation>> Netcoredbg(Dictionary<string, object> answers, List<string>? asked = null) =>
        (expression, _, _) =>
        {
            asked?.Add(expression);
            if (!answers.TryGetValue(expression, out object? answer))
            {
                // It names the first chain of names it couldn't find, the way the real one does
                string name = HexDebugExpressions.Chains(expression) is [var first, ..] ? expression[first.Start..first.End] : expression;
                return Task.FromResult(new DebugEvaluation(null, expression.Contains('(') ? "error: 0x80004005" : $"error: The name '{name}' does not exist in the current context"));
            }
            return Task.FromResult(answer is DebugVariable value ? new DebugEvaluation(value, null) : new DebugEvaluation(null, (string)answer));
        };

    private static DebugVariable Value(string value, string type, int reference = 0) => new("x", value, type, reference);

    private static HexDebugEvaluator Evaluator(Dictionary<string, object> answers, List<string>? asked = null, Dictionary<int, DebugVariable[]>? inside = null) =>
        new(Netcoredbg(answers, asked), Said, inside is null ? null : reference => Task.FromResult<IReadOnlyList<DebugVariable>>(inside.GetValueOrDefault(reference, [])));

    // A key with what goes in it after bars, the key alone for nothing
    private static string Said(string key, (string Name, string Value)[] values) =>
        string.Join("|", values.Select(value => value.Value).Where(value => value.Length > 0).Prepend(key));

    [Fact]
    public async Task A_call_given_an_enums_member_is_refused_rather_than_answered_wrong()
    {
        var asked = new List<string>();
        var answers = new Dictionary<string, object>
        {
            ["Horizon.Core.Tweening.Easing.OutQuad"] = Value("OutQuad", "Horizon.Core.Tweening.Easing", 1),
            // What the real one said, 0.5 where it's 0.75
            ["Horizon.Core.Tweening.Ease.Apply(Horizon.Core.Tweening.Easing.OutQuad, 0.5f)"] = Value("0.5", "float")
        };

        DebugEvaluation said = await Evaluator(answers, asked).Evaluate("Ease.Apply(Easing.OutQuad, 0.5f)", 0, Tweening);
        Assert.Null(said.Value);
        Assert.Equal("debugging.eval_enum_argument|Easing.OutQuad", said.Error);
        Assert.DoesNotContain(asked, expression => expression.Contains("Apply"));

        // Written out whole it's refused the same
        said = await Evaluator(answers).Evaluate("Horizon.Core.Tweening.Ease.Apply(Horizon.Core.Tweening.Easing.OutQuad, 0.5f)", 0, Tweening);
        Assert.Equal("debugging.eval_enum_argument|Horizon.Core.Tweening.Easing.OutQuad", said.Error);
    }

    [Fact]
    public async Task A_variable_holding_an_enum_goes_through_and_the_call_is_found_through_the_usings()
    {
        var answers = new Dictionary<string, object>
        {
            ["mode"] = Value("OutQuad", "Horizon.Core.Tweening.Easing", 1),
            ["Horizon.Core.Tweening.Ease.Apply(mode, 0.5f)"] = Value("0.75", "float")
        };

        DebugEvaluation said = await Evaluator(answers).Evaluate("Ease.Apply(mode, 0.5f)", 0, Tweening);
        Assert.Equal(("Ease.Apply(mode, 0.5f)", "0.75"), (said.Value!.Value.Name, said.Value!.Value.Value));
    }

    [Fact]
    public async Task Whole_numbers_passed_to_a_call_are_widened_the_way_CSharp_would()
    {
        var answers = new Dictionary<string, object>
        {
            ["System.MathF.Pow(2, 3)"] = "error: 0x80070057",
            ["System.MathF.Pow(2L, 3L)"] = "error: 0x80070057",
            ["System.MathF.Pow(2f, 3f)"] = Value("8", "float")
        };

        DebugEvaluation said = await Evaluator(answers).Evaluate("MathF.Pow(2, 3)", 0, Tweening);
        Assert.Equal(("8", "float"), (said.Value!.Value.Value, said.Value!.Value.Type));
    }

    [Fact]
    public async Task A_name_found_once_is_written_that_way_from_then_on()
    {
        var asked = new List<string>();
        var answers = new Dictionary<string, object>
        {
            ["Horizon.Core.Tweening.Easing.OutQuad"] = Value("OutQuad", "Horizon.Core.Tweening.Easing", 1)
        };

        HexDebugEvaluator evaluator = Evaluator(answers, asked);
        Assert.Equal("OutQuad", (await evaluator.Evaluate("Easing.OutQuad", 0, Tweening)).Value!.Value.Value);
        asked.Clear();
        Assert.Equal("OutQuad", (await evaluator.Evaluate("Easing.OutQuad", 0, Tweening)).Value!.Value.Value);
        Assert.Equal(["Easing.OutQuad", "Horizon.Core.Tweening.Easing.OutQuad"], asked);
    }

    [Fact]
    public async Task A_const_local_is_what_its_set_to_with_its_types_suffix()
    {
        var answers = new Dictionary<string, object> { ["7"] = Value("7", "int"), ["2f * 3"] = Value("6", "float") };
        Assert.Equal("7", (await Evaluator(answers).Evaluate("Limit", 0, Tweening)).Value!.Value.Value);
        Assert.Equal("6", (await Evaluator(answers).Evaluate("Speed * 3", 0, Tweening)).Value!.Value.Value);
    }

    [Fact]
    public async Task A_cast_in_front_is_worked_out_from_what_was_cast()
    {
        var answers = new Dictionary<string, object>
        {
            ["total"] = Value("300", "int"),
            ["ratio"] = Value("-3.75", "float"),
            ["huge"] = Value("1E+30", "double"),
            ["k"] = Value("OutQuad", "Horizon.Core.Tweening.Easing", 1)
        };

        HexDebugEvaluator evaluator = Evaluator(answers);
        Assert.Equal(("300", "long"), Said((await evaluator.Evaluate("(long)total", 0, Tweening))));
        Assert.Equal(("44", "byte"), Said((await evaluator.Evaluate("(byte)total", 0, Tweening))));
        Assert.Equal(("-3", "int"), Said((await evaluator.Evaluate("(int)ratio", 0, Tweening))));
        Assert.Equal(("300", "float"), Said((await evaluator.Evaluate("(float)total", 0, Tweening))));
        Assert.Equal("debugging.eval_cast_range|int", (await evaluator.Evaluate("(int)huge", 0, Tweening)).Error);
        Assert.Equal("debugging.eval_cast_enum|int", (await evaluator.Evaluate("(int)k", 0, Tweening)).Error);
    }

    private static (string, string?) Said(DebugEvaluation evaluated) => (evaluated.Value!.Value.Value, evaluated.Value!.Value.Type);

    [Fact]
    public async Task What_netcoredbg_cant_do_is_said_plainly()
    {
        var answers = new Dictionary<string, object>
        {
            ["(long)total + 1"] = "NetCoreDbg.Evaluation+SyntaxKindNotImplementedException: CastExpression not implemented!",
            ["Nothing.Here(1)"] = "error: 0x80004005"
        };

        HexDebugEvaluator evaluator = Evaluator(answers);
        Assert.Equal("debugging.eval_not_done|debugging.eval_kind_cast", (await evaluator.Evaluate("(long)total + 1", 0, Tweening)).Error);
        Assert.Equal("debugging.eval_no_method", (await evaluator.Evaluate("Nothing.Here(1)", 0, HexDebugScope.Empty)).Error);
    }

    [Fact]
    public async Task An_arrays_Length_is_put_in_as_what_it_comes_to_inside_a_bigger_expression()
    {
        var answers = new Dictionary<string, object>
        {
            ["args"] = Value("{string[0]}", "string[]", 3),
            ["name"] = Value("\"abc\"", "string"),
            ["0 == 0"] = Value("true", "bool"),
            ["3 > 2"] = Value("true", "bool")
        };

        HexDebugEvaluator evaluator = Evaluator(answers);
        Assert.Equal(("true", "bool"), Said((await evaluator.Evaluate("args.Length == 0", 0, Tweening))));
        Assert.Equal(("0", "int"), Said((await evaluator.Evaluate("args.Length", 0, Tweening))));
        Assert.Equal(("true", "bool"), Said((await evaluator.Evaluate("name.Length > 2 && args.Length == 0", 0, Tweening))));
    }

    [Fact]
    public async Task The_Length_of_what_a_call_comes_to_is_worked_out_too()
    {
        var answers = new Dictionary<string, object>
        {
            // What the real one said, it names the Length alone
            ["t.ToString().Length > 0"] = "error: The name 'Length' does not exist in the current context",
            ["t.ToString()"] = Value("\"0.5\"", "string"),
            ["3 > 0"] = Value("true", "bool")
        };

        Assert.Equal(("true", "bool"), Said((await Evaluator(answers).Evaluate("t.ToString().Length > 0", 0, Tweening))));
        Assert.Equal((0, 9, 16), HexDebugExpressions.MemberOfCall("a.b(c)[0].Length", "Length") is var (start, dot, end) ? (start, dot, end) : default);
    }

    [Fact]
    public async Task A_member_a_value_hasnt_got_is_said_plainly_with_the_nearest_it_has()
    {
        var answers = new Dictionary<string, object>
        {
            ["Horizon.Testing.TestCatalog.Tests"] = Value("{Horizon.Testing.TestEntry[25]}", "Horizon.Testing.TestEntry[]", 4),
            ["box"] = Value("{Horizon.Testing.Box}", "Horizon.Testing.Box", 5),
            ["items"] = Value("Count = 2", "System.Collections.Generic.List<int>", 6)
        };
        var inside = new Dictionary<int, DebugVariable[]>
        {
            [5] = [new("Width", "4", "int", 0), new("Height", "2", "int", 0)],
            [6] = [new("Count", "2", "int", 0), new("Capacity", "4", "int", 0)]
        };

        HexDebugEvaluator evaluator = Evaluator(answers, inside: inside);
        Assert.Equal("debugging.eval_no_member_has|Count|TestEntry[]|Length", (await evaluator.Evaluate("TestCatalog.Tests.Count", 0, Tweening)).Error);
        Assert.Equal("debugging.eval_no_member_has|Widht|Box|Width", (await evaluator.Evaluate("box.Widht", 0, Tweening)).Error);
        Assert.Equal("debugging.eval_no_member|Depth|Box", (await evaluator.Evaluate("box.Depth", 0, Tweening)).Error);
        Assert.Equal("debugging.eval_no_member_has|Length|List<int>|Count", (await evaluator.Evaluate("items.Length", 0, Tweening)).Error);

        // A member it has that netcoredbg couldn't reach keeps netcoredbg's own words, nothing is said to be missing that isn't
        Assert.DoesNotContain("eval_no_member", (await evaluator.Evaluate("TestCatalog.Tests.Rank", 0, Tweening)).Error);
    }

    [Fact]
    public async Task And_and_or_stop_at_the_operand_that_decides_them_the_way_CSharp_does()
    {
        var asked = new List<string>();
        var answers = new Dictionary<string, object>
        {
            ["args"] = Value("{string[0]}", "string[]", 3),
            ["0 == 1"] = Value("false", "bool"),
            ["0 == 0"] = Value("true", "bool"),
            ["i"] = Value("4", "int")
        };

        HexDebugEvaluator evaluator = Evaluator(answers, asked);
        Assert.Equal(("false", "bool"), Said((await evaluator.Evaluate("args.Length == 1 && args[0] == \"quickstart\"", 0, Tweening))));
        Assert.DoesNotContain(asked, expression => expression.Contains("quickstart"));
        Assert.Equal(("true", "bool"), Said((await evaluator.Evaluate("args.Length == 1 || args.Length == 0", 0, Tweening))));
        Assert.Equal("debugging.eval_not_bool|i", (await evaluator.Evaluate("i && args.Length == 0", 0, Tweening)).Error);
        Assert.Null(HexDebugExpressions.LogicalParts("a ? b && c : d"));
        Assert.Equal([["a", "b"], ["c"]], HexDebugExpressions.LogicalParts("a && b || c"));
    }

    [Theory]
    [InlineData("args.Length == 0", null)]
    [InlineData("i is not null && name == \"a=b\"", null)]
    [InlineData("i >= 4 || i <= -1 || i != 2", null)]
    [InlineData("(int)ratio > 2", null)]
    [InlineData("a ?? b", null)]
    [InlineData("a?.Prop", null)]
    [InlineData("cond ? a : b", null)]
    [InlineData("nameof(Foo.Bar)", null)]
    [InlineData("a ??", "debugging.condition_incomplete")]
    [InlineData("i = 4", "debugging.condition_assignment")]
    [InlineData("(i == 4", "debugging.condition_brackets")]
    [InlineData("list[0)]", "debugging.condition_brackets")]
    [InlineData("name == \"abc", "debugging.condition_quote")]
    [InlineData("i ==", "debugging.condition_incomplete")]
    [InlineData("i 4", "debugging.condition_operator_missing")]
    public void A_condition_is_looked_over_when_its_set(string condition, string? problem) =>
        Assert.Equal(problem, HexDebugExpressions.ConditionProblem(condition));

    [Fact]
    public void A_files_scope_has_its_namespaces_innermost_first_and_its_usings()
    {
        Assert.Equal(["Horizon.Testing.Examples", "Horizon.Testing", "Horizon", "Horizon.Core.Tweening", "System"], Tweening.Namespaces);
        Assert.Equal(["Horizon.Core.Tweening.Ease"], Tweening.StaticTypes);
        Assert.Equal("Horizon.Input.Gamepad", Tweening.Aliases["Pad"]);
        Assert.Equal("7", Tweening.Constants["Limit"].Literal);
        Assert.Equal("2f", Tweening.Constants["Speed"].Literal);

        // Two declared at once, the second worked out from the first
        HexDebugScope both = HexDebugScope.Of("const float back = 1.70158f, backInOut = back * 1.525f;", []);
        Assert.Equal("1.70158f", both.Constants["back"].Literal);
        Assert.Equal("(back * 1.525f)", both.Constants["backInOut"].Literal);
        Assert.Equal(["System", "System.Linq"], HexDebugScope.GlobalUsingsIn("global using global::System;\nglobal using global::System.Linq;\nglobal using static global::System.Math;\n"));
    }

    [Fact]
    public void Expressions_come_apart_into_chains_and_calls()
    {
        List<HexDebugExpressions.Call> calls = HexDebugExpressions.Calls("Ease.Apply(Easing.OutQuad, Math.Max(a, \"x,y\".Length))");
        Assert.Equal(2, calls.Count);
        Assert.Equal(["Easing.OutQuad", "Math.Max(a, \"x,y\".Length)"], calls[0].Arguments);
        Assert.Equal(["a", "\"x,y\".Length"], calls[1].Arguments);

        Assert.Equal("Horizon.Easing.OutQuad + box.Easing", HexDebugExpressions.ReplaceHead("Easing.OutQuad + box.Easing", "Easing", "Horizon.Easing"));
        Assert.Equal("System.Int32.MaxValue - System.String.Empty.Length", HexDebugExpressions.KeywordTypes("int.MaxValue - string.Empty.Length"));
        Assert.Equal(["F(2L, -3L, x + 1)", "F(2f, -3f, x + 1)", "F(2d, -3d, x + 1)"], HexDebugExpressions.WiderNumbers("F(2, -3, x + 1)"));
        Assert.Null(HexDebugExpressions.TopCast("(int)x + 1"));
        Assert.Equal(("float", "(a + b)"), HexDebugExpressions.TopCast("(float)(a + b)"));
    }

    [Theory]
    [InlineData("Easing.OutQuad", "OutQuad", "Horizon.Core.Tweening.Easing", true)]
    [InlineData("mode", "OutQuad", "Horizon.Core.Tweening.Easing", false)]
    [InlineData("this.mode", "OutQuad", "Horizon.Core.Tweening.Easing", false)]
    [InlineData("Box.Width", "4", "int", false)]
    [InlineData("Outer.Kind.A", "A", "Outer+Kind", true)]
    public void An_enums_member_is_told_apart_from_a_variable_holding_one(string argument, string value, string type, bool member) =>
        Assert.Equal(member, HexDebugExpressions.IsEnumMember(argument, new DebugVariable(argument, value, type, 0)));

    [Theory]
    [InlineData("5", DebugHitKind.Equal, 5)]
    [InlineData("= 5", DebugHitKind.Equal, 5)]
    [InlineData(">=12", DebugHitKind.AtLeast, 12)]
    [InlineData("% 3", DebugHitKind.MultipleOf, 3)]
    [InlineData("multiple of 4", DebugHitKind.MultipleOf, 4)]
    public void A_hit_count_is_read_the_way_its_typed(string typed, DebugHitKind kind, int count) =>
        Assert.Equal(new DebugHitCondition(kind, count), HexDebugging.HitsIn(typed));

    [Theory]
    [InlineData("")]
    [InlineData("0")]
    [InlineData("< 4")]
    [InlineData("five")]
    public void Anything_else_isnt_a_hit_count(string typed) => Assert.Null(HexDebugging.HitsIn(typed));

    [Fact]
    public void Hit_counts_stop_on_the_hits_they_say()
    {
        Assert.Equal([3], Enumerable.Range(1, 10).Where(new DebugHitCondition(DebugHitKind.Equal, 3).Stops));
        Assert.Equal([8, 9, 10], Enumerable.Range(1, 10).Where(new DebugHitCondition(DebugHitKind.AtLeast, 8).Stops));
        Assert.Equal([3, 6, 9], Enumerable.Range(1, 10).Where(new DebugHitCondition(DebugHitKind.MultipleOf, 3).Stops));
    }

    [Fact]
    public void An_exit_code_says_its_hex_when_its_an_HRESULT()
    {
        Assert.Equal("3", HexDebugging.ExitCodeText(3));
        Assert.Equal("-532462766 (0xe0434352)", HexDebugging.ExitCodeText(unchecked((int)0xE0434352)));
    }

    [Fact]
    public async Task Null_coalescing_short_circuits_the_right_operand()
    {
        var asked = new List<string>();
        var answers = new Dictionary<string, object>
        {
            ["present"] = Value("\"ok\"", "string"),
            ["empty"] = Value("null", "string"),
            ["second"] = Value("null", "string"),
            ["fallback"] = Value("\"used\"", "string")
        };

        HexDebugEvaluator evaluator = Evaluator(answers, asked);
        Assert.Equal(("\"ok\"", "string"), Said(await evaluator.Evaluate("present ?? exploded()", 0, Tweening)));
        Assert.DoesNotContain(asked, expr => expr.Contains("exploded"));

        Assert.Equal(("\"used\"", "string"), Said(await evaluator.Evaluate("empty ?? second ?? fallback", 0, Tweening)));
    }

    [Fact]
    public async Task Null_conditional_avoids_calling_into_null_receivers()
    {
        var asked = new List<string>();
        var answers = new Dictionary<string, object>
        {
            ["missing"] = Value("null", "Horizon.Testing.Box"),
            ["box"] = Value("{Horizon.Testing.Box}", "Horizon.Testing.Box", 1),
            ["box.Title"] = Value("\"Ready\"", "string"),
            ["box.GetTitle(1)"] = Value("\"One\"", "string"),
            ["null == \"Ready\""] = Value("false", "bool"),
            ["\"Ready\" == \"Ready\""] = Value("true", "bool"),
            ["box.Title == \"Ready\""] = Value("true", "bool"),
            ["missing.Child"] = "error: NullReferenceException"
        };

        HexDebugEvaluator evaluator = Evaluator(answers, asked);
        Assert.Equal("null", (await evaluator.Evaluate("missing?.Title", 0, Tweening)).Value!.Value.Value);
        Assert.Equal("null", (await evaluator.Evaluate("missing?.GetTitle(1)", 0, Tweening)).Value!.Value.Value);
        Assert.Equal("null", (await evaluator.Evaluate("missing?.Child.Name", 0, Tweening)).Value!.Value.Value);
        Assert.DoesNotContain(asked, expr => expr.Contains("GetTitle") || expr.Contains("missing.Child"));

        Assert.Equal(("\"Ready\"", "string"), Said(await evaluator.Evaluate("box?.Title", 0, Tweening)));
        Assert.Equal(("\"One\"", "string"), Said(await evaluator.Evaluate("box?.GetTitle(1)", 0, Tweening)));
        Assert.Equal(("\"Ready\"", "string"), Said(await evaluator.Evaluate("missing?.Title ?? box?.Title", 0, Tweening)));
        Assert.Equal(("false", "bool"), Said(await evaluator.Evaluate("missing?.Title == \"Ready\"", 0, Tweening)));
        Assert.Equal(("true", "bool"), Said(await evaluator.Evaluate("box?.Title == \"Ready\"", 0, Tweening)));
    }

    [Fact]
    public async Task Ternary_conditional_and_is_null_patterns_evaluate_without_netcoredbg_support()
    {
        var asked = new List<string>();
        var answers = new Dictionary<string, object>
        {
            ["flag"] = Value("true", "bool"),
            ["other"] = Value("false", "bool"),
            ["count"] = Value("5", "int"),
            ["x"] = Value("null", "object"),
            ["y"] = Value("{Item}", "Item"),
            ["10"] = Value("10", "int"),
            ["20"] = Value("20", "int")
        };

        HexDebugEvaluator evaluator = Evaluator(answers, asked);
        Assert.Equal(("10", "int"), Said(await evaluator.Evaluate("flag ? 10 : boom()", 0, Tweening)));
        Assert.DoesNotContain(asked, expr => expr.Contains("boom"));
        Assert.Equal(("20", "int"), Said(await evaluator.Evaluate("other ? boom2() : 20", 0, Tweening)));
        Assert.DoesNotContain(asked, expr => expr.Contains("boom2"));
        Assert.Equal("debugging.eval_not_bool|count", (await evaluator.Evaluate("count ? 10 : 20", 0, Tweening)).Error);

        Assert.Equal(("true", "bool"), Said(await evaluator.Evaluate("x is null", 0, Tweening)));
        Assert.Equal(("false", "bool"), Said(await evaluator.Evaluate("x is not null", 0, Tweening)));
        Assert.Equal(("false", "bool"), Said(await evaluator.Evaluate("!(x is null)", 0, Tweening)));
        Assert.Equal(("true", "bool"), Said(await evaluator.Evaluate("y is not null", 0, Tweening)));
        Assert.Equal(("20", "int"), Said(await evaluator.Evaluate("x is not null ? 10 : 20", 0, Tweening)));
    }

    [Fact]
    public async Task Nameof_evaluates_statically_from_the_rightmost_identifier()
    {
        var asked = new List<string>();
        var answers = new Dictionary<string, object>
        {
            ["s == \"Bar\""] = Value("true", "bool")
        };

        HexDebugEvaluator evaluator = Evaluator(answers, asked);
        Assert.Equal(("\"Foo\"", "string"), Said(await evaluator.Evaluate("nameof(Foo)", 0, Tweening)));
        Assert.Equal(("\"Bar\"", "string"), Said(await evaluator.Evaluate("nameof(this.A.Bar)", 0, Tweening)));
        Assert.Equal(("\"List\"", "string"), Said(await evaluator.Evaluate("nameof(System.Collections.Generic.List<int>)", 0, Tweening)));
        Assert.Equal(("\"Count\"", "string"), Said(await evaluator.Evaluate("nameof(Dictionary<string, int>.Count)", 0, Tweening)));
        Assert.Equal(("\"class\"", "string"), Said(await evaluator.Evaluate("nameof(@class)", 0, Tweening)));
        Assert.Empty(asked);

        Assert.Equal(("true", "bool"), Said(await evaluator.Evaluate("s == nameof(this.Bar)", 0, Tweening)));
    }

    [Fact]
    public async Task Count_fallback_resolves_collections_when_netcoredbg_fails_on_Count()
    {
        var answers = new Dictionary<string, object>
        {
            ["list"] = Value("{System.Collections.Generic.List<int>}", "System.Collections.Generic.List<int>", 10),
            ["dict"] = Value("{System.Collections.Generic.Dictionary<string, int>}", "System.Collections.Generic.Dictionary<string, int>", 11),
            ["col"] = new DebugVariable("col", "{Collection}", "System.Collections.ICollection", 12) { IndexedVariables = 4 },
            ["items"] = Value("Count = 2", "System.Collections.Generic.List<int>"),
            ["GetList()"] = Value("Count = 3", "System.Collections.Generic.List<int>"),
            ["GetList().Count > 0"] = "error: The name 'Count' does not exist in the current context",
            ["col.Count"] = "error: 0x80004005",
            ["3 > 0"] = Value("true", "bool"),
            ["2 > 0"] = Value("true", "bool")
        };
        var inside = new Dictionary<int, DebugVariable[]>
        {
            [10] = [new("Non-Public members", "", null, 101)],
            [101] = [new("_size", "5", "int", 0)],
            [11] = [new("_count", "7", "int", 0), new("_freeCount", "2", "int", 0)]
        };

        HexDebugEvaluator evaluator = Evaluator(answers, inside: inside);
        Assert.Equal(("5", "int"), Said(await evaluator.Evaluate("list.Count", 0, Tweening)));
        Assert.Equal(("5", "int"), Said(await evaluator.Evaluate("dict.Count", 0, Tweening)));
        Assert.Equal(("4", "int"), Said(await evaluator.Evaluate("col.Count", 0, Tweening)));
        Assert.Equal(("2", "int"), Said(await evaluator.Evaluate("items.Count", 0, Tweening)));
        Assert.Equal(("true", "bool"), Said(await evaluator.Evaluate("GetList().Count > 0", 0, Tweening)));
        Assert.Equal(("true", "bool"), Said(await evaluator.Evaluate("items?.Count > 0", 0, Tweening)));
    }
}
