#include "{{ident}}/greeting.hpp"

#include <fmt/format.h>

std::string greeting(std::string_view name) {
    return fmt::format("Hello, {}!", name);
}
