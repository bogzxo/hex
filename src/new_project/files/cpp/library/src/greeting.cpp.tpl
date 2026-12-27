#include "{{ident}}/greeting.hpp"

namespace {{ident}} {

std::string greeting(std::string_view name) {
    return "Hello, " + std::string(name) + "!";
}

}  // namespace {{ident}}
