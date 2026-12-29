package {{flat}};

import org.springframework.web.bind.annotation.GetMapping;
import org.springframework.web.bind.annotation.PathVariable;
import org.springframework.web.bind.annotation.RestController;

@RestController
public class Greetings {
    public record Greeting(String text) {}

    @GetMapping("/")
    public String index() {
        return "Hello, world!";
    }

    @GetMapping("/greetings/{name}")
    public Greeting greeting(@PathVariable("name") String name) {
        return new Greeting("Hello, " + name + "!");
    }
}
