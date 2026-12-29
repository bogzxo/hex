package {{flat}};

import static org.junit.jupiter.api.Assertions.assertEquals;

import org.junit.jupiter.api.Test;

class ClicksTest {
    @Test
    void countsClicks() {
        var clicks = new Clicks();
        clicks.add();
        assertEquals("Clicks: 1", clicks.text().get());
    }
}
