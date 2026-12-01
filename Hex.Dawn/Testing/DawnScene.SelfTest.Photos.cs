using System.Diagnostics;

namespace Hex.Dawn;

// The self test of Hex Photos, which is a program of its own: started the way Explorer starts it (Hex --photo), a window
// of its own and its own test (Hex.Photos' PhotoScene.SelfTest: opens, fits, walks, zooms, turns, says what the picture
// is, deletes to a bin of the test's own), its checks read back off its output and its exit code.
internal sealed partial class DawnScene
{
    private void TestPhotos(HexPointerScript test)
    {
        Process? photos = null;
        var said = new System.Collections.Concurrent.ConcurrentQueue<string>();

        test.Run(() =>
        {
            if (System.Environment.ProcessPath is not { } exe)
                return;
            var start = new ProcessStartInfo(exe)
            {
                UseShellExecute = false,
                RedirectStandardOutput = true,
                CreateNoWindow = true
            };
            // The picture is made by the test itself, in a folder of its own, this one only says it's a picture
            foreach (string argument in (string[])["--photo", Path.Combine(Path.GetTempPath(), "selftest.png"), "--window", "--selftest", "--exit", "--size", "1100x720"])
                start.ArgumentList.Add(argument);
            start.Environment["HEX_PHOTOS_PIPE"] = "hex-photos-selftest-" + System.Environment.ProcessId;
            photos = Process.Start(start);
            if (photos is not null)
            {
                photos.OutputDataReceived += (_, line) =>
                {
                    if (line.Data is { } text && text.StartsWith("[Photos selftest]", StringComparison.Ordinal))
                        said.Enqueue(text);
                };
                photos.BeginOutputReadLine();
            }
        });
        test.WaitFor(() => photos is null || photos.HasExited, 60.0f);
        test.Check("photos: Hex Photos ran its own test and every check of it passed", () =>
        {
            foreach (string line in said)
                Console.WriteLine("  " + line);
            return photos is { HasExited: true, ExitCode: 0 } && said.Any(line => line.Contains(" passed", StringComparison.Ordinal))
                && !said.Any(line => line.Contains("FAIL", StringComparison.Ordinal));
        });
        test.Run(() =>
        {
            if (photos is { HasExited: false })
                photos.Kill();
            photos?.Dispose();
        });
    }
}
