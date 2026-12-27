#include <iostream>

#include "{{ident}}/greeting.hpp"

int main() {
    const auto said = {{ident}}::greeting("Ada");
    if (said != "Hello, Ada!") {
        std::cerr << "greeting(\"Ada\") says " << said << "\n";
        return 1;
    }
    return 0;
}
