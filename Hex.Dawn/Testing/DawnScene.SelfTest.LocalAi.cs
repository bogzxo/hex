using System.Numerics;

using Horizon.UI;
using Horizon.UI.Components;

namespace Hex.Dawn;

// Self-test of the Local AI window, its Simple -> Models handoff, the "Install from Hugging Face" card (empty-input
// validation, live URL discovery when HEX_LIVE_HF=1, Clear, narrow-width layout bounds), catalog model details
// (Vision badge, Vision projector fact, Download & Pull in Ollama actions), and the Help dialog.
internal sealed partial class DawnScene
{
    private void TestLocalAiDialogs(HexPointerScript test)
    {
        string? shots = Environment.GetEnvironmentVariable("HEX_SELFTEST_SHOTS");
        bool liveHf = Environment.GetEnvironmentVariable("HEX_LIVE_HF") == "1";
        if (!string.IsNullOrEmpty(shots))
            Directory.CreateDirectory(shots);

        void Shot(string name)
        {
            if (string.IsNullOrEmpty(shots))
                return;
            test.Settle(0.25f);
            test.Run(() => Engine.CaptureScreenshot(Path.Combine(shots, name + ".png")));
            test.Settle(0.35f);
        }

        WindowPanel? LocalAiWindow() =>
            chrome.Root.Children.OfType<WindowPanel>().LastOrDefault(w => w.Visible && w.Title == Said("local_ai.title"));

        Button? ButtonIn(UIComponent root, string label) =>
            Descendants(root).OfType<Button>().FirstOrDefault(b => b.Visible && b.Label == label);

        TextBox? HfUrlBox(WindowPanel window) =>
            Descendants(window).OfType<TextBox>().FirstOrDefault(tb => tb.Visible && tb.Placeholder.Contains("huggingface.co", StringComparison.OrdinalIgnoreCase));

        bool HasLabelContaining(UIComponent root, string needle) =>
            Descendants(root).OfType<Label>().Any(l => l.Visible && l.Text.Contains(needle, StringComparison.OrdinalIgnoreCase))
            || Descendants(root).OfType<Notice>().Any(n => n.Visible && n.Text.Contains(needle, StringComparison.OrdinalIgnoreCase))
            || Descendants(root).OfType<Badge>().Any(b => b.Visible && b.Text.Contains(needle, StringComparison.OrdinalIgnoreCase));

        string wasMode = settings.LocalAiUiMode;
        bool wasModule = settings.ModuleLocalAi;

        test.Run(() =>
        {
            settings.ModuleLocalAi = true;
            settings.LocalAiUiMode = "simple";
            localAi?.RefreshLibrary();
            localAi?.OpenWindow();
        });
        test.Settle(0.4f);

        test.Check("local-ai: window opens in Simple mode", () => LocalAiWindow() is not null);
        Shot("01_simple_mode");

        // Switch from Simple mode to Models via the "Browse & install models…" button (or Advanced -> Models fallback if first-run gallery)
        test.Run(() =>
        {
            if (LocalAiWindow() is { } win && ButtonIn(win, Said("local_ai.browse_models")) is { } browse)
                browse.OnPressed?.Invoke();
            else
                localAi?.OpenWindow("models");
        });
        test.Settle(0.4f);

        test.Check("local-ai: Models page opens with Install from Hugging Face card", () =>
            LocalAiWindow() is { } win
            && HfUrlBox(win) is not null
            && ButtonIn(win, Said("local_ai.hf_find")) is not null);
        Shot("02_models_page");

        // Empty submit shows inline validation notice, Clear removes it
        test.Run(() =>
        {
            WindowPanel win = LocalAiWindow()!;
            HfUrlBox(win)!.Text = "";
            ButtonIn(win, Said("local_ai.hf_find"))!.OnPressed?.Invoke();
        });
        test.Settle(0.3f);

        test.Check("local-ai: empty HF URL shows validation notice and Clear button", () =>
            LocalAiWindow() is { } win
            && HasLabelContaining(win, Said("local_ai.hf_empty"))
            && ButtonIn(win, Said("local_ai.hf_clear")) is not null);
        Shot("03_hf_empty_error");

        test.Run(() => ButtonIn(LocalAiWindow()!, Said("local_ai.hf_clear"))!.OnPressed?.Invoke());
        test.Settle(0.25f);

        test.Check("local-ai: Clear dismisses HF notice", () =>
            LocalAiWindow() is { } win
            && !HasLabelContaining(win, Said("local_ai.hf_empty"))
            && ButtonIn(win, Said("local_ai.hf_clear")) is null);

        if (liveHf)
        {
            // Live test 1: https://huggingface.co/lukey03/Qwen3.5-9B-abliterated
            test.Run(() =>
            {
                WindowPanel win = LocalAiWindow()!;
                TextBox box = HfUrlBox(win)!;
                box.Text = "https://huggingface.co/lukey03/Qwen3.5-9B-abliterated";
                box.OnChanged?.Invoke(box.Text);
                ButtonIn(win, Said("local_ai.hf_find"))!.OnPressed?.Invoke();
            });
            test.WaitFor(() =>
                LocalAiWindow() is { } win
                && HasLabelContaining(win, "Qwen3.5-9B-abliterated-vision-Q4_K_M.gguf")
                && HasLabelContaining(win, "lukey03/qwen3.5-9b-abliterated-vision"), 25.0f);

            test.Check("local-ai: HF lookup on lukey03/Qwen3.5-9B-abliterated finds GGUF vision + Ollama models", () =>
                LocalAiWindow() is { } win
                && HasLabelContaining(win, "Qwen3.5-9B-abliterated-vision-Q4_K_M.gguf")
                && HasLabelContaining(win, "lukey03/qwen3.5-9b-abliterated-vision")
                && HasLabelContaining(win, "lukey03/qwen3.5-9b-abliterated")
                && ButtonIn(win, Said("local_ai.hf_pull_ollama")) is not null);
            Shot("04_hf_lukey03");

            // Live test 2: https://huggingface.co/empero-ai/Qwythos-9B-Claude-Mythos-5-1M
            test.Run(() =>
            {
                WindowPanel win = LocalAiWindow()!;
                TextBox box = HfUrlBox(win)!;
                box.Text = "https://huggingface.co/empero-ai/Qwythos-9B-Claude-Mythos-5-1M";
                box.OnChanged?.Invoke(box.Text);
                ButtonIn(win, Said("local_ai.hf_find"))!.OnPressed?.Invoke();
            });
            test.WaitFor(() =>
                LocalAiWindow() is { } win
                && HasLabelContaining(win, "Qwythos-9B-Claude-Mythos-5-1M-Q4_K_M.gguf"), 25.0f);

            test.Check("local-ai: HF lookup on Qwythos-9B-Claude-Mythos-5-1M finds GGUFs + Vision + Ollama", () =>
                LocalAiWindow() is { } win
                && HasLabelContaining(win, "Qwythos-9B-Claude-Mythos-5-1M-Q4_K_M.gguf")
                && HasLabelContaining(win, Said("local_ai.cap_vision"))
                && ButtonIn(win, Said("local_ai.hf_pull_ollama")) is not null);
            Shot("05_hf_qwythos");

            // Verify narrow window width (720px) keeps URL box + buttons inside window bounds
            test.Run(() => LocalAiWindow()!.Size = new Vector2(720, 560));
            test.Settle(0.45f);
            test.Check("local-ai: HF input row fits within narrow 720px window without clipping past right edge", () =>
            {
                WindowPanel win = LocalAiWindow()!;
                float rightEdge = win.Bounds.Max.X + 2.0f;
                TextBox? box = HfUrlBox(win);
                Button? find = ButtonIn(win, Said("local_ai.hf_find"));
                Button? clear = ButtonIn(win, Said("local_ai.hf_clear"));
                return box is not null && find is not null && clear is not null
                    && box.Bounds.Max.X <= rightEdge
                    && find.Bounds.Max.X <= rightEdge
                    && clear.Bounds.Max.X <= rightEdge;
            });
            Shot("06_narrow_720");

            // Restore size and clear HF results
            test.Run(() =>
            {
                WindowPanel win = LocalAiWindow()!;
                win.Size = new Vector2(960, 680);
                ButtonIn(win, Said("local_ai.hf_clear"))!.OnPressed?.Invoke();
            });
            test.Settle(0.4f);
        }

        // Verify native catalog entries appear on Models page and show details cleanly
        test.Check("local-ai: native Qwythos, Abliterated, and Mellum2.1 Instruct catalog models are listed", () =>
            LocalAiWindow() is { } win
            && ButtonIn(win, "Qwythos 9B Claude Mythos 5 (1M)") is not null
            && ButtonIn(win, "Qwen3.5 9B Abliterated (Vision)") is not null
            && ButtonIn(win, "Mellum2.1 12B-A2.5B Instruct") is not null
            && ButtonIn(win, Said("local_ai.move_models")) is not null);

        // Select Qwythos 9B and scroll to bottom to verify Download + Pull in Ollama controls
        test.Run(() =>
        {
            WindowPanel win = LocalAiWindow()!;
            ButtonIn(win, "Qwythos 9B Claude Mythos 5 (1M)")!.OnPressed?.Invoke();
        });
        test.Settle(0.3f);
        test.Run(() =>
        {
            if (LocalAiWindow() is { } win && Descendants(win).OfType<ScrollPanel>().FirstOrDefault() is { } scroll)
                scroll.Offset = 99999f;
        });
        test.Settle(0.3f);
        test.Check("local-ai: Qwythos details show Download and Pull in Ollama actions", () =>
            LocalAiWindow() is { } win
            && ButtonIn(win, Said("local_ai.hf_pull_ollama")) is not null
            && HasLabelContaining(win, "1,048,576"));
        Shot("07_qwythos_details");

        // Switch to Engine page and verify Install folder + Move llama.cpp and Models folder + Move models controls
        test.Run(() => localAi?.OpenWindow("engine"));
        test.Settle(0.4f);
        test.Run(() =>
        {
            if (LocalAiWindow() is { } win && Descendants(win).OfType<ScrollPanel>().FirstOrDefault() is { } scroll)
                scroll.Offset = 350f;
        });
        test.Settle(0.3f);
        test.Check("local-ai: Engine page exposes Move llama.cpp and Move models folder controls", () =>
            LocalAiWindow() is { } win
            && ButtonIn(win, Said("local_ai.move_llamacpp")) is not null
            && ButtonIn(win, Said("local_ai.move_models")) is not null);
        Shot("08_engine_move_folders");

        // Open Help dialog (?) via its title action bounds and verify UIDialog opens and closes cleanly
        test.Click(() => LocalAiWindow()!.TitleActionBounds(0).Center);
        test.Settle(0.35f);
        test.Check("local-ai: Help modal dialog opens and has Glossary + Close buttons", () =>
            ButtonIn(chrome.Root, Said("local_ai.help_glossary")) is not null
            && ButtonIn(chrome.Root, Said("local_ai.help_close")) is not null);
        Shot("09_help_dialog");

        test.Run(() => ButtonIn(chrome.Root, Said("local_ai.help_close"))!.OnPressed?.Invoke());
        test.Settle(0.25f);
        test.Check("local-ai: Help modal dialog closes cleanly", () =>
            ButtonIn(chrome.Root, Said("local_ai.help_glossary")) is null);

        // Cleanup
        test.Run(() =>
        {
            if (LocalAiWindow() is { } win)
                win.Close();
            settings.LocalAiUiMode = wasMode;
            settings.ModuleLocalAi = wasModule;
        });
        test.Settle(0.2f);
    }
}
