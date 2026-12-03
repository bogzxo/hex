using System.Collections.Concurrent;
using System.Diagnostics;
using System.Numerics;

using Hex.Core;
using Hex.Core.Photos;
using Hex.Shell;

using Horizon.Core;
using Horizon.Engine;
using Horizon.Logging;
using Horizon.Rendering;
using Horizon.UI;
using Horizon.UI.Components;
using Horizon.UI.Skinning;

namespace Hex.Photos;

/// <summary>What Hex Photos was started with.</summary>
/// <param name="FirstFit">The size the first picture's first look was asked for before the window was there.</param>
internal sealed record PhotoOptions(string Picture, bool SelfTest = false, bool Exit = false, PhotoFit? FirstFit = null);

/// <summary>
/// Hex Photos' window: a title bar and the picture on a stage under it, the picture of the folder it's in walked with the
/// arrows. A picture comes up at the window's size first (decoded small, a JPEG by its own DCT), all of it after, and the
/// pictures either side are decoded ahead and kept as textures (<see cref="PhotoCache{TKey, TValue}"/>), so walking is a
/// texture swapped. Nothing of Dawn's: one compositor, one view, the settings file read and followed.
/// </summary>
internal sealed partial class PhotoScene : Scene
{
    private const string SKIN_DIRECTORY = "Assets/uix/flat/", SKIN_FILE = "skin.hor", SKIN_NAME = "flat";
    private const float TITLE_HEIGHT = 40.0f;

    // How much the textures kept may weigh, the shown picture whole and its neighbours at the window's size
    private const long TEXTURE_BUDGET = 768L * 1024 * 1024;

    // Neighbours decoded ahead, the way the walk is going and the way back
    private const int AHEAD = 2, BEHIND = 1;

    public override Camera ActiveCamera { get; protected set; }

    private readonly PhotoOptions options;
    private readonly Camera2D camera;
    private readonly UICompositor compositor;
    private readonly UIModule module;
    private readonly TitleBar title;
    private readonly PhotoRoom room;
    private readonly HexPictureView view;
    private readonly PhotoLoader loader;
    private readonly PhotoCache<string, PhotoTexture> textures;
    private PhotoTextures? gpu;

    private PhotoFolder? folder;
    // The folder read off the disk on the pool, arranged into the list on this thread
    private readonly ConcurrentQueue<(string Folder, List<string> Files)> scanned = new();
    private readonly Dictionary<string, string> problems = new(PhotoFolder.PathComparer);
    private readonly HashSet<string> wanted = new(PhotoFolder.PathComparer);

    // The picture on the stage and whether its zoom is still to be set (the view had no room yet)
    private string? shownPath;
    private bool zoomPending;
    private bool fullscreen;

    // A walk past either end nudges the picture and it springs back
    private float nudge;

    // When the picture shown was asked for, for the log line that says how long it took
    private long askedAt;
    private bool firstShown;

    public PhotoScene(PhotoOptions options, PhotoLoader loader, HexSettings settings, string settingsPath)
    {
        this.options = options;
        this.loader = loader;
        this.settings = settings;
        this.settingsPath = settingsPath;
        askedAt = Stopwatch.GetTimestamp();

        camera = AddEntity(new Camera2D(Engine.WindowManager.ViewportSize));
        ActiveCamera = camera;
        // The look's theme as the settings say it, which the resolved appearance agrees with unless the system's light or
        // dark says otherwise: the skin isn't read a second time on the first tick for the same theme
        string initialTheme = ThemeOf(settings);
        var initialAccent = HexSceneLook.ApplyInitialAccent(options.SelfTest);
        compositor = AddComponent(new UICompositor(camera, SKIN_DIRECTORY, SKIN_FILE, initialTheme));
        compositor.ResizesWindow = true;
        Horizon.Core.Diagnostics.StartupTrace.Mark("photos: compositor");
        BuildFrame(initialTheme, initialAccent);
        module = compositor.CreateModule();

        // The room under the title bar the picture has, its padding the bar (a view's own padding is its children's)
        room = module.AddComponent(new PhotoRoom { Fill = UIFill.Both, Padding = new UIEdges(0, TITLE_HEIGHT, 0, 0) });
        view = room.Add(new HexPictureView
        {
            Fill = UIFill.Both,
            ArrowsWalk = true,
            OnWalk = Walk,
            KeyFirst = Key,
            OnClose = Leave
        });
        title = module.AddComponent(new TitleBar
        {
            Anchor = Origin.TopLeft,
            Height = TITLE_HEIGHT,
            IconFile = HexIdentity.ICON,
            Title = "Hex Photos"
        });

        Horizon.Core.Diagnostics.StartupTrace.Mark("photos: title and stage");
        textures = new PhotoCache<string, PhotoTexture>(TEXTURE_BUDGET, texture => texture.Bytes, PhotoFolder.PathComparer)
        {
            Evicted = (_, texture) => Retire(texture)
        };

        BuildExtras();
        Horizon.Core.Diagnostics.StartupTrace.Mark("photos: strip and overlay");
        BuildLook();
        Horizon.Core.Diagnostics.StartupTrace.Mark("photos: look");
        loader.Ready = () => GameEngine.Instance?.WindowManager.Wake();
        Open(options.Picture);
    }

    /// <summary>Shows a picture and its folder, the folder read again from the disk in the background.</summary>
    private void Open(string picture)
    {
        string full = Path.GetFullPath(picture);
        string where = Path.GetDirectoryName(full) ?? full;
        folder = new PhotoFolder(where);
        folder.Arrange([full], full);
        askedAt = Stopwatch.GetTimestamp();
        opening = true;
        problems.Remove(full);
        PlaceChrome();
        Want();
        UpdateTitle();

        _ = Task.Run(() => scanned.Enqueue((where, PhotoFolder.Scan(where))));
    }

    /// <summary>Walks the folder, a nudge at either end.</summary>
    private void Walk(int step)
    {
        if (folder is null)
            return;

        bool moved = step switch
        {
            int.MinValue => folder.First(),
            int.MaxValue => folder.Last(),
            _ => folder.Step(step)
        };

        if (!moved)
        {
            nudge = step < 0 ? 28.0f : -28.0f;
            Engine.WindowManager.RequestSmooth();
            return;
        }

        Walked();
    }

    private static string Key(string path, PhotoQuality quality) => quality switch
    {
        PhotoQuality.Full => "full|" + path,
        PhotoQuality.Thumb => ThumbKey(path),
        _ => "fit|" + path
    };

    /// <summary>
    /// The quick first look, half the window's pixels each way: a JPEG decoder makes it by its own DCT at a half or a
    /// quarter, a fraction of a whole decode, and the whole picture replaces it a moment later. Neighbours too, the one
    /// walked to is decoded whole as it's shown.
    /// </summary>
    private PhotoFit WindowFit()
    {
        Vector2 size = Engine.WindowManager.ViewportSize;
        return QuickLook((int)size.X, (int)(size.Y - TITLE_HEIGHT), MaxSide);
    }

    /// <summary>The quick look for a room of this many pixels.</summary>
    internal static PhotoFit QuickLook(int width, int height, int maxSide) =>
        new(Math.Max(64, width / 2), Math.Max(64, height / 2), maxSide);

    private int MaxSide => Engine.WindowManager.Graphics is { } graphics ? (int)Math.Min(graphics.MaxTextureSize, 16384u) : 16384;

    // Decodes done and on their way to being textures, not to be asked for again meanwhile
    private readonly HashSet<string> uploading = new(PhotoFolder.PathComparer);

    // Whether a key has a texture, or one on its way
    private bool Had(string key) => textures.Contains(key) || uploading.Contains(key);

    /// <summary>
    /// Says to the loader what to decode now, in order: the picture shown as a quick look (unless it's had all of it
    /// already), all of it, then the neighbours whole, so a walk to one is a texture swapped. The textures of anything
    /// else are let go of, the cache's budget letting go of the neighbours of a folder of huge ones first.
    /// </summary>
    private void Want()
    {
        wanted.Clear();
        if (folder?.Current is not { } current)
        {
            loader.Clear();
            textures.Keep(_ => false);
            return;
        }

        List<PhotoJob> jobs = [];
        PhotoFit whole = PhotoFit.Whole(MaxSide);
        // The first picture's first look was asked for before there was a window, at the screen's size: the same job,
        // or it would be thrown away and decoded again for a few pixels' difference
        PhotoFit quick = !firstShown && options.FirstFit is { } first && PhotoFolder.PathComparer.Equals(current, Path.GetFullPath(options.Picture)) ? first : WindowFit();
        string currentFull = Key(current, PhotoQuality.Full), currentQuick = Key(current, PhotoQuality.Fit);
        wanted.Add(currentFull);
        wanted.Add(currentQuick);
        if (!problems.ContainsKey(current) && !Had(currentFull))
        {
            if (!Had(currentQuick))
                jobs.Add(new PhotoJob(current, PhotoQuality.Fit, quick));
            jobs.Add(new PhotoJob(current, PhotoQuality.Full, whole));
        }

        // Nothing but the picture asked for until it's up, its neighbours and the strip's pictures don't share the CPU with it
        bool up = !opening;
        foreach (int index in up ? folder.Around(AHEAD, BEHIND) : [])
        {
            string neighbour = folder.Files[index];
            string key = Key(neighbour, PhotoQuality.Full);
            wanted.Add(key);
            if (!problems.ContainsKey(neighbour) && !Had(key))
                jobs.Add(new PhotoJob(neighbour, PhotoQuality.Full, whole));
        }

        WantFrames(current, jobs);
        if (up)
            WantThumbs(jobs);
        loader.Want(jobs);
        // The quick look goes once its picture is had whole
        textures.Keep(key => wanted.Contains(key) && !(key.StartsWith("fit|", StringComparison.Ordinal) && textures.Contains("full|" + key[4..])));
    }

    public override void UpdateState(float dt)
    {
        // Lay out and draw in client pixels, including while the window is being resized.
        Vector2 viewport = Engine.WindowManager.ViewportSize;
        if (viewport.X > 0 && viewport.Y > 0 && camera.ViewSize != viewport)
            camera.ViewSize = viewport;

        gpu ??= new PhotoTextures(Engine.WindowManager);
        if (!firstTick)
            FirstTick();

        UpdateSettings();
        if (firstTick && !Asleep)
            UpdateLook();
        UpdateResident(dt);
        TakeScanned();
        TakeDecoded();
        TakeTextures();
        TakeMadeFrames();
        Show();
        ReleaseHeld();
        UpdateAnimation(dt);
        UpdateExtras(dt);
        UpdateNudge(dt);
        UpdateExit(dt);
        UpdateSelfTest(dt);
        if (!firstShown)
            Horizon.Core.Diagnostics.StartupTrace.Mark("photos: tick done, the UI's turn");
        base.UpdateState(dt);
    }

    private bool firstTick;

    private void FirstTick()
    {
        firstTick = true;
        view.Focus();
        Horizon.Core.Diagnostics.StartupTrace.Mark("photos: first tick");
        ApplyLook();
        Horizon.Core.Diagnostics.StartupTrace.Mark("photos: look applied");
        StartResident();
        if (options.SelfTest)
            StartSelfTest();
    }

    private void TakeScanned()
    {
        while (scanned.TryDequeue(out var scan))
        {
            if (folder is null || !PhotoFolder.PathComparer.Equals(folder.Folder, scan.Folder))
                continue;
            folder.Arrange(scan.Files);
            PlaceChrome();
            Want();
            UpdateTitle();
        }
    }

    private void TakeDecoded()
    {
        while (loader.TryTake(out PhotoResult? result))
        {
            PhotoJob job = result.Job;
            if (job.Quality == PhotoQuality.Frames)
            {
                TakeFrames(result);
                continue;
            }
            if (result.Decoded is not { } decoded)
            {
                // A small picture that couldn't be made is the strip's grey cell, the picture itself says why
                if (job.Quality == PhotoQuality.Thumb)
                    continue;
                problems[job.Path] = result.Problem ?? string.Empty;
                Log.Warning($"[Photos] {Path.GetFileName(job.Path)} couldn't be read, {result.Problem}");
                if (folder?.Current is { } current && PhotoFolder.PathComparer.Equals(current, job.Path))
                {
                    UpdateTitle();
                    BringUp();
                    if (opening)
                        Opened();
                }
                continue;
            }

            // A first look that came out whole is the whole picture, nothing more to decode for it
            if (job.Quality == PhotoQuality.Fit && decoded.Full)
                job = job with { Quality = PhotoQuality.Full };
            string key = Key(job.Path, job.Quality);
            if (!wanted.Contains(key) || !uploading.Add(key))
                continue;

            // Until the picture asked for is up, only its quick look goes to the GPU: the whole of it (a 12 MP texture and
            // its mipmaps) and the neighbours wait a tick, so the first frame with a picture comes as soon as it can
            bool first = folder?.Current is { } shownNext && PhotoFolder.PathComparer.Equals(shownNext, job.Path) && job.Quality == PhotoQuality.Fit;
            if (!first && !PhotoFolder.PathComparer.Equals(shownPath, folder?.Current) && (folder?.Current is not { } waiting || Had(Key(waiting, PhotoQuality.Fit))))
            {
                held.Add((job, decoded));
                continue;
            }
            gpu!.Upload(job, decoded, settings.PhotosSmooth);
        }
    }

    // Decodes held back until the picture asked for is up, see TakeDecoded
    private readonly List<(PhotoJob Job, PhotoDecoded Decoded)> held = [];

    /// <summary>The held decodes to the GPU once the picture asked for is up (or held ones nobody wants dropped).</summary>
    private void ReleaseHeld()
    {
        if (held.Count == 0 || !PhotoFolder.PathComparer.Equals(shownPath, folder?.Current) && folder?.Current is not null)
            return;
        foreach (var (job, decoded) in held)
        {
            if (wanted.Contains(Key(job.Path, job.Quality)))
                gpu!.Upload(job, decoded, settings.PhotosSmooth);
            else
                uploading.Remove(Key(job.Path, job.Quality));
        }
        held.Clear();
    }

    private void TakeTextures()
    {
        bool any = false;
        while (gpu!.Made.TryDequeue(out PhotoTexture? made))
        {
            string key = Key(made.Job.Path, made.Job.Quality);
            uploading.Remove(key);
            PhotoCache<string, PhotoTexture> into = made.Job.Quality == PhotoQuality.Thumb ? thumbs : textures;
            if (!wanted.Contains(key) || into.Contains(key))
            {
                Retire(made);
                continue;
            }
            into.Put(key, made);
            any = true;
        }
        if (any)
            Want();
    }

    /// <summary>The best texture there is of the picture walked to, on the stage, its zoom set the first time.</summary>
    private void Show()
    {
        if (folder?.Current is not { } current || Animating)
            return;

        if (!textures.TryGet(Key(current, PhotoQuality.Full), out PhotoTexture? best) && !textures.TryGet(Key(current, PhotoQuality.Fit), out best))
        {
            // A picture that can't be read leaves the stage empty, one still decoding leaves the last one up meanwhile
            if (problems.ContainsKey(current) && view.Picture is not null)
            {
                view.Picture = null;
                shownPath = current;
            }
            return;
        }

        if (ReferenceEquals(view.Picture, best.Texture))
            return;

        bool another = !PhotoFolder.PathComparer.Equals(shownPath, current);
        view.Picture = best.Texture;
        view.PictureScale = best.Scale;
        if (another)
        {
            shownPath = current;
            zoomPending = true;
            Shown(current, best);
        }
        Engine.WindowManager.NoteChange();
    }

    /// <summary>The zoom the settings start a picture at, once the view has its room.</summary>
    private void SetZoom()
    {
        if (!zoomPending || view.Bounds.IsEmpty)
            return;
        zoomPending = false;
        switch (settings.PhotosFit)
        {
            case "fill":
                view.Fit();
                view.Cover();
                break;
            case "actual":
                view.Fit();
                view.Actual();
                break;
            default:
                view.Fit();
                break;
        }
    }

    // A picture opened (from the command line or the pipe) and not up yet: nothing else is decoded or made a texture meanwhile
    private bool opening;

    /// <summary>
    /// The picture opened is up (or couldn't be read): what waited for it starts, the neighbours and the strip decoded,
    /// the folder followed, the settings file watched (once).
    /// </summary>
    private void Opened()
    {
        opening = false;
        if (folder is { } here && !PhotoFolder.PathComparer.Equals(watch.Folder, here.Folder))
            watch.Start(here.Folder);
        if (!settingsWatched)
        {
            settingsWatched = true;
            WatchSettings();
        }
        Want();
    }

    private bool settingsWatched;

    // A picture shown for the first time since it was asked for, how long that took in the log
    private void Shown(string path, PhotoTexture texture)
    {
        if (opening)
            Opened();
        double ms = Stopwatch.GetElapsedTime(askedAt).TotalMilliseconds;
        if (!firstShown)
        {
            firstShown = true;
            Horizon.Core.Diagnostics.StartupTrace.Mark("photos: first picture shown");
            using (var process = Process.GetCurrentProcess())
                Log.Info($"[Photos] The first picture is up {(DateTime.Now - process.StartTime).TotalMilliseconds:0} ms after Hex Photos started.");
            if (options.Exit && !options.SelfTest)
                exitIn = 0.5f;
        }
        Log.Info($"[Photos] {Path.GetFileName(path)} shown {ms:0} ms after it was asked for, {texture.Texture.Width}x{texture.Texture.Height} of {texture.Facts.Width}x{texture.Facts.Height}.");
        ShownAfter?.Invoke(path, ms);
        BringUp();
    }

    /// <summary>Told as each picture first shows, for the self test and the timing of opens.</summary>
    internal Action<string, double>? ShownAfter { get; set; }

    private void UpdateNudge(float dt)
    {
        SetZoom();
        if (nudge == 0.0f)
            return;
        nudge *= MathF.Exp(-dt * 14.0f);
        if (MathF.Abs(nudge) < 0.5f)
            nudge = 0.0f;
        view.VisualOffset = new Vector2(nudge, 0.0f);
        Engine.WindowManager.RequestSmooth();
    }

    private void UpdateTitle()
    {
        if (folder?.Current is not { } current)
        {
            title.Title = "Hex Photos";
            Engine.WindowManager.Title = "Hex Photos";
            return;
        }

        string name = Path.GetFileName(current);
        var (position, of) = folder.Place;
        string place = HexText.Get("photos_viewer.place", ("position", position.ToString()), ("count", of.ToString()));
        title.Title = problems.TryGetValue(current, out string? problem)
            ? HexText.Get("photos_viewer.not_read", ("name", name), ("problem", problem))
            : $"{name}   {place}";
        Engine.WindowManager.Title = $"{name} - Hex Photos";
    }

    // A texture let go of: off the stage first if it's on it, freed on the thread that draws a few frames later
    private void Retire(PhotoTexture texture)
    {
        if (ReferenceEquals(view.Picture, texture.Texture))
            view.Picture = null;
        gpu?.Free(texture.Texture);
    }

    /// <summary>The keys of a picture viewer that aren't the view's own (it zooms, looks round and walks).</summary>
    private bool Key(UIKeyPress press)
    {
        if (ActionKey(press))
            return true;

        switch (press.Key)
        {
            case Horizon.Input.Key.Escape:
                if (slideshowIn >= 0.0f)
                    StopSlideshow();
                else if (fullscreen)
                    SetFullscreen(false);
                else
                    Leave();
                return true;
            case Horizon.Input.Key.F11:
            case Horizon.Input.Key.Enter when !press.Control && !press.Alt:
                SetFullscreen(!fullscreen);
                return true;
            case Horizon.Input.Key.R when !press.Control:
                view.Turn(clockwise: !press.Shift);
                return true;
            default:
                return false;
        }
    }

    private void SetFullscreen(bool on)
    {
        fullscreen = on;
        Engine.WindowManager.Apply(Engine.WindowManager.Display with { Fullscreen = on });
        PlaceChrome();
        // Full screen the stage is black whatever the material (StageColor)
        DressChrome();
    }

    /// <summary>The window closed, which puts Hex Photos to sleep when it stays running, see PhotoScene.Resident.</summary>
    private void Leave() => Engine.WindowManager.Close();

    // The theme of the editor's look, the flat skin's light or dark one as the settings and the system say
    private static string ThemeOf(HexSettings settings)
    {
        var (skin, family) = HexSettings.SkinAndFamily(settings.Theme);
        bool light = settings.ThemeMode == "light"
            || settings.ThemeMode == "system" && Horizon.Platform.PlatformAppearance.IsSupported && !Horizon.Platform.PlatformAppearance.IsDark;
        string theme = (skin == HexSettings.USUAL_SKIN ? HexSettings.VariantOf(family, light) : null) ?? family;
        UISkinChoice? flat = UISkins.Find(SKIN_NAME);
        return flat is not null && flat.Has(theme) ? theme : flat?.UsualTheme ?? theme;
    }
}
