using Horizon.UI.Components;

namespace Hex.Dawn;

// The welcome for a start on code, see DawnScene.Welcome. Whether the folders have layouts is a cheap look at their top
// and the folders right under it, nothing deeper, it's done as Hex starts.
internal sealed partial class DawnScene
{
    // Hex was started on code or on nothing, the welcome comes up without the designer round it
    private bool plainWelcome;

    // The empty layout last put in its code view for the plain welcome, so it's done once for it
    private HexDocument? plainFor;

    // Whether the toolbar and the Properties are put away for the plain welcome right now
    private bool plainShown;
    private bool outlineFoldedForWelcome;

    // The welcome over the code panel, the plain one, made the first time it is wanted
    private Panel? plainPage;
    private CodeEditor? plainEditor;

    // How many folders under the top of one are looked in for a layout, a folder of thousands isn't gone through
    private const int LAYOUT_LOOK_FOLDERS = 64;

    // Folders that are never where somebody's layouts are
    private static readonly string[] notLayoutFolders = ["bin", "obj", "node_modules", "target", "dist", "build", "out", "vendor"];

    // The .hor files a folder of code has that aren't layouts, its tasks and an extension's description. The engine's
    // repository has a tasks.hor at its top, and opening it landed on the designer with an empty layout
    private static readonly string[] notLayoutFiles = [HexTasks.TASKS_FILE, "extension.hor"];

    /// <summary>Whether this start is on code, no self test, no checks and no layout near the top of any folder that's open.</summary>
    private bool WantsPlainWelcome() =>
        !options.SelfTest && options.Check.Length == 0 && !options.Browse && !HasLayoutsNear(explorer.workspace.Folders);

    /// <summary>
    /// Whether any of the folders has a .hor in it or in a folder right under it. Hidden folders and the ones builds and
    /// packages go in are skipped, and only so many are looked in.
    /// </summary>
    internal static bool HasLayoutsNear(IEnumerable<string> folders)
    {
        var shallow = new EnumerationOptions { IgnoreInaccessible = true, RecurseSubdirectories = false };
        foreach (string folder in folders)
        {
            try
            {
                if (!Directory.Exists(folder))
                    continue;
                if (Directory.EnumerateFiles(folder, "*.hor", shallow).Any(IsLayoutFile))
                    return true;

                int looked = 0;
                foreach (string under in Directory.EnumerateDirectories(folder, "*", shallow))
                {
                    string name = Path.GetFileName(under);
                    if (name.StartsWith('.') || notLayoutFolders.Contains(name, StringComparer.OrdinalIgnoreCase))
                        continue;
                    if (Directory.EnumerateFiles(under, "*.hor", shallow).Any(IsLayoutFile))
                        return true;
                    if (++looked >= LAYOUT_LOOK_FOLDERS)
                        break;
                }
            }
            catch (Exception e) when (e is IOException or UnauthorizedAccessException)
            {
                // A folder that can't be read has no layouts as far as this goes
            }
        }

        return false;
    }

    // Whether a .hor could be a layout, anything but the files a folder of code keeps for Hex
    private static bool IsLayoutFile(string path) => !notLayoutFiles.Contains(Path.GetFileName(path), StringComparer.OrdinalIgnoreCase);

    /// <summary>Whether the plain welcome is up over the empty layout, which then has no tab and nothing in the status bar.</summary>
    internal bool PlainStart => plainShown;

    /// <summary>
    /// The empty layout the plain welcome was over closed for good once a real file is open beside it, so opening x.go
    /// leaves the one tab for x.go and not an untitled layout nobody asked for next to it.
    /// </summary>
    private void DropPlainLayout()
    {
        if (!plainWelcome || plainFor is not { } empty || empty == document || documents.Count < 2 || !documents.Contains(empty))
            return;

        // Touched it's somebody's work now, it stays
        plainFor = null;
        if (empty.Path is not null || empty.IsText || empty.Modified || empty.CodeEdited || empty.Module.Root.Children.Any())
            return;

        stage.RemoveModule(empty.Module);
        documents.Remove(empty);
        documentClosed?.Invoke(empty);
        ForgetExtensionViews(empty);
        DropBackup(empty);
        if (startedWith == empty)
            startedWith = null;
        tabsDirty = true;
    }

    /// <summary>
    /// The toolbar and the Properties put away while the plain welcome is up, and back as it goes. The view itself is
    /// put back by whatever took the welcome away (a file opened, F7).
    /// </summary>
    private void ShowPlainChrome(bool plain)
    {
        // The welcome shares the code panel's surface. Keep the empty editor out of painting and input while it is up.
        CodeEditor? covered = plain ? code : null;
        if (plainEditor != covered)
        {
            if (plainEditor is not null)
                plainEditor.Visible = true;

            plainEditor = covered;
            if (covered is not null)
            {
                covered.Unfocus();
                covered.Visible = false;
            }
        }

        // Kept so every tick, the toolbar is put up again by nothing else but this
        if (plain && toolbar.Visible)
            toolbar.Visible = false;

        if (plain == plainShown)
            return;

        plainShown = plain;

        // The tab row and the breadcrumbs have nothing to say over the welcome, and their empty band was where the welcome
        // was cut off as it scrolled, the top of the page gone a tab's height under the middle's top. They go while it's up,
        // the welcome has the whole of the middle, and come back with a file unless F11 has them away
        tabRow.Visible = crumbs.Visible = !plain && !Quiet;

        // The empty layout's tab goes while the welcome is over it, and comes back with the designer. The outline says
        // there's no file under it
        tabsDirty = true;
        treeDirty |= Side == HexSide.Outline;
        if (plain)
        {
            // An empty outline has no work to do on Welcome. Restore it when a document arrives.
            if (Side == HexSide.Outline && left.Shown)
            {
                ShowLeftPanel(false);
                outlineFoldedForWelcome = true;
            }

            // The side folded the way a file with nothing for it folds it, back for the next file that has something
            if (right.Shown)
            {
                right.Show(false);
                valuesFoldedForFile = true;
            }

            return;
        }

        toolbar.Visible = true;
        if (outlineFoldedForWelcome)
        {
            outlineFoldedForWelcome = false;
            // Whatever the side shows now: the welcome folded it and the welcome going unfolds it. Only for the outline,
            // F7 on the welcome (the designer's side by then) left the side bar away with nothing saying it was
            if (!settings.SideBarHidden)
                ShowLeftPanel(true, feedback: false);
        }
        FoldValuesFor(document);
    }
}
