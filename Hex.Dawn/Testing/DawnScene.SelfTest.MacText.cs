namespace Hex.Dawn;

internal sealed partial class DawnScene
{
    private void TestMacText(HexPointerScript test)
    {
        if (!OperatingSystem.IsMacOS())
            return;

        const string original = "🙂 old";
        string path = Path.Combine(testFolder, "mac-text.txt");
        test.Run(() =>
        {
            File.WriteAllText(path, original);
            Open(path);
        });
        test.Wait();
        test.Click(At(() => code));
        test.Run(() => code.Document.Select(new UITextPosition(0, 3), new UITextPosition(0, 6)));
        test.WaitFor(() => code.TextContext?.SelectedText == "old", 2.0f);
        test.Check("mac-text: the focused control publishes the selection after the emoji", () =>
            code.TextContext is { SelectedText: "old" } context && context.State.Selection.Start == 3);

        var host = Engine.WindowManager.Host;
        void Exercise(string operation, string text, int start, int length, string? check = null)
        {
            int result = 0;
            test.Run(() => host.Post(() =>
            {
                bool passed = AppContext.GetData("Horizon.Mac.TextInputSelfTest") is
                    Func<string, string, int, int, bool> exercise && exercise(operation, text, start, length);
                Volatile.Write(ref result, passed ? 1 : -1);
            }));
            test.WaitFor(() => Volatile.Read(ref result) != 0, 2.0f);
            test.Check($"mac-text: {check ?? $"native Cocoa client {operation} ({text})"}", () => Volatile.Read(ref result) == 1);
        }

        Exercise("geometry", "", 0, 2, "firstRectForCharacterRange and characterIndexForPoint round-trip a committed emoji");
        Exercise("mark", "にほん", 1, 2);
        test.WaitFor(() => code.TextContext?.State.MarkedRange.Length == 3, 2.0f);
        test.Check("mac-text: converting underlines a preedit over the selection without editing the file", () =>
            code.CompositionText == "にほん" && code.CompositionCursor == 1 && code.Text == original);
        Exercise("substring", "ほん", 4, 2);
        Exercise("geometry", "", 4, 1, "firstRectForCharacterRange and characterIndexForPoint round-trip a marked character");
        Exercise("insert", "日本", -1, 0);
        test.WaitFor(() => code.Text == "🙂 日本", 2.0f);
        test.Check("mac-text: conversion replaces the selection once", () =>
            code.Text == "🙂 日本" && code.CompositionText.Length == 0);

        Exercise("insert", "直す", 3, 2);
        test.WaitFor(() => code.Text == "🙂 直す", 2.0f);
        test.Check("mac-text: correction replaces a range outside the current selection", () => code.Text == "🙂 直す");
    }
}
