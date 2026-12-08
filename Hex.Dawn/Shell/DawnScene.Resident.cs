using Hex.Shell;

namespace Hex.Dawn;

// The editor put away whole as Hex goes to sleep between uses (the persistent_process setting, see DawnResident): what it
// kept, written down, and everything it had going stopped, the processes it started, the watchers and the timers, so a
// process with no editor in it does nothing at all and a new editor made in it later meets nothing of the old one's
internal sealed partial class DawnScene
{
    // The frame work the editor asked of the window manager, the pictures of closed images freed and a notebook's
    // outputs made, kept to be taken off again
    private Action<float>? picturesFreed;

    /// <summary>Puts the editor away and Hex to sleep. On the editor's thread, once closing was answered.</summary>
    private void Sleep()
    {
        Unload();
        DawnResident.Sleep(Engine);
    }
}
