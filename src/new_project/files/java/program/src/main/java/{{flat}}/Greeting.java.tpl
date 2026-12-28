package {{flat}};

public final class Greeting {
    private Greeting() {}

    /** A line that greets somebody by name. */
    public static String of(String name) {
        return "Hello, " + name + "!";
    }
}
