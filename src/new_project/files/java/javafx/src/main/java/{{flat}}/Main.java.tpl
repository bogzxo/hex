package {{flat}};

import javafx.application.Application;
import javafx.geometry.Pos;
import javafx.scene.Scene;
import javafx.scene.control.Button;
import javafx.scene.control.Label;
import javafx.scene.layout.VBox;
import javafx.stage.Stage;

public class Main extends Application {
    public static void main(String[] arguments) {
        launch(arguments);
    }

    @Override
    public void start(Stage stage) {
        var clicks = new Clicks();
        var button = new Button();
        button.textProperty().bind(clicks.text());
        button.setOnAction(event -> clicks.add());
        var column = new VBox(16, new Label({{json}}), button);
        column.setAlignment(Pos.CENTER);
        stage.setTitle({{json}});
        stage.setScene(new Scene(column, 640, 400));
        stage.show();
    }
}
