namespace {{pascal}}.Tests;

using {{pascal}};

func test_several_blanks_part_words_once(): bool => words_in(["  coins and   stars ", ""]) == 3;
