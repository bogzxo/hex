using Hex.Shell;

using Horizon.UI;
using Horizon.UI.Components;

namespace Hex.Dusk;

internal sealed partial class DuskScene
{
    /* Keys pressed for real */

    // Windows takes keys from SendInput for whichever window is in front, so Dusk is brought there and asked again
    // until it is, and the parts that press keys say so when it never is (a locked screen, another program that
    // wouldn't let go) rather than pressing keys into something else
    private bool keysReach;

    /// <summary>The parts that press keys for real.</summary>
    private static readonly HashSet<string> RealKeyParts = ["keys", "history", "repl", "tuikeys"];

    private void BringToFront(DuskScript test)
    {
        test.Run(() => keysReach = RealKeys.Focus());
        test.WaitFor(() => keysReach || (keysReach = RealKeys.Focus()), 3.0f);
        test.Check("Dusk's window is in front, so the keys go to it", () => keysReach);
        test.Settle(0.2f);
    }

    private void TypeText(DuskScript test, string text)
    {
        test.Run(() =>
        {
            if (keysReach && RealKeys.InFront())
                RealKeys.Type(text);
            else
                keysReach = false;
        });
        test.Settle(0.3f);
    }

    private void PressKey(DuskScript test, ushort key)
    {
        test.Run(() =>
        {
            if (keysReach && RealKeys.InFront())
                RealKeys.Press(key);
            else
                keysReach = false;
        });
        test.Settle(0.2f);
    }

    private void TestRealKeys(DuskScript test)
    {
        if (!RealKeys.Available)
        {
            test.Check("keys pressed for real are Windows only, skipped", () => true);
            return;
        }

        BringToFront(test);
        TypeText(test, "echo dusk-real-keys");
        test.WaitFor(() => Count(panel.FocusedView, "dusk-real-keys") >= 1, 3.0f);
        test.Check("what is typed reaches the shell", () => Count(panel.FocusedView, "dusk-real-keys") == 1);

        PressKey(test, RealKeys.ENTER);
        test.WaitFor(() => Count(panel.FocusedView, "dusk-real-keys") >= 2, 5.0f);
        test.Run(() => Shot("return"));
        test.Check("Return runs the line", () => Count(panel.FocusedView, "dusk-real-keys") >= 2);

        TypeText(test, "echo dusk-backspace-x");
        PressKey(test, RealKeys.BACKSPACE);
        TypeText(test, "y");
        PressKey(test, RealKeys.ENTER);
        test.WaitFor(() => Count(panel.FocusedView, "dusk-backspace-y") >= 2, 5.0f);
        test.Check("Backspace takes a letter off", () => Count(panel.FocusedView, "dusk-backspace-y") >= 2 && Count(panel.FocusedView, "dusk-backspace-x") == 0);

        // A command's key, pressed for real, goes to Dusk and not to the shell
        test.Run(() => RealKeys.Chord(RealKeys.CONTROL, RealKeys.SHIFT, (ushort)'T'));
        test.Check("the keys reached Dusk and nothing else", () => keysReach && RealKeys.HeldBack == 0);
        test.Settle(settle + 0.3f);
        test.Check("Ctrl+Shift+T pressed for real opens a tab", () => panel.Tabs.Count == 2);
        test.WaitFor(() => panel.FocusedView?.Screen.Text().Trim().Length > 0, 10.0f);
        TypeText(test, "echo dusk-second-tab");
        PressKey(test, RealKeys.ENTER);
        test.WaitFor(() => Count(panel.FocusedView, "dusk-second-tab") >= 2, 5.0f);
        test.Check("and Return runs a line in the new tab", () => Count(panel.FocusedView, "dusk-second-tab") >= 2);

        // A split, then Return in it
        test.Run(() => RealKeys.Chord(RealKeys.CONTROL, RealKeys.SHIFT, (ushort)'D'));
        test.Settle(settle + 0.3f);
        test.WaitFor(() => panel.FocusedView?.Screen.Text().Trim().Length > 0, 10.0f);
        TypeText(test, "echo dusk-in-split");
        PressKey(test, RealKeys.ENTER);
        test.WaitFor(() => Count(panel.FocusedView, "dusk-in-split") >= 2, 5.0f);
        test.Check("Return runs a line in a split", () => Shape() == "[o|F]" && Count(panel.FocusedView, "dusk-in-split") >= 2);
    }

    private void TestHistory(DuskScript test)
    {
        test.Run(() => host.ClearHistory());
        test.Check("the history is kept in its file, in the home the self test has", () => host.History.Path?.StartsWith(TerminalFiles.UserFolder) == true);

        if (!RealKeys.Available)
        {
            test.Check("the arrows pressed for real are Windows only, skipped", () => true);
            return;
        }

        BringToFront(test);
        TypeText(test, "echo dusk-history-one");
        PressKey(test, RealKeys.ENTER);
        test.WaitFor(() => Count(panel.FocusedView, "dusk-history-one") >= 2, 5.0f);
        TypeText(test, "echo dusk-history-two");
        PressKey(test, RealKeys.ENTER);
        test.WaitFor(() => Count(panel.FocusedView, "dusk-history-two") >= 2, 5.0f);

        test.Check("both lines went into the history", () => host.History.Lines.Count >= 2 && host.History.Lines[^2] == "echo dusk-history-one" && host.History.Lines[^1] == "echo dusk-history-two");
        test.Check("and into the file", () => File.Exists(host.History.Path) && File.ReadAllText(host.History.Path!).Contains("echo dusk-history-one\necho dusk-history-two\n"));

        PressKey(test, RealKeys.UP);
        test.Run(() => Shot("history_up"));
        test.Check("Up puts the last line on the prompt", () => PromptLine().EndsWith("echo dusk-history-two"));
        PressKey(test, RealKeys.UP);
        test.Check("Up again the one before it", () => PromptLine().EndsWith("echo dusk-history-one"));
        PressKey(test, RealKeys.DOWN);
        test.Check("Down comes back", () => PromptLine().EndsWith("echo dusk-history-two"));
        PressKey(test, RealKeys.DOWN);
        test.Check("Down past the newest is the line that was being typed, nothing", () => !PromptLine().Contains("dusk-history"));

        TypeText(test, "echo dusk-history-half");
        PressKey(test, RealKeys.UP);
        PressKey(test, RealKeys.DOWN);
        test.Check("a line half typed comes back after Up and Down", () => PromptLine().EndsWith("echo dusk-history-half"));
        PressKey(test, RealKeys.ENTER);
        test.WaitFor(() => Count(panel.FocusedView, "dusk-history-half") >= 2, 5.0f);

        PressKey(test, RealKeys.UP);
        PressKey(test, RealKeys.UP);
        PressKey(test, RealKeys.ENTER);
        test.WaitFor(() => Count(panel.FocusedView, "dusk-history-two") >= 4, 5.0f);
        test.Check("a line brought up and run, runs", () => Count(panel.FocusedView, "dusk-history-two") >= 4);
        test.Check("and the same line twice is kept once", () => host.History.Lines.Count(line => line == "echo dusk-history-two") == 2);

        // The history is shared, a new tab steps the same lines
        test.Run(() => Run("new_tab"));
        test.Settle(settle);
        test.WaitFor(() => panel.FocusedView?.Screen.Text().Trim().Length > 0, 10.0f);
        BringToFront(test);
        PressKey(test, RealKeys.UP);
        test.Check("a new tab steps the same history", () => PromptLine().EndsWith("echo dusk-history-two"));
        PressKey(test, RealKeys.DOWN);

        // Off, the arrows go to the shell
        test.Run(() => settings.History = false);
        test.Run(() => panel.FocusedView?.Send("\u001b"));
        test.Check("with the history off, Up is the shell's", () => !KeyPressed(new UIKeyPress(Horizon.Input.Key.Up, false, false, false, false)));
        test.Run(() => settings.History = true);
    }
}
