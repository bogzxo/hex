#include "{{ident}}/greeting.hpp"

std::string greeting(std::string_view name) {
    return "Hello, " + std::string(name) + "!";
}
