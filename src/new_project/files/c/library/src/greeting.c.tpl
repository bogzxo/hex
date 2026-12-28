#include "{{ident}}/greeting.h"

#include <stdio.h>

int {{ident}}_greeting(char *line, size_t size, const char *name) {
    return snprintf(line, size, "Hello, %s!", name);
}
