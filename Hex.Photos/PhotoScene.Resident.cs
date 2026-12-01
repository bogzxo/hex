using System.Collections.Concurrent;
using System.IO.Pipes;

using Hex.Core;
using Hex.Core.Photos;
using Hex.Shell;

using Horizon.Engine;
using Horizon.Logging;

namespace Hex.Photos;

// Hex Photos staying running between pictures, when Hex's persistent_process setting says the program stays running:
// the window's x puts it to sleep (window hidden, textures and decodes let go of, the memory given back, see
// WindowManager.Sleep) and the next picture opened from Explorer comes down its pipe (horizon-hex-photos-<user>, its own,
// never Dawn's) and shows in the window it already has, the device and the code warm. The setting turned off while it
// sleeps and it leaves. Only the Hex Photos that has the pipe sleeps, one started with --window closes for real.
internal sealed partial class PhotoScene
{
    // How long a sleep waits for the textures to be freed on the thread that draws before it sleeps anyway
    private const float SLEEP_WAIT = 1.0f;

    private readonly ConcurrentQueue<string> heard = new();
    private readonly CancellationTokenSource listening = new();
    private volatile bool pipeOwned, persistent, quitting, sleepAsked;
    private bool asleep, falling, bringPending;
    private float fallingFor;

    /// <summary>Whether Hex Photos is asleep, its window hidden and nothing on it.</summary>
    internal bool Asleep => asleep;

    // The setting, or HEX_PERSISTENT=1 the way Dawn takes it, for trying a Hex that stays running without changing it
    private bool StaysRunning => Stays(settings.PersistentProcess, settings.ModulePhotos, System.Environment.GetEnvironmentVariable("HEX_PERSISTENT"));

    /// <summary>
    /// Whether Hex Photos sleeps rather than leaves when its window closes: Hex stays running (the setting, or
    /// HEX_PERSISTENT=1) and the Photos module is on. The module switched off, an asleep one leaves at once and a shown one
    /// leaves as its window closes, so no new picture comes to it after.
    /// </summary>
    internal static bool Stays(bool persistentProcess, bool modulePhotos, string? persistentVariable) =>
        modulePhotos && (persistentProcess || persistentVariable == "1");

    private void StartResident()
    {
        persistent = StaysRunning;
        if (options.SelfTest || !HexHost.Pipes)
            return;

        new Thread(() => HexInstance.Serve(PhotoLaunch.Pipe, line =>
        {
            heard.Enqueue(line);
            GameEngine.Instance?.WindowManager.Wake();
        }, listening.Token, () => pipeOwned = true, PipeOptions.Asynchronous))
        { IsBackground = true, Name = "Hex Photos pipe" }.Start();

        Engine.WindowManager.CloseRequested = MayClose;
    }

    // On the window's thread: the x sleeps when Hex stays running and this is the Hex Photos others find
    private bool MayClose()
    {
        if (quitting || !pipeOwned || !persistent)
            return true;
        sleepAsked = true;
        GameEngine.Instance?.WindowManager.Wake();
        return false;
    }

    private void UpdateResident(float dt)
    {
        while (heard.TryDequeue(out string? line))
        {
            if (PhotoLaunch.PictureOf(line) is { } picture)
            {
                Wake();
                Open(picture);
                bringPending = true;
            }
            else if (line == PhotoLaunch.SHOW && !asleep)
            {
                Engine.WindowManager.BringToFront();
            }
        }

        if (sleepAsked)
        {
            sleepAsked = false;
            FallAsleep();
        }

        if (falling)
        {
            fallingFor += dt;
            if (gpu is { Retiring: 0 } || fallingFor >= SLEEP_WAIT)
            {
                falling = false;
                asleep = true;
                Log.Info("[Photos] Asleep until the next picture.");
                Engine.WindowManager.Sleep();
            }
            else
            {
                Engine.WindowManager.RequestTickIn(1.0f / 60.0f);
            }
        }
    }

    /// <summary>The window away and everything of the pictures let go of, then sleep once the textures are freed.</summary>
    private void FallAsleep()
    {
        Engine.WindowManager.Hide();
        StopSlideshow();
        StopAnimation();
        framesTried.Clear();
        if (fullscreen)
            SetFullscreen(false);
        loader.Clear();
        view.Picture = null;
        textures.Clear();
        thumbs.Clear();
        watch.Stop();
        overlay.Lines = [];
        infoFor = null;
        folder = null;
        shownPath = null;
        problems.Clear();
        wanted.Clear();
        uploading.Clear();
        held.Clear();
        nudge = 0.0f;
        view.VisualOffset = default;
        falling = true;
        fallingFor = 0.0f;
        bringPending = false;
    }

    private void Wake()
    {
        falling = false;
        if (!asleep)
            return;
        asleep = false;
        Engine.WindowManager.Resume();
    }

    /// <summary>The window in front once the picture asked for is on it (a woken Hex Photos shows nothing before that).</summary>
    private void BringUp()
    {
        if (!bringPending)
            return;
        bringPending = false;
        Engine.WindowManager.BringToFront();
    }

    /// <summary>The settings read again: persistent_process turned off while asleep, and Hex Photos leaves.</summary>
    private void SettingsChanged(HexSettings was)
    {
        persistent = StaysRunning;
        if (was.PhotosFilmstrip != settings.PhotosFilmstrip)
        {
            PlaceChrome();
            Want();
        }
        if (was.PhotosInfo != settings.PhotosInfo)
        {
            infoShown = settings.PhotosInfo;
            infoFor = null;
        }
        if (!persistent && (asleep || falling))
        {
            Log.Info(settings.ModulePhotos ? "[Photos] Hex no longer stays running, leaving." : "[Photos] The Photos module is off, leaving.");
            quitting = true;
            Wake();
            Engine.WindowManager.Close();
        }
    }

    // --exit: leaves this long after the first picture is shown, for timing a start
    private float exitIn = -1.0f;

    private void UpdateExit(float dt)
    {
        if (exitIn < 0.0f)
            return;
        exitIn -= dt;
        if (exitIn > 0.0f)
        {
            Engine.WindowManager.RequestTickIn(exitIn);
            return;
        }
        exitIn = -1.0f;
        quitting = true;
        Engine.WindowManager.Close();
    }

    /// <summary>Everything let go of as the program ends: the pipe, the decodes, the textures' hook.</summary>
    internal void Stop()
    {
        listening.Cancel();
        settingsWatch.Dispose();
        StopExtras();
        StopLook();
        loader.Clear();
        gpu?.Dispose();
    }
}
