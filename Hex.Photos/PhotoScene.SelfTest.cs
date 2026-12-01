using Hex.Core.Photos;

using Horizon.Graphics;
using Horizon.Logging;

namespace Hex.Photos;

// Hex Photos testing itself (Hex --photo x --selftest --exit, which Dawn's "photos" suite starts): three pictures made in a
// folder of the test's own, opened, fitted, walked, zoomed, turned, its information shown, and one deleted, to a bin of
// the test's own rather than the recycle bin. Each check said on the console and in photos.log, the exit code 1 if any
// failed.
internal sealed partial class PhotoScene
{
    /// <summary>What a delete does with the file, the recycle bin, or the self test's own folder.</summary>
    internal Action<string> Discard { get; set; } = Hex.Core.HexTrash.Discard;

    private sealed record Step(string Name, Action Act, Func<bool> Done, Func<bool> Check);

    private readonly List<Step> steps = [];
    private int stepAt = -1;
    private float stepFor;
    private int failures;
    private string testFolder = string.Empty;

    /// <summary>The pictures the test works on, made before the scene opens the first of them.</summary>
    internal static string MakeTestFolder()
    {
        string folder = Path.Combine(Path.GetTempPath(), "hex-photos-selftest-" + Environment.ProcessId);
        if (Directory.Exists(folder))
            Directory.Delete(folder, recursive: true);
        Directory.CreateDirectory(Path.Combine(folder, "bin"));
        string[] colours = ["a", "b", "c"];
        for (int i = 0; i < colours.Length; i++)
        {
            byte[] pixels = new byte[400 * 300 * 4];
            for (int p = 0; p < pixels.Length; p += 4)
            {
                pixels[p] = (byte)(i == 0 ? 220 : 30);
                pixels[p + 1] = (byte)(i == 1 ? 200 : 40);
                pixels[p + 2] = (byte)(i == 2 ? 230 : 50);
                pixels[p + 3] = 255;
            }
            ImageFile.SavePng(Path.Combine(folder, $"photo{i + 1}.png"), pixels, 400, 300);
        }
        return folder;
    }

    private void StartSelfTest()
    {
        testFolder = Path.GetDirectoryName(Path.GetFullPath(options.Picture))!;
        string bin = Path.Combine(testFolder, "bin");
        Discard = path => File.Move(path, Path.Combine(bin, Path.GetFileName(path)));
        float fitted = 0;

        steps.AddRange(
        [
            new("opens the picture, fitted", () => { }, () => view.Picture is { IsValid: true },
                () => folder?.Current?.EndsWith("photo1.png", StringComparison.Ordinal) == true && view.Shown > 0 && !view.Bounds.IsEmpty),
            new("reads the folder in order", () => { }, () => folder?.Count == 3,
                () => folder!.Files.Select(Path.GetFileName).SequenceEqual(["photo1.png", "photo2.png", "photo3.png"])),
            new("stops at the first, nudged", () => Walk(-1), () => true, () => folder!.Index == 0 && nudge != 0),
            new("walks to the next", () => Walk(1), () => PhotoFolder.PathComparer.Equals(shownPath, folder!.Current), () => folder!.Index == 1 && view.Picture is { IsValid: true }),
            new("zooms by the view", () => { fitted = view.Shown; view.ZoomBy(2.0f); }, () => true, () => MathF.Abs(view.Shown - fitted * 2.0f) < 0.01f),
            new("turns the view, the file as it was", () => view.Turn(clockwise: true), () => true, () => MathF.Abs(MathF.Abs(view.RotationRadians) - MathF.PI / 2) < 0.01f),
            new("says what the picture is", () => { if (!infoShown) ToggleInfo(); }, () => overlay.Lines.Count > 0,
                () => overlay.Lines[0] == "photo2.png" && overlay.Lines.Any(line => line.Contains("400 × 300", StringComparison.Ordinal))),
            new("deletes to the bin and shows the next", () => DeleteNow(folder!.Current!), () => PhotoFolder.PathComparer.Equals(shownPath, folder!.Current),
                () => File.Exists(Path.Combine(bin, "photo2.png")) && folder!.Count == 2 && folder.Current!.EndsWith("photo3.png", StringComparison.Ordinal)),
            new("strip and title follow", () => { }, () => true, () => strip.Count == 2 && title.Title.Contains("photo3.png", StringComparison.Ordinal))
        ]);
        stepAt = 0;
        stepFor = 0;
        steps[0].Act();
    }

    private void UpdateSelfTest(float dt)
    {
        if (stepAt < 0 || stepAt >= steps.Count)
            return;

        Step step = steps[stepAt];
        stepFor += dt;
        bool done = step.Done();
        if (!done && stepFor < 8.0f)
        {
            Engine.WindowManager.RequestTickIn(0.05f);
            return;
        }

        bool passed = done && Passes(step.Check);
        if (!passed)
            failures++;
        string line = $"[Photos selftest] {(passed ? "pass" : "FAIL")}: {step.Name}";
        Console.WriteLine(line);
        Log.Info(line);

        stepAt++;
        stepFor = 0;
        if (stepAt < steps.Count)
        {
            steps[stepAt].Act();
            Engine.WindowManager.RequestTickIn(0.05f);
            return;
        }

        string summary = $"[Photos selftest] {steps.Count - failures} of {steps.Count} passed";
        Console.WriteLine(summary);
        Log.Info(summary);
        Environment.ExitCode = failures == 0 ? 0 : 1;
        try
        {
            Directory.Delete(testFolder, recursive: true);
        }
        catch (Exception e) when (e is IOException or UnauthorizedAccessException)
        {
        }
        if (options.Exit)
        {
            quitting = true;
            Engine.WindowManager.Close();
        }
    }

    private static bool Passes(Func<bool> check)
    {
        try
        {
            return check();
        }
        catch (Exception)
        {
            return false;
        }
    }
}
