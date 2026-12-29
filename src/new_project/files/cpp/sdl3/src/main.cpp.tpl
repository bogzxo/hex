#include <SDL3/SDL.h>
#include <SDL3/SDL_main.h>

#include "{{ident}}/ball.hpp"

int main(int, char**) {
    constexpr float size = 48.0F;
    SDL_Window* window = nullptr;
    SDL_Renderer* renderer = nullptr;
    if (!SDL_Init(SDL_INIT_VIDEO) || !SDL_CreateWindowAndRenderer("{{kebab}}", 800, 450, SDL_WINDOW_RESIZABLE, &window, &renderer)) {
        SDL_Log("Can't open a window: %s", SDL_GetError());
        return 1;
    }
    SDL_SetRenderVSync(renderer, 1);

    Ball ball;
    Uint64 last = SDL_GetTicksNS();
    for (bool runs = true; runs;) {
        for (SDL_Event event; SDL_PollEvent(&event);) {
            runs = runs && event.type != SDL_EVENT_QUIT;
        }
        const Uint64 now = SDL_GetTicksNS();
        int width = 0;
        int height = 0;
        SDL_GetRenderOutputSize(renderer, &width, &height);
        ball.move(static_cast<float>(now - last) / 1e9F, static_cast<float>(width), size);
        last = now;

        SDL_SetRenderDrawColor(renderer, 24, 26, 32, 255);
        SDL_RenderClear(renderer);
        SDL_SetRenderDrawColor(renderer, 90, 160, 255, 255);
        const SDL_FRect area{ball.x, (static_cast<float>(height) - size) / 2.0F, size, size};
        SDL_RenderFillRect(renderer, &area);
        SDL_RenderPresent(renderer);
    }
    SDL_Quit();
}
