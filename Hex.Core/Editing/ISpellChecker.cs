namespace Hex.Core;

/// <summary>
/// A system's spell checker, Windows' dictionaries (<see cref="WindowsSpellChecker"/>) or a Mac's NSSpellChecker. What
/// is prose and what is code is decided before it's asked (<see cref="HexSpelling"/>), so it only sees lines of words.
/// Hex keeps its own personal dictionary as well, so a checker that has none of its own does nothing on Learn and Ignore.
/// </summary>
internal interface ISpellChecker
{
    /// <summary>Whether there is a checker on this system at all. A false one checks nothing and suggests nothing.</summary>
    bool IsAvailable { get; }

    /// <summary>
    /// The misspelt words of <paramref name="lines"/> in <paramref name="language"/> (a BCP 47 tag, empty for the user's
    /// own), with suggestions for each. The language it used is in the result, null when there was no dictionary for it.
    /// From a worker thread.
    /// </summary>
    SpellingResult Check(string language, IReadOnlyList<SpellingLine> lines, CancellationToken cancel);

    /// <summary>What <paramref name="word"/> may have been meant to be, best first, none for a word spelt right.</summary>
    IReadOnlyList<string> Suggest(string word, string language);

    /// <summary>Adds a word to the system's own dictionary for the user, where it has one.</summary>
    void Learn(string word);

    /// <summary>Stops a word being marked for the rest of the session, where the system keeps such a list.</summary>
    void Ignore(string word);
}
