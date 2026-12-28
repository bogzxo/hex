import std.stdio : writeln;

string greeting(string name)
{
    return "Hello, " ~ name ~ "!";
}

unittest
{
    assert(greeting("Ada") == "Hello, Ada!");
}

version (unittest)
{
}
else
{
    void main()
    {
        writeln(greeting("world"));
    }
}
