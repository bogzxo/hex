module greetings;

string greeting(string name)
{
    return "Hello, " ~ name ~ "!";
}

unittest
{
    assert(greeting("Ada") == "Hello, Ada!");
}
