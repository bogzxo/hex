#pragma once

struct Ball {
    float x = 100.0F;
    float speed = 240.0F;

    /// Moves it and turns it around at the edges.
    void move(float seconds, float width, float size) {
        x += speed * seconds;
        if (x < 0.0F || x + size > width) {
            x = x < 0.0F ? 0.0F : width - size;
            speed = -speed;
        }
    }
};
