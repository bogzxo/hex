using Horizon.HIDL.Runtime;
using Horizon.UI;
using Horizon.UI.Components;

namespace Hex.Dawn;

// The right side for a file of code. What the file comes to when it is run, as a tree, a moment after it was last
// typed into, the way the game that reads it would see it. HIDL is a language of values first, a move list is right
// when the moves it comes to are, and this is where that is seen. A click on a row goes to where it is in the code.
internal sealed partial class HexRunning
{
    private readonly DawnContext context;
    private readonly IEditorWindow window;

    // What of the editor is used everywhere in here, by the names it had in the scene
    private HexDocument document => context.Documents.Current;
    private CodeEditor code => window.Code;
    private bool LayoutTools => document.InDesigner;
    private UILayout layout => window.Layout;
    private UIModule chrome => window.Chrome;
    private UICompositor compositor => window.Compositor;

    // The right side's panels, which the designer's properties are in when a layout is on screen
    private readonly StackPanel inspector;
    private readonly ScrollPanel inspectorScroll;

    /// <summary>A file of HIDL ran without going wrong, by its full path (the extensions hear of it as on_run).</summary>
    public event Action<string>? Ran;

    /// <summary>
    /// A file of HIDL run as it is typed, what it comes to on the right side, as a table, in the console and the runner,
    /// and what that says is wrong with it under its code.
    /// </summary>
    public HexRunning(DawnContext with)
    {
        context = with;
        window = with.Window;
        inspector = layout.Get<StackPanel>("inspector");
        inspectorScroll = layout.Get<ScrollPanel>("inspector_scroll");
        BuildValuesTree();
        BuildTable();
        BuildConsole();
        context.Documents.AddDiagnostics(DiagnosticsOf);
    }

    /// <summary>The run of the file on screen, null until it ran, and the file it was of.</summary>
    internal HexValues? LastRun => values;
    internal HexDocument? LastRunOf => valuesOf;

    /// <summary>The tree the values are shown in, and the table, for the window to size.</summary>
    internal TreeView ValuesTree => valuesTree;
    internal Table Table => dataTable;

    // The lints of the last clean run, worked out once a run
    private HexValues? linted;
    private List<UICodeDiagnostic> lints = [];

    /// <summary>What the last run of a document says is wrong with it, its lints and where running it went wrong.</summary>
    private IReadOnlyList<UICodeDiagnostic>? DiagnosticsOf(HexDocument of)
    {
        if (values is null || valuesOf != of)
            return null;

        List<UICodeDiagnostic> found = [];
        if (values is { Error: null } clean)
        {
            if (!ReferenceEquals(linted, clean))
            {
                linted = clean;
                lints = HexLints.Lint(clean, of.Path, context.Strings.Said);
            }

            found.AddRange(lints);
        }

        if (values is { Error: { } error, ErrorAt.Span.IsKnown: true } ran
            && (ran.ErrorAt.File is null || (of.Path is { } path && PlatformPaths.Same(ran.ErrorAt.File, path))))
        {
            found.Add(new UICodeDiagnostic(ran.ErrorAt.Span.Line - 1, ran.ErrorAt.Span.Column - 1, Math.Max(0, ran.ErrorAt.Span.Length), error));
        }

        return found;
    }

    // How long the code has to be left alone before it is run again, and the most rows the tree shows
    private const float VALUES_AFTER = 0.35f;
    private const int MAX_VALUE_ROWS = 600;

    // How few things a file declares for them to come open the first time it is looked at
    private const int FEW_DECLARED = 4;

    private readonly HexEvaluation evaluation = new();

    // What the file on screen came to the last time it was run, and which file and which version of it that was
    private HexValues? values;
    private HexDocument? valuesOf;
    private (HexDocument? Document, int Version) valuesAsked = (null, -1);

    // Whether the file last asked about is one of Dusk's, which isn't run here
    private bool valuesDusk;

    // How long since the code last changed, and which version that was
    private (HexDocument? Document, int Version) valuesSeen = (null, -1);
    private float valuesQuiet;

    // The rows of the tree that are open, by their path ("moves.jab.phases")
    private readonly HashSet<string> valuesOpen = new(StringComparer.Ordinal);

    // The tree the values are shown in, on the right where the properties are in the designer
    private TreeView valuesTree = null!;

    /// <summary>Whether the file on screen is one whose values are shown, any file of HIDL that isn't a layout.</summary>
    internal bool ShowsValues => document.IsText && ReferenceEquals(code.Highlighter, Horizon.UI.Scripting.CodeLanguages.Hidl);

    private sealed record EvaluationStamp(HexDocument Document, int Version);

    /// <summary>
    /// Every tick. Runs the file again once it was left alone for a moment after a change, and takes in what the last run
    /// came to when it is done.
    /// </summary>
    internal void UpdateValues(float dt)
    {
        // A run still going when the file turned out to be Dusk's or for a superseded document/version is discarded
        if (evaluation.TakeFinished(out object? rawStamp) is { } done && !valuesDusk
            && rawStamp is EvaluationStamp stamp
            && stamp.Document == valuesAsked.Document
            && stamp.Version == valuesAsked.Version)
        {
            // What went wrong says the name it most likely meant, when it named one a letter or two off
            if (done.Error is { } failed)
                done = done with { Error = failed + HexFixes.LikelyFix(failed, stamp.Document.Editor.Text) };

            // A file seen for the first time comes open a level, when it declares few enough things for that to be the
            // way into it (a move list is one let of forty moves)
            if (stamp.Document != valuesOf && done.Declared.Count <= FEW_DECLARED)
            {
                foreach (var (name, _) in done.Declared)
                    valuesOpen.Add(name);
            }

            // The table button greyed out or not with whether what the file comes to is a table
            bool hadTable = HasTable;

            values = done;
            valuesOf = stamp.Document;
            if (HasTable != hadTable)
                window.ShowViewButtons();

            // What went wrong running it is underlined where it went wrong, with what doesn't parse and the rest
            if (valuesOf is { } ran)
            {
                context.Documents.DiagnosticsChanged(ran);
                ShowInlineValues(ran, done);
                if (ran.Path is { } runPath && done.Error is null)
                    Ran?.Invoke(Path.GetFullPath(runPath));
            }
            if (!LayoutTools)
                window.RefreshRight();
        }

        if (!ShowsValues)
            return;

        var now = (document, code.Document.Version);
        if (now != valuesSeen)
        {
            // Another file is run straight away, a change waits for the typing to stop
            valuesQuiet = valuesSeen.Document == document ? 0.0f : VALUES_AFTER;
            valuesSeen = now;
        }

        valuesQuiet += dt;
        if (valuesQuiet >= VALUES_AFTER && valuesAsked != now)
        {
            valuesAsked = now;

            // A file of Dusk's only runs in the terminal, here it would only trip over dusk. on its first use. Whatever the
            // last run said is dropped and any in-flight evaluation is cancelled, so neither its values nor its error hang about
            valuesDusk = HidlAnalysis.IsDusk(code.Text);
            if (valuesDusk)
            {
                evaluation.Cancel();
                bool hadTable = HasTable;
                values = null;
                valuesOf = document;
                context.Documents.DiagnosticsChanged(document);
                if (HasTable != hadTable)
                    window.ShowViewButtons();
                if (!LayoutTools)
                    window.RefreshRight();
                return;
            }

            evaluation.Run(code.Text, document.Path is { } path ? Path.GetFullPath(path) : null, FolderOf(document), OpenTexts(), new EvaluationStamp(document, now.Version));
        }
    }

    /// <summary>
    /// The value every let of the file that was worked out came to, written faintly at the end of its line (Light Table's
    /// inline results), `let reach = base * 1.5;   = 96`. A let written as its value already, a text or a number, says
    /// nothing, and an object or a list is the values' to show.
    /// </summary>
    private void ShowInlineValues(HexDocument ran, HexValues done)
    {
        string? own = ran.Path is { } path ? Path.GetFullPath(path) : null;
        List<UICodeHint> hints = [];
        foreach (var (name, value) in done.Declared)
        {
            if (!done.Sources.TryGetDeclaration(name, out var at) || at.Literal || !at.Span.IsKnown)
                continue;
            if (at.File is { } file && own is not null && !Path.GetFullPath(file).Equals(own, PlatformPaths.Comparison))
                continue;
            if (value is ObjectValue or ListValue or FunctionValue or AnonymousFunctionValue)
                continue;

            hints.Add(new UICodeHint(at.Span.Line - 1, $"= {Summarise(value)}"));
        }

        ran.Editor.InlineHints = hints;
    }

    /// <summary>The folder a document's includes are looked for in.</summary>
    internal string? FolderOf(HexDocument of) => of.Path is { } path ? Path.GetDirectoryName(Path.GetFullPath(path)) : context.Windows.BrowseFolder;

    /// <summary>What every open file of code says right now by its full path, for an include of one that isn't saved yet.</summary>
    private Dictionary<string, string> OpenTexts()
    {
        var texts = new Dictionary<string, string>(StringComparer.OrdinalIgnoreCase);
        foreach (HexDocument open in context.Documents.All)
        {
            if (open.IsText && open.Path is { } path)
                texts[Path.GetFullPath(path)] = open.Editor.Text;
        }

        return texts;
    }

    /// <summary>Another document came on screen, what F5 and the console had of the last one is let go of.</summary>
    internal void Forget()
    {
        runOutput.Clear();
        consoleRuntime = null;
    }

    /// <summary>The table made again the next time it's up, the view having changed.</summary>
    internal void RefreshTable() => tabledFrom = null;
}
