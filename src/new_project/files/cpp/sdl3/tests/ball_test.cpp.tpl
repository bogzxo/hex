#include <cstdio>

#include "{{ident}}/ball.hpp"

int main() {
    Ball ball{.x = 90.0F, .speed = 20.0F};
    ball.move(1.0F, 100.0F, 5.0F);
    if (ball.x != 95.0F || ball.speed != -20.0F) {
        std::fprintf(stderr, "ball_test.cpp:%d: expected 95 and -20, found %g and %g\n", __LINE__, ball.x, ball.speed);
        return 1;
    }
}
