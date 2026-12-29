#pragma once

#include <stddef.h>

/// Writes a line that greets somebody by name into `line`, at most `size` bytes with the zero at its end. Gives how long the
/// whole line is.
int {{ident}}_greeting(char *line, size_t size, const char *name);
