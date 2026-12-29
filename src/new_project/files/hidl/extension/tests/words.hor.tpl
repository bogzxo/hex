namespace {{pascal}}.Tests;

using {{pascal}};

test "several spaces separate two words once" {
    assert words_in(["  coins and   stars ", ""]) == 3;
}
