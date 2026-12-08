namespace Hex.Dusk;

// The quake drop down. A key that works whatever is in front (quake_key in settings.hor, Ctrl+` say) slides Dusk down
// from the top of the screen and back up out of sight, the window manager doing the sliding on the window's thread and
// Windows' hotkeys doing the hearing (WindowManager.Quake). The quake command does the same from inside. On Linux and
// macOS the desktop's keyboard settings have the key, bound to hex --dusk --toggle, which tells this Dusk (Instance).
internal sealed partial class DuskScene
{
    private int quakeHotKey = -1;
    private string quakeKeyHeld = string.Empty;

    /// <summary>The key of the drop down taken from the settings, registered again when it changed.</summary>
    private void UpdateQuakeKey()
    {
        string wanted = settings.QuakeKey.Trim();
        if (wanted == quakeKeyHeld)
            return;

        UnregisterQuakeHotKey();
        quakeKeyHeld = wanted;
        if (wanted.Length == 0)
            return;

        quakeHotKey = Engine.WindowManager.RegisterHotKey(wanted);
        if (quakeHotKey < 0)
            Say(OperatingSystem.IsWindows()
                ? $"{wanted} can't be a key for everywhere here"
                : $"a key for everywhere is the desktop's here: bind {wanted} to \"{Environment.ProcessPath ?? "hex"} --dusk --toggle\" in its keyboard settings", true);
    }

    private void UnregisterQuakeHotKey()
    {
        if (quakeHotKey > 0)
        {
            Engine?.WindowManager?.UnregisterHotKey(quakeHotKey);
            quakeHotKey = -1;
        }
        quakeKeyHeld = string.Empty;
    }

    /// <summary>Whether the key was pressed, every tick.</summary>
    private void UpdateQuake()
    {
        if (quakeHotKey > 0 && Engine.WindowManager.TakeHotKey(quakeHotKey))
            ToggleQuake();
    }

    /// <summary>Dusk dropped down from the top of the screen, or taken back up out of sight.</summary>
    private void ToggleQuake()
    {
        bool down = !Engine.WindowManager.IsDropped;
        Engine.WindowManager.Drop(down, 0.45f, settings.Animations ? Math.Max(0.12f, settings.AnimationTime) : 0.0f);
        if (down)
            panel.FocusedView?.Focus();
    }
}
