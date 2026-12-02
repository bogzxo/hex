using System.Diagnostics;
using System.Numerics;
using System.Runtime.InteropServices;

using Horizon.Core;
using Horizon.Graphics;
using Horizon.Platform;
using Horizon.UI;
using Horizon.UI.Components;
using Horizon.UI.Drawing;
using Horizon.UI.Skinning;

namespace Hex.Dawn;

// The window maximised and fullscreen: its rectangle and what DWM draws of it inside the screen it's on. Maximised,
// Windows made it bigger than the screen by its sizing frame on every side, 8 pixels of it on the monitor next door.
internal sealed partial class DawnScene
{
    private void TestWindowBounds(HexPointerScript test)
    {
        if (!OperatingSystem.IsWindows())
        {
            test.Run(() => Console.WriteLine("[Hex self-test] window-bounds skipped: Windows only."));
            return;
        }

        WindowManager manager = Engine.WindowManager;
        DisplaySettings before = manager.Display;
        bool wasMaximized = false;
        UIModule? pattern = null;

        void CheckPixels(string state)
        {
            Task<ImagePixels>? capture = null;
            test.Run(() => capture = Engine.CapturePixels());
            test.WaitFor(() => capture?.IsCompleted == true, 5.0f);
            test.Check($"window-bounds: {state}, a client-size back buffer draws one-pixel lines sharply", () =>
            {
                if (capture is not { IsCompletedSuccessfully: true } || WindowBoundsProbe.Read() is not { } seen)
                    return false;

                ImagePixels frame = capture.Result;
                Vector2 client = new(seen.Client.Right - seen.Client.Left, seen.Client.Bottom - seen.Client.Top);
                Vector2 target = manager.Graphics?.WindowTargetSize ?? Vector2.Zero;
                Console.WriteLine($"[Hex self-test]   window-bounds {state}: client {client}, target {target}, frame {frame.Width}x{frame.Height}");
                return client == target && client == new Vector2(frame.Width, frame.Height) && WindowBoundsPattern.IsSharp(frame);
            });
        }

        test.Run(() =>
        {
            pattern = compositor.CreateModule();
            pattern.AddComponent(new WindowBoundsPattern { Fill = UIFill.Both });
            wasMaximized = manager.Host.Window?.IsMaximized == true;
            WindowBoundsProbe.Say("before");
            if (!wasMaximized)
                manager.Host.Window?.ToggleMaximized();
        });
        test.WaitFor(() => manager.Host.Window?.IsMaximized == true, 5.0f);
        test.Settle(0.5f);
        test.Check("window-bounds: maximised, the HWND, client and DWM bounds fit the work area", () =>
            WindowBoundsProbe.Read() is { } seen && WindowBoundsProbe.Say("maximised", seen) && seen.Zoomed
            && seen.Window == seen.Work && seen.Shown == seen.Work && seen.Drawn == seen.Work && seen.Client == seen.Work);
        CheckPixels("maximised");

        // Fullscreen from a window that isn't maximised, the way F11 takes one
        test.Run(() =>
        {
            if (manager.Host.Window?.IsMaximized == true)
                manager.Host.Window.ToggleMaximized();
        });
        test.WaitFor(() => manager.Host.Window?.IsMaximized == false, 5.0f);
        test.Settle(0.5f);
        CheckPixels("restored");
        CheckFullscreen("restored");

        test.Run(() => manager.Host.Window?.ToggleMaximized());
        test.WaitFor(() => manager.Host.Window?.IsMaximized == true, 5.0f);
        test.Settle(0.5f);
        CheckFullscreen("maximised");
        test.Run(() =>
        {
            if (pattern is not null)
                compositor.RemoveModule(pattern);
            if (manager.Host.Window?.IsMaximized != wasMaximized)
                manager.Host.Window?.ToggleMaximized();
            manager.Apply(before);
        });
        test.Wait();

        void CheckFullscreen(string state)
        {
            WindowBoundsProbe.Seen? source = null;
            test.Run(() =>
            {
                source = WindowBoundsProbe.Read();
                WindowBoundsProbe.Say($"before fullscreen from {state}", source);
                manager.Apply(before with { Fullscreen = true });
            });
            test.WaitFor(() => manager.Host.Window?.IsFullscreen == true, 5.0f);
            test.Settle(0.6f);
            test.Check($"window-bounds: fullscreen from {state} fills its source monitor in physical pixels", () =>
                source is { } from && WindowBoundsProbe.Read() is { } seen && WindowBoundsProbe.Say($"fullscreen from {state}", seen)
                && seen.Monitor == from.Monitor && seen.Window == from.Monitor && seen.Client == from.Monitor
                && seen.Shown == from.Monitor && Within(seen.Drawn, from.Monitor) && seen.Dpi == from.Dpi);

            test.Run(() => manager.Apply(before with { Fullscreen = false }));
            test.WaitFor(() => manager.Host.Window?.IsFullscreen == false, 5.0f);
            test.Settle(0.4f);
            test.Check($"window-bounds: exiting fullscreen restores {state} placement", () =>
                source is { } from && WindowBoundsProbe.Read() is { } seen && WindowBoundsProbe.Say($"after fullscreen from {state}", seen)
                && seen.Zoomed == from.Zoomed && seen.Window == from.Window && seen.Client == from.Client && seen.Dpi == from.Dpi);
        }

        static bool Within(WindowBoundsProbe.Box inner, WindowBoundsProbe.Box outer) =>
            inner.Left >= outer.Left && inner.Top >= outer.Top && inner.Right <= outer.Right && inner.Bottom <= outer.Bottom;
    }

    private sealed class WindowBoundsPattern : UIComponent
    {
        private const int Left = 80, Top = 96, Width = 32;

        protected override Vector2 Measure(UISkin skin) => Vector2.Zero;

        protected override void Paint(UIDrawList list)
        {
            float pixel = 1.0f / (Module?.UnitScale ?? 1.0f);
            Vector2 start = new(Bounds.Min.X + Left * pixel, Bounds.Max.Y - (Top + 8) * pixel);
            for (int column = 0; column < Width; column++)
            {
                Vector2 min = start + new Vector2(column * pixel, 0);
                Vector4 color = (column & 1) == 0 ? new Vector4(0, 0, 0, 1) : Vector4.One;
                list.Rect(new UIRect(min, min + new Vector2(pixel, 8 * pixel)), color);
            }
        }

        public static bool IsSharp(ImagePixels frame)
        {
            if (frame.Width < Left + Width || frame.Height < Top + 8)
                return false;

            for (int column = 0; column < Width; column++)
            {
                int at = ((Top + 4) * frame.Width + Left + column) * 4;
                bool white = (column & 1) != 0;
                for (int channel = 0; channel < 3; channel++)
                {
                    int value = frame.Pixels[at + channel];
                    if (white ? value < 250 : value > 5)
                        return false;
                }
            }

            return true;
        }
    }

    /// <summary>The window's rectangle, what DWM draws of it and its screen, in physical pixels, read from Windows.</summary>
    private static class WindowBoundsProbe
    {
        [StructLayout(LayoutKind.Sequential)]
        public record struct Box(int Left, int Top, int Right, int Bottom)
        {
            public override string ToString() => $"[{Left},{Top},{Right},{Bottom}] {Right - Left}x{Bottom - Top}";
        }

        /// <param name="Shown">What's shown of the window: its region on the screen, the whole window with none.</param>
        public readonly record struct Seen(bool Zoomed, Box Window, Box Drawn, Box Client, Box Shown, Box Monitor, Box Work, uint Dpi);

        [StructLayout(LayoutKind.Sequential)]
        private struct MonitorInfo
        {
            public int Size;
            public Box Monitor, Work;
            public uint Flags;
        }

        public static Seen? Read()
        {
            nint window = Process.GetCurrentProcess().MainWindowHandle;
            if (window == 0 || !GetWindowRect(window, out Box rect))
                return null;
            DwmGetWindowAttribute(window, 9, out Box drawn, Marshal.SizeOf<Box>());
            GetClientRect(window, out Box client);
            var origin = new Point();
            ClientToScreen(window, ref origin);
            var info = new MonitorInfo { Size = Marshal.SizeOf<MonitorInfo>() };
            GetMonitorInfo(MonitorFromWindow(window, 2), ref info);
            // The region, in the window's own coordinates; none (ERROR, 0) is the whole window
            Box shown = GetWindowRgnBox(window, out Box box) is 2 or 3
                ? new Box(rect.Left + box.Left, rect.Top + box.Top, rect.Left + box.Right, rect.Top + box.Bottom)
                : rect;

            return new Seen(IsZoomed(window), rect, drawn, client with { Left = origin.X, Top = origin.Y, Right = origin.X + client.Right, Bottom = origin.Y + client.Bottom },
                shown, info.Monitor, info.Work, GetDpiForWindow(window));
        }

        public static bool Say(string state, Seen? seen = null)
        {
            if ((seen ?? Read()) is { } now)
                Console.WriteLine($"[Hex self-test]   window-bounds {state}: zoomed {now.Zoomed} dpi {now.Dpi} window {now.Window} shown {now.Shown} drawn {now.Drawn} client {now.Client} monitor {now.Monitor} work {now.Work}");
            return true;
        }

        [DllImport("user32.dll")]
        private static extern int GetWindowRgnBox(nint window, out Box box);


        [StructLayout(LayoutKind.Sequential)]
        private struct Point
        {
            public int X, Y;
        }

        [DllImport("user32.dll")]
        private static extern bool GetWindowRect(nint window, out Box rect);

        [DllImport("user32.dll")]
        private static extern bool GetClientRect(nint window, out Box rect);

        [DllImport("user32.dll")]
        private static extern bool ClientToScreen(nint window, ref Point point);

        [DllImport("user32.dll")]
        private static extern bool IsZoomed(nint window);

        [DllImport("user32.dll")]
        private static extern uint GetDpiForWindow(nint window);

        [DllImport("user32.dll")]
        private static extern nint MonitorFromWindow(nint window, uint flags);

        [DllImport("user32.dll")]
        private static extern bool GetMonitorInfo(nint monitor, ref MonitorInfo info);

        [DllImport("dwmapi.dll")]
        private static extern int DwmGetWindowAttribute(nint window, int attribute, out Box value, int size);
    }
}
