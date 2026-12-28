#pragma once

#include <string>
#include <string_view>

namespace {{ident}} {

/// A line that greets somebody by name.
std::string greeting(std::string_view name);

}  // namespace {{ident}}
