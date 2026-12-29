package {{flat}};

import javafx.beans.binding.Bindings;
import javafx.beans.binding.StringBinding;
import javafx.beans.property.IntegerProperty;
import javafx.beans.property.SimpleIntegerProperty;

public class Clicks {
    private final IntegerProperty count = new SimpleIntegerProperty();

    public void add() {
        count.set(count.get() + 1);
    }

    public StringBinding text() {
        return Bindings.createStringBinding(() -> "Clicks: " + count.get(), count);
    }
}
