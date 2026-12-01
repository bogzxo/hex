using Hex.Shell;

using Horizon.UI.Components;

namespace Hex.Dusk;

// Another start sends its folder, profile, and command line, or toggles Dusk's drop-down window.
internal sealed partial class DuskScene
{
    private HexResident? instance;

    private void StartInstance()
    {
        // The self-test leaves the pipe to the Dusk somebody has open.
        if (options.SelfTest)
            return;

        instance = new HexResident(HexInstance.PipeOf(HexMode.Dusk), Engine.WindowManager.Wake);
        instance.OnVerb("tab", TakeTabLine);
        instance.OnVerb("toggle", TakeToggleLine);
        instance.Start();
    }

    private void UpdateInstance() => instance?.Tick(0.0f);

    private void TakeToggleLine(string line)
    {
        if (line == "toggle")
            ToggleQuake();
    }

    private void TakeTabLine(string line)
    {
        // At most four parts. The command line keeps its own pipe operators.
        string[] parts = line.Split('|', 4);
        string? folder = parts.Length > 1 && Directory.Exists(parts[1]) ? parts[1] : null;
        TerminalProfile? profile = parts.Length > 2 && parts[2].Length > 0 ? host.ProfileCalled(parts[2]) : null;
        TerminalTab tab = panel.NewTab(profile ?? host.UsualProfile, folder);
        if (parts.Length > 3 && parts[3].Length > 0)
            tab.Views.FirstOrDefault()?.SendWhenReady(parts[3] + "\r");
        Engine.WindowManager.BringToFront();
    }
}
