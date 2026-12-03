using System.Diagnostics;
using System.Numerics;
using System.Runtime.InteropServices;
using System.Runtime.Versioning;

using Horizon.Input;

namespace Hex.Dawn;

internal sealed partial class DawnScene
{
    private void TestWindowsPointer(HexPointerScript test)
    {
        if (OperatingSystem.IsWindows())
            TestWindowsPointerMessages(test);
    }

    [SupportedOSPlatform("windows")]
    private void TestWindowsPointerMessages(HexPointerScript test)
    {
        const uint vertical = 0x020A, horizontal = 0x020E;
        string file = Path.Combine(testFolder, "windows-pointer.txt");
        nint window = 0, screenPoint = 0;
        uint lines = 0, chars = 0;
        bool posted = false, originalWrap = false;
        float lineHeight = 0, before = 0;
        int pointers = 0, delivered = 0, caretLine = 0, caretColumn = 0;
        var wheel = new List<InputEvent>();

        void Capture(InputEvent input)
        {
            if (input.Kind == InputEventKind.Scroll)
                wheel.Add(input);
            else if (input.PointerKind != PointerKind.Mouse &&
                input.Kind is InputEventKind.PointerDown or InputEventKind.PointerMove or InputEventKind.PointerUp or InputEventKind.PointerCancel)
                pointers++;
        }

        test.Run(() =>
        {
            string wide = new('x', 700);
            File.WriteAllText(file, string.Join('\n', Enumerable.Range(1, 600).Select(i => $"line {i} {wide}")));
            Open(file);
            originalWrap = code.WordWrap;
            code.WordWrap = false;
            Engine.Input.EventReceived += Capture;
        });
        test.Settle(0.4f);

        Vector2 EditorPoint() => code.Module is { } module ? module.ToWorld(code.CodeBounds.Center) : Vector2.Zero;
        test.Hover(EditorPoint);
        test.Run(() =>
        {
            using var process = Process.GetCurrentProcess();
            window = process.MainWindowHandle;
            Vector2 point = EditorPoint() * compositor.UIScale;
            var client = new WindowsPointerProbe.Point
            {
                X = (int)point.X,
                Y = (int)(Engine.WindowManager.ViewportSize.Y - point.Y)
            };
            posted = window != 0 && WindowsPointerProbe.ClientToScreen(window, ref client)
                && WindowsPointerProbe.SystemParametersInfoW(0x0068, 0, out lines, 0)
                && WindowsPointerProbe.SystemParametersInfoW(0x006C, 0, out chars, 0);
            screenPoint = (nint)((client.Y << 16) | (client.X & 0xFFFF));
            lineHeight = code.CaretLineHeight;
            code.ScrollPixels = 1400;
        });
        test.Check("Windows pointer: scratch window and wheel settings are available", () => posted && lineHeight > 0);

        void Wheel(uint message, int units, int repetitions = 1)
        {
            bool across = message == horizontal;
            test.Run(() =>
            {
                wheel.Clear();
                before = across ? code.ScrollXPixels : code.ScrollPixels;
                posted = window != 0;
                for (int i = 0; i < repetitions && posted; i++)
                    posted = WindowsPointerProbe.PostMessageW(window, message, (nint)(units << 16), screenPoint);
            });
            test.Settle(0.45f);
            test.Check($"Windows pointer: {(across ? "horizontal" : "vertical")} native wheel {units} Ã— {repetitions} scrolls the editor", () =>
            {
                uint count = across ? chars : lines;
                float moved = across ? code.ScrollXPixels - before : before - code.ScrollPixels;
                if (!posted)
                    return false;
                if (count == 0)
                    return wheel.Count == 0 && MathF.Abs(moved) < 0.5f;

                bool precise = units % 120 != 0 || count == uint.MaxValue;
                float amount = units / 120f * count / 3f;
                if (wheel.Count != repetitions || wheel.Any(input => input.ScrollPrecise != precise ||
                    (across ? input.ScrollY != 0 || input.ScrollX >= 0 : input.ScrollX != 0 || input.ScrollY <= 0)))
                    return false;

                if (count == uint.MaxValue)
                    return moved > 0;

                float delta = across ? -wheel[0].ScrollX : wheel[0].ScrollY;
                float expected = amount * repetitions * (precise ? PreciseScroll.NotchPoints : 3 * lineHeight) * compositor.ScrollSpeed;
                return MathF.Abs(delta - amount) < 0.001f && MathF.Abs(moved - expected) < 0.75f;
            });
        }

        Wheel(vertical, 120);
        Wheel(vertical, 30, 4);
        Wheel(horizontal, 120);
        Wheel(horizontal, 30);

        test.Run(() =>
        {
            pointers = 0;
            caretLine = code.Document.Caret.Line;
            caretColumn = code.Document.Caret.Column;
            if (window == 0)
                return;

            Engine.WindowManager.Host.Post(() =>
            {
                // Pointer ID zero has no native sample. Send on the window's thread without injecting system input.
                WindowsPointerProbe.SendMessageW(window, 0x0246, 0x00040000, screenPoint);
                WindowsPointerProbe.SendMessageW(window, 0x0245, 0x00040000, screenPoint);
                WindowsPointerProbe.SendMessageW(window, 0x0247, 0, screenPoint);
                WindowsPointerProbe.SendMessageW(window, 0x024C, 0, 0);
                Volatile.Write(ref delivered, 1);
            });
        });
        test.WaitFor(() => Volatile.Read(ref delivered) == 1, 2.0f);
        test.Wait();
        test.Check("Windows pointer: messages without a native pointer do not create contacts",
            () => Volatile.Read(ref delivered) == 1 && pointers == 0
                && code.Document.Caret.Line == caretLine && code.Document.Caret.Column == caretColumn);

        test.Run(() =>
        {
            Engine.Input.EventReceived -= Capture;
            code.WordWrap = originalWrap;
            if (document.Path is { } open && PlatformPaths.Same(open, file))
                CloseNow();
        });
        test.Wait();
    }

    [SupportedOSPlatform("windows")]
    private static class WindowsPointerProbe
    {
        [StructLayout(LayoutKind.Sequential)]
        internal struct Point
        {
            public int X, Y;
        }

        [DllImport("user32.dll", ExactSpelling = true)]
        [return: MarshalAs(UnmanagedType.Bool)]
        internal static extern bool ClientToScreen(nint window, ref Point point);

        [DllImport("user32.dll", ExactSpelling = true)]
        [return: MarshalAs(UnmanagedType.Bool)]
        internal static extern bool PostMessageW(nint window, uint message, nint wParam, nint lParam);

        [DllImport("user32.dll", ExactSpelling = true)]
        internal static extern nint SendMessageW(nint window, uint message, nint wParam, nint lParam);

        [DllImport("user32.dll", ExactSpelling = true)]
        [return: MarshalAs(UnmanagedType.Bool)]
        internal static extern bool SystemParametersInfoW(uint action, uint param, out uint value, uint flags);
    }
}
