using System.Runtime.InteropServices;
using System.Text;

using Horizon.Input;

namespace Hex.Dawn;

// The Windows text self-test feeds synthetic IME sequences through the native handler and the editor input queue.
internal sealed partial class DawnScene
{
    private const uint ImeStart = 0x010D, ImeEnd = 0x010E, ImeComposition = 0x010F;
    private const uint CompString = 0x0008, CompAttributes = 0x0010, CursorPosition = 0x0080, ResultString = 0x0800;
    private const uint UnicodeChar = 0x0109, Char = 0x0102;

    private void TestWindowsText(HexPointerScript test)
    {
        if (!OperatingSystem.IsWindows())
            return;

        string path = Path.Combine(testFolder, "windows-text.txt");
        const string original = "text ";
        test.Run(() =>
        {
            File.WriteAllText(path, original);
            Open(path);
        });
        test.Wait();
        test.Click(At(() => code, 0.5f, 0.5f));
        test.Run(() => code.Document.MoveToEnd(false));

        (nint Window, Func<uint, uint, string?, string?, int, byte[], bool> Dispatch,
            Action<int, int, int, int> SetCaret, Func<bool, bool>? TryKeyboard)? hook = null;
        test.Run(() => hook = AppContext.GetData("Horizon.Windows.TextInputSelfTest") as
            (nint, Func<uint, uint, string?, string?, int, byte[], bool>, Action<int, int, int, int>, Func<bool, bool>?)?);
        test.Check("win-text: the Windows IME subclass exposes its self-test hook", () => hook is not null);
        test.Check("win-text: the editor has focus and the fixture file opened", () => code.IsFocused && code.Text == original);
        var host = Engine.WindowManager.Host;
        bool commitHandled = false;
        void Send(uint message, uint flags = 0, string? preedit = null, string? result = null, int cursor = 0, byte[]? attributes = null)
        {
            test.Run(() => host.Post(() =>
            {
                bool handled = hook?.Dispatch(message, flags, preedit, result, cursor, attributes ?? []) == true;
                if (result is not null)
                    Volatile.Write(ref commitHandled, handled);
            }));
        }

        void Preview(string name, string text, string documentText, int cursor, byte[]? attributes = null, int? selection = null)
        {
            Send(ImeComposition, CompString | CursorPosition | (attributes is null ? 0 : CompAttributes),
                preedit: text, cursor: cursor, attributes: attributes);
            test.WaitFor(() => code.CompositionText == text, 2.0f);
            test.Check($"win-text: {name} is marked for inline underlining without inserting text",
                () => code.CompositionText == text && code.CompositionCursor == (selection ?? cursor) && code.Text == documentText);
        }

        void Commit(string name, string text, string documentText)
        {
            test.Run(() => Volatile.Write(ref commitHandled, false));
            Send(ImeComposition, ResultString, result: text);
            Send(ImeEnd);
            test.WaitFor(() => code.Text == documentText, 2.0f);
            test.Check($"win-text: {name} is inserted once and the original commit message is consumed",
                () => code.Text == documentText && code.CompositionText.Length == 0 && Volatile.Read(ref commitHandled));
        }

        Send(ImeStart);
        Preview("Japanese kana", "にほん", original, 3);
        Preview("Japanese conversion", "日本", original, 2, [1, 1], selection: 0);
        Commit("Japanese", "日本", original + "日本");

        Send(ImeStart);
        Preview("Pinyin", "nihao", original + "日本", 5);
        Commit("Pinyin", "你好", original + "日本你好");

        Send(ImeStart);
        Preview("Korean", "한글", original + "日本你好", 2);
        Commit("Korean", "한글", original + "日本你好한글");

        const string beforeEmoji = original + "日本你好한글";
        Send(ImeStart);
        Preview("cancelled composition", "かな", beforeEmoji, 2);
        Send(ImeComposition);
        test.WaitFor(() => code.CompositionText.Length == 0, 2.0f);
        test.Check("win-text: cancelling removes the marked text and leaves the file unchanged",
            () => code.CompositionText.Length == 0 && code.Text == beforeEmoji);
        Send(ImeEnd);

        bool geometry = false;
        bool keyboard = false;
        test.Run(() => host.Post(() =>
        {
            if (hook is not { } native)
                return;
            Volatile.Write(ref geometry, CheckImePosition(native.Window, native.SetCaret));
            bool shown = native.TryKeyboard?.Invoke(true) == true;
            bool hidden = native.TryKeyboard?.Invoke(false) == true;
            Volatile.Write(ref keyboard, shown && hidden);
        }));
        test.WaitFor(() => Volatile.Read(ref geometry) && Volatile.Read(ref keyboard), 2.0f);
        test.Check("win-text: the candidate rectangle follows a client pixel caret through IMR_QUERYCHARPOSITION",
            () => Volatile.Read(ref geometry));
        test.Check("win-text: the touch keyboard is available and its show and hide calls succeed",
            () => Volatile.Read(ref keyboard));

        bool posted = false;
        test.Run(() => Volatile.Write(ref posted, hook is { } native && PostMessageW(native.Window, UnicodeChar, 0x1F600, 0)));
        test.WaitFor(() => code.Text == beforeEmoji + "😀", 2.0f);
        test.Run(Save);
        test.Check("win-text: one WM_UNICHAR saves exactly one four-byte UTF-8 scalar",
            () => Volatile.Read(ref posted) && File.ReadAllBytes(path).AsSpan().SequenceEqual(Encoding.UTF8.GetBytes(beforeEmoji + "😀")));

        int typedEvents = 0;
        bool gotWholeEmoji = false;
        void RecordText(InputEvent input)
        {
            if (input.Kind != InputEventKind.Text)
                return;
            Interlocked.Increment(ref typedEvents);
            if (input.Text == "🙂")
                Volatile.Write(ref gotWholeEmoji, true);
        }

        // A pair of WM_CHAR messages goes through GLFW, independently of the WM_UNICHAR subclass.
        test.Run(() =>
        {
            Engine.WindowManager.Host.Input.EventReceived += RecordText;
            Volatile.Write(ref posted, hook is { } native && PostMessageW(native.Window, Char, 0xD83D, 1) &&
                PostMessageW(native.Window, Char, 0xDE42, 1));
        });
        test.WaitFor(() => code.Text == beforeEmoji + "😀🙂", 2.0f);
        test.Check("win-text: GLFW raises one text event for a supplementary character",
            () => Volatile.Read(ref posted) && code.Text == beforeEmoji + "😀🙂" &&
                Volatile.Read(ref typedEvents) == 1 && Volatile.Read(ref gotWholeEmoji));
        test.Run(() => Engine.WindowManager.Host.Input.EventReceived -= RecordText);

        // Separate opt-in because the OS clipboard is shared with other windows on this desktop.
        string? clipboardProbe = Environment.GetEnvironmentVariable("HEX_WIN_TEXT_CLIPBOARD");
        if (clipboardProbe is "picture")
        {
            byte[] png = Horizon.Graphics.ImageFile.EncodePng([25, 50, 75, 128], 1, 1);
            bool copied = false;
            test.Run(() => copied = ClipboardPicture.WritePng(png));
            test.Check("win-text: the registered clipboard picture writer round trips a PNG",
                () => copied && ClipboardPicture.Png() is { } data && data.AsSpan().StartsWith(png));
        }
        else if (clipboardProbe is "files")
        {
            string[] expected = [Path.Combine(testFolder, "picture.png"), Path.Combine(testFolder, "文件 name.txt")];
            bool copied = false;
            test.Run(() => host.Post(() =>
            {
                if (AppContext.GetData("Horizon.Windows.FileDropSelfTest") is not Action<string[]> drop)
                    return;
                try
                {
                    drop(expected);
                    Volatile.Write(ref copied, true);
                }
                catch (InvalidOperationException error)
                {
                    Console.WriteLine($"[Hex self-test] Copying files failed. {error.Message}");
                }
            }));
            test.WaitFor(() => Volatile.Read(ref copied), 2.0f);
            test.Check("win-text: CF_HDROP round trips file paths including Unicode and spaces",
                () => Volatile.Read(ref copied) && ClipboardPicture.ReadFiles().SequenceEqual(expected));
        }
    }
    private static unsafe bool CheckImePosition(nint window, Action<int, int, int, int> setCaret)
    {
        const uint ImeRequest = 0x0288;
        const int QueryCharPosition = 6;
        if (!GetClientRect(window, out var client) || client.Right < 40 || client.Bottom < 40)
            return false;

        var origin = new WinTextPoint();
        if (!ClientToScreen(window, ref origin))
            return false;

        // Drive the W4 callback directly so this also verifies the native path before WP3's UI forwarding lands.
        setCaret(19, 23, 3, 15);
        WinTextCharPosition position = new() { Size = (uint)sizeof(WinTextCharPosition) };
        bool answered = SendMessageW(window, ImeRequest, QueryCharPosition, (nint)(&position)) == 1;
        return answered && position.Screen.X == origin.X + 19 && position.Screen.Y == origin.Y + 23 &&
            position.LineHeight == 15 && position.Document.Right == client.Right + origin.X &&
            position.Document.Bottom == client.Bottom + origin.Y;
    }

    [StructLayout(LayoutKind.Sequential)]
    private struct WinTextPoint { public int X, Y; }

    [StructLayout(LayoutKind.Sequential)]
    private struct WinTextRect { public int Left, Top, Right, Bottom; }

    [StructLayout(LayoutKind.Sequential)]
    private struct WinTextCharPosition
    {
        public uint Size, Character;
        public WinTextPoint Screen;
        public uint LineHeight;
        public WinTextRect Document;
    }

    [DllImport("user32.dll", ExactSpelling = true)]
    private static extern nint SendMessageW(nint window, uint message, nint wParam, nint lParam);

    [DllImport("user32.dll", ExactSpelling = true)]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static extern bool PostMessageW(nint window, uint message, nint wParam, nint lParam);

    [DllImport("user32.dll", ExactSpelling = true)]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static extern bool GetClientRect(nint window, out WinTextRect rectangle);

    [DllImport("user32.dll", ExactSpelling = true)]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static extern bool ClientToScreen(nint window, ref WinTextPoint point);
}
