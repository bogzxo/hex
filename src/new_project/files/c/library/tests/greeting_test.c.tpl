#include <stdio.h>
#include <string.h>

#include "{{ident}}/greeting.h"

int main(void) {
    char line[64];
    {{ident}}_greeting(line, sizeof line, "Ada");
    if (strcmp(line, "Hello, Ada!") != 0) {
        fprintf(stderr, "the greeting of Ada is %s\n", line);
        return 1;
    }
    return 0;
}
