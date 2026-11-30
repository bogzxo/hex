namespace Hex.Dawn;

// Where Hex's Windows integrations hang off the editor, the counterpart of DawnScene.MacNative. Each Windows package
// supplies the body of its own hook in a file of its own (DawnScene.WindowsTaskbar.cs for the taskbar, and so on), so no
// two of them edit this file. A partial method nobody gives a body compiles to nothing, which is all this does on a Mac,
// on Linux and until those packages land.
internal sealed partial class DawnScene
{
    private bool windowsNativeInitialized;

    // The taskbar button, the jump list and the toasts (package W3)
    partial void InitWindowsShell();
    partial void UpdateWindowsShell(float dt);
    partial void DisposeWindowsShell();

    // Explorer, file types and the rest of the system (package W6)
    partial void InitWindowsSystem();
    partial void UpdateWindowsSystem(float dt);
    partial void DisposeWindowsSystem();

    /// <summary>Starts Hex's Windows integrations, once, after every part of the editor is made. Nothing anywhere else.</summary>
    internal void InitWindowsNative()
    {
        if (windowsNativeInitialized || !OperatingSystem.IsWindows())
            return;

        windowsNativeInitialized = true;
        InitWindowsShell();
        InitWindowsSystem();
    }

    /// <summary>A tick of Hex's Windows integrations, on the simulation thread.</summary>
    internal void UpdateWindowsNative(float dt)
    {
        if (!windowsNativeInitialized)
            return;

        UpdateWindowsShell(dt);
        UpdateWindowsSystem(dt);
    }

    /// <summary>Lets go of what the Windows integrations hold, as the scene goes.</summary>
    internal void DisposeWindowsNative()
    {
        if (!windowsNativeInitialized)
            return;

        windowsNativeInitialized = false;
        DisposeWindowsSystem();
        DisposeWindowsShell();
    }
}
