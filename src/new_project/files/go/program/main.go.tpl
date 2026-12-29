package main

import "fmt"

func main() {
	fmt.Println(Greeting("world"))
}

// Greeting is a line that greets somebody by name.
func Greeting(name string) string {
	return "Hello, " + name + "!"
}
