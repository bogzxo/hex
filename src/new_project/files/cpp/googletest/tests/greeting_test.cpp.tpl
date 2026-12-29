#include <gtest/gtest.h>

#include "{{ident}}/greeting.hpp"

TEST(Greeting, GreetsByName) {
    EXPECT_EQ(greeting("Ada"), "Hello, Ada!");
}
