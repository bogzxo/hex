namespace {{pascal}};

/// Counts the words in some lines.
func words_in(lines: list<text>): int => lines.map(line => regex.find_all("\\S+", line).length).sum();

/// A command in the palette, Ctrl+Shift+P. `hex.` has everything else that an extension can do.
@command("Count Words")
func count_words() {
    let selected = hex.selection()?.text ?? "";
    let lines = selected != "" ? [selected] : hex.lines() ?? [];
    hex.say($"{words_in(lines)} words");
}
