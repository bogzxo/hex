namespace {{pascal}};

/// How many words there are in some lines.
func words_in(lines: list<text>): int {
    var count = 0;
    for line in lines {
        for word in core.text.split(line, " ") {
            if (core.text.trim(word) != "") {
                count += 1;
            }
        }
    }
    return count;
}

// Hex shows it in the palette, Ctrl+Shift+P. Everything else that an extension can do stands behind `hex.` as well.
@command("Count the Words")
func count_words() {
    let selected = hex.selection()?.text ?? "";
    let lines = if (selected != "") { [selected] } else { hex.lines() ?? [] };
    hex.say($"{words_in(lines)} words");
}
