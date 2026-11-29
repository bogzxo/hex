using Horizon.Core.Threading;
using Horizon.UI.Components;

namespace Hex.Dawn;

// Work done off the editor's thread, every piece of it through one scheduler (the engine's WorkScheduler): reading the
// whole workspace, checking every file (F8), finding in files, looking for language servers, installing and updating
// them, asking GitHub. Checking every file and finding in files read and parsed every .hor on the editor's thread, a big
// workspace was Hex frozen for as long as that took. A piece of work known by a key runs once at a time (an update
// pressed twice is one update), says how far it got, and can be stopped. One that's asked to be seen has a card in the
// corner while it goes, a bar of how far it got and what it's doing, Cancel, and how it ended (Output when it wrote any),
// and the status bar says how many are going, a click for the list of them and stopping one.
internal sealed partial class DawnScene
{
    private readonly WorkScheduler work = new();

    // How many of InBackground's are going, until what they came to has been taken in
    private int workGoing;

    // The cards of the work that's seen and the status bar's count of it, the engine's
    private UIWorkCards workCards = null!;

    // Numbers the work of InBackground, which has no key of its own
    private int backgroundNumber;
    private const string QUIET_BACKGROUND = "background quiet ";

    // Work items whose redundant progress toast card was suppressed because HexActivityPill tracks them in the title bar.
    private readonly HashSet<WorkItem> pillTrackedWork = [];

    private bool SuppressWorkToast => !options.SelfTest && activityPill is not null;

    /// <summary>
    /// Something done on the pool that nothing waits for, what went wrong in it said in the log rather than lost with
    /// the task nobody looked at.
    /// </summary>
    internal static void OffThread(string what, Action run) => _ = Task.Run(() =>
    {
        try
        {
            run();
        }
        catch (Exception e)
        {
            Console.WriteLine($"[Hex] {what} went wrong off the editor's thread, {e.GetType().Name}: {e.Message}");
        }
    });

    /// <summary>The index handed the workspace's folders and set looking, so it's looking by the time it's searched.</summary>
    private HexCodeIndex WakeIndex()
    {
        harnessRoots = [.. WorkspaceRoots()];
        HexCodeIndex index = Harness;
        OffThread("the index's look", () => index.Look());
        return index;
    }

    /// <summary>Whether something is being done in the background right now.</summary>
    private bool Working => Volatile.Read(ref workGoing) > 0;

    /// <summary>
    /// Does something off the editor's thread and hands what it came to over on it. What the work reads of the editor
    /// it is given before it goes (a list of folders, a query), never reaches for while it runs.
    /// </summary>
    /// <param name="quiet">Whether it goes without saying so in the status bar, for what nobody asked for by name.</param>
    private void InBackground<T>(string doing, Func<T> work, Action<T> done, bool quiet = false)
    {
        Interlocked.Increment(ref workGoing);
        if (!quiet)
            Say(doing);

        T result = default!;
        string key = $"{(quiet ? QUIET_BACKGROUND : "background ")}{++backgroundNumber}";
        this.work.Start(key, doing, _ => result = work(), item =>
        {
            Interlocked.Decrement(ref workGoing);
            if (item.State == WorkState.Succeeded)
                done(result);
            else if (item.State == WorkState.Failed)
                Notify(Said("background.went_wrong", ("doing", doing), ("error", item.Error ?? string.Empty)), error: true);
        }, cancellable: false);
    }

    /// <summary>
    /// Starts a piece of work known by a key, or hands back the one of that key already going. <paramref name="seen"/>
    /// puts a card up for it while it goes (unless suppressed by the visible title-bar activity pill). <paramref name="done"/>
    /// on the editor's thread once it's over.
    /// </summary>
    private WorkItem StartWork(string key, string title, Func<WorkContext, Task> what, Action<WorkItem>? done = null, bool seen = true, bool cancellable = true)
    {
        bool showCard = seen && !SuppressWorkToast;
        WorkItem item = workCards.Start(key, title, what, done, showCard, cancellable);
        if (seen && !showCard)
            pillTrackedWork.Add(item);
        return item;
    }

    /// <summary>The work of a blocking call, on a thread of the pool from start to end.</summary>
    private WorkItem StartWork(string key, string title, Action<WorkContext> what, Action<WorkItem>? done = null, bool seen = true, bool cancellable = true)
    {
        bool showCard = seen && !SuppressWorkToast;
        WorkItem item = workCards.Start(key, title, what, done, showCard, cancellable);
        if (seen && !showCard)
            pillTrackedWork.Add(item);
        return item;
    }

    /// <summary>A piece of work that's going brought to notice again, its card back up (or put up, if it had none or was closed).</summary>
    private void RenewWork(WorkItem item)
    {
        if (SuppressWorkToast && pillTrackedWork.Contains(item))
        {
            if (!IsActivityPopoverOpen)
                ToggleActivityPopover();
            return;
        }

        workCards.Renew(item);
    }

    /// <summary>The cards of the work and the status bar's count of it, built with the rest of the status bar.</summary>
    private void BuildWorkItem()
    {
        work.Woken = Engine.WindowManager.Wake;

        // Work that went wrong turns the line under the title bar red, whether it had a card or not (a check for updates
        // has none). Pill-tracked items that fail still surface a persistent error notification with their output.
        work.Ended += item =>
        {
            bool trackedByPill = pillTrackedWork.Remove(item);
            if (item.State == WorkState.Failed && seenWork(item))
            {
                NoteWorkFailed();
                if (trackedByPill)
                {
                    string message = $"{item.Title} didn't work, {item.Error}";
                    if (item.Output.Count > 0)
                        Notify(message, error: true, ("Output", () => ShowWorkOutput(item)));
                    else
                        Notify(message, error: true);
                }
            }
        };
        workCards = new UIWorkCards(work, layout.Get<Notifications>("toasts"))
        {
            ShowOutput = ShowWorkOutput,
            Failed = text => Note(text, error: true),

            // Automatic discovery stays quiet; explicitly announced background work remains visible.
            Listed = item => !item.Key.StartsWith(QUIET_BACKGROUND, StringComparison.Ordinal)
        };
        workCards.AddTo(statusBar, chrome, Said("background.work_tip"));
    }

    /// <summary>What a piece of work wrote, in the output under the editor.</summary>
    private void ShowWorkOutput(WorkItem item)
    {
        Note(Said("background.output_title", ("title", item.Title)));
        foreach (string line in item.Output)
            Note("  " + line);
        ShowPanel(OUTPUT_PAGE);
    }

    /// <summary>Every tick, takes in whatever finished.</summary>
    private void TakeFinishedWork() => workCards.Update();
}
