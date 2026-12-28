#include <stdio.h>

#include "{{ident}}/greeting.h"

int main(void) {
    char line[64];
    {{ident}}_greeting(line, sizeof line, "world");
    puts(line);
    return 0;
}
