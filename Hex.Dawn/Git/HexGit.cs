using Hex.Core.Git;

namespace Hex.Dawn;

// Git in the editor. Which repositories the workspace and the open files are in, what git thinks of every file in them,
// kept up as files change, as git itself changes (a commit or a switch typed in the terminal moves HEAD and the index,
// which the workspace's watching leaves out), and as files are saved. Everything git is asked goes on in the
// background, one ask per repository at a time, and the answers come back on the editor's thread where the explorer,
// the tabs, the gutter and the status bar read them.
internal sealed partial class HexGit
{
    // How long after the last change before git is asked again, a build writing a hundred files is one look
    private const float SETTLE = 0.4f;

    // How often HEAD and the index are looked at for git having moved, a stat or two each.
    // Backs off when focused and quiet for a while, and further when the window is in the background.
    private const float LOOK_ACTIVE = 1.0f;
    private const float LOOK_IDLE = 3.0f;
    private const float LOOK_UNFOCUSED = 8.0f;
    private const int IDLE_AFTER_LOOKS = 15;
    private const int NO_REPO_IDLE_LOOKS = IDLE_AFTER_LOOKS + 6;

    private readonly DawnContext context;

    // Every repository found, by its root, and the ones paths were found to be in, null for none
    private readonly Dictionary<string, Repository> repositories = new(PlatformPaths.Comparer);
    private readonly Dictionary<string, Repository?> foundFor = new(PlatformPaths.Comparer);
    private readonly Dictionary<string, Repository?> foundForPath = new(PlatformPaths.Comparer);

    private float lookIn;
    private int unchangedLooks;
    private bool wasFocused = true;
    private bool probingMoves;
    private long moveProbeGeneration;

    private static bool IsWindowFocused =>
        Horizon.Engine.GameEngine.Instance?.WindowManager is not { IsFocused: false };

    /// <summary>Raised on the editor's thread when what git thinks of anything changed, for whatever shows it to draw again.</summary>
    public event Action? Changed;

    /// <summary>Goes up every time git says something new about any repository, for whatever only wants to look again then.</summary>
    public int Version { get; private set; }

    public HexGit(DawnContext context)
    {
        this.context = context;
        GitProcess.SetEnabled(context.Settings.Values.GitEnabled);
        FollowDocuments();
        FollowForBlame();
        BuildSourceControl();
        BuildSync();
        BuildStash();
        BuildMerge();
        BuildActive();
        if (Enabled)
            StartFollowing();
    }

    public bool Enabled => GitProcess.Enabled;
    public bool Available => Enabled && GitProcess.InstalledNow == true;

    private void StartFollowing()
    {
        context.Workspace.FilesChanged += WorkspaceFilesChanged;
        _ = GitProcess.InstalledNow;
    }

    private void WorkspaceFilesChanged(IReadOnlyList<(string Path, LanguageServerFileChange Change)> files)
    {
        lookIn = 0.0f;
        unchangedLooks = 0;
        foreach (var (path, change) in files)
        {
            RepositoryOf(path)?.Dirty();
            LookDownAfter(path, change);
        }
    }

    internal void ApplyEnabled()
    {
        bool enable = context.Settings.Values.GitEnabled;
        if (Enabled == enable)
            return;

        GitProcess.SetEnabled(enable);
        lookIn = 0.0f;
        unchangedLooks = 0;
        if (enable)
            StartFollowing();
        else
        {
            probingMoves = false;
            moveProbeGeneration++;
            context.Workspace.FilesChanged -= WorkspaceFilesChanged;
            StopLookingDown();
            foreach (Repository repository in repositories.Values)
                repository.Gone = true;
            repositories.Clear();
            foundFor.Clear();
            foundForPath.Clear();
            wouldBe.Clear();
            listed.Clear();
            listedDirty = true;
            chosen = null;
            followed = null;

            foreach (HexDocument document in tracked.Keys)
            {
                document.Editor.LineChanges = [];
                document.Editor.OnChangePressed = null;
            }
            tracked.Clear();
            foreach (HexDocument document in blamed.Keys)
                document.Editor.LineNote = null;
            blamed.Clear();
        }

        FollowOperation();
        Version++;
        Changed?.Invoke();
        context.Redraw();
    }

    /// <summary>The repository a file or a folder is in, null for none.</summary>
    public GitRepository? RepositoryFor(string path) => RepositoryOf(path)?.Git;

    /// <summary>What git last said about the repository a path is in, null for none or nothing said yet.</summary>
    public GitStatus? StatusFor(string path) => RepositoryOf(path)?.Status;

    /// <summary>What git thinks of a file, None for as committed or not in a repository.</summary>
    public GitFileState StateOf(string path) => StatusFor(path)?.StateOf(path) ?? default;

    /// <summary>The colour a folder takes from what's in it.</summary>
    public GitChange FolderChange(string folder) => StatusFor(folder)?.FolderChange(folder) ?? GitChange.None;

    /// <summary>Has git asked again about every repository, and every folder that had none looked at again for one.</summary>
    public void RefreshAll()
    {
        if (!Enabled)
            return;
        lookIn = 0.0f;
        unchangedLooks = 0;
        moveProbeGeneration++;
        ForgetNone();
        LookDown(again: true);
        foreach (Repository repository in repositories.Values)
            repository.Dirty(now: true);
    }

    /// <summary>Has git asked again about the repository a path is in, after something Hex did to it (a save, a commit).</summary>
    public void Refresh(string path)
    {
        lookIn = 0.0f;
        unchangedLooks = 0;
        RepositoryOf(path)?.Dirty(now: true);
    }

    /// <summary>Every tick, the repositories that changed asked about again once things settle, and git looked at for having moved.</summary>
    public void Update(float dt)
    {
        if (!Available)
            return;

        // The file on screen in another repository makes that one the active one, a look only when the file changed
        FollowOpenFile();
        UpdateLookDown(dt);

        // Returning focus from an external terminal checks git immediately rather than waiting out the background interval
        bool focused = IsWindowFocused;
        if (focused && !wasFocused)
        {
            lookIn = 0.0f;
            unchangedLooks = 0;
        }
        wasFocused = focused;

        if (!probingMoves && (lookIn -= dt) <= 0.0f)
        {
            LookDown();

            IReadOnlyList<string> roots = context.Workspace.Roots;
            List<string>? uncachedRoots = null;
            for (int i = 0; i < roots.Count; i++)
            {
                string rootPath = roots[i];
                if (!foundForPath.ContainsKey(rootPath))
                    (uncachedRoots ??= []).Add(rootPath);
            }

            StartMoveProbe(focused, uncachedRoots);

            // The file on screen can be in another repository now, whose merge or rebase the menu follows
            FollowOperation();
        }

        foreach (Repository repository in repositories.Values)
            repository.Update(dt);

        UpdateChanges(dt);
        UpdateBlame(dt);
        GitProcess.Account = context.Settings.Values.GitAccount;
        UpdateSync(dt);
    }

    private const int PATHS_KEPT = 4096;

    // The repository of a path, looked for once per folder
    private Repository? RepositoryOf(string path)
    {
        if (!Available || string.IsNullOrEmpty(path))
            return null;

        // Asked every tick for the file on screen, so a path asked before is answered without touching the disk
        if (foundForPath.TryGetValue(path, out Repository? asked))
            return asked;

        // Every path ever asked about was kept for the whole run, the explorer asks of every row it shows. The folders'
        // answers stay, so what's let go of is found again without touching the disk
        if (foundForPath.Count >= PATHS_KEPT)
            foundForPath.Clear();

        string folder = Directory.Exists(path) ? Path.GetFullPath(path) : Path.GetDirectoryName(Path.GetFullPath(path)) ?? path;
        if (foundFor.TryGetValue(folder, out Repository? known))
        {
            foundForPath[path] = known;
            return known;
        }

        Repository? found = null;
        if (GitRepository.Find(folder) is { } git)
        {
            if (!repositories.TryGetValue(git.Root, out found))
            {
                found = new Repository(this, git);
                repositories[git.Root] = found;
                listedDirty = true;

                // Where git was as it's found, so a commit made before the first look still counts as a move
                found.LookForMoves();
            }
        }

        if (found is null)
            NoteNone(folder);
        else
            wouldBe.Remove(folder);

        foundFor[folder] = found;
        foundForPath[path] = found;
        return found;
    }
}
