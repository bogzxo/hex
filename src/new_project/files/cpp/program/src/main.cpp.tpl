#include <iostream>

#include "{{ident}}/greeting.hpp"

int main() {
    std::cout << {{ident}}::greeting("world") << "\n";
    return 0;
}
