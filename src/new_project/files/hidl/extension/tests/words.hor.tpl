namespace {{pascal}}.Tests;

using {{pascal}};

test "several blanks part words once" { assert words_in(["  coins and   stars ", ""]) == 3; }
