package {{flat}};

import static org.springframework.test.web.servlet.request.MockMvcRequestBuilders.get;
import static org.springframework.test.web.servlet.result.MockMvcResultMatchers.content;

import org.junit.jupiter.api.Test;
import org.springframework.beans.factory.annotation.Autowired;
import org.springframework.boot.webmvc.test.autoconfigure.WebMvcTest;
import org.springframework.test.web.servlet.MockMvc;

@WebMvcTest(Greetings.class)
class GreetingsTest {
    @Autowired
    private MockMvc server;

    @Test
    void greetsByName() throws Exception {
        server.perform(get("/greetings/Ada")).andExpect(content().json("{\"text\":\"Hello, Ada!\"}"));
    }
}
