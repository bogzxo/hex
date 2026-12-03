using Hex.Core;

namespace Hex.Dawn;

internal sealed partial class DawnScene
{
    private ISpellChecker? spellChecker = OperatingSystem.IsWindows() ? new WindowsSpellChecker() : null;

    partial void InitMacSpelling() => spellChecker = new MacSpelling();
}
