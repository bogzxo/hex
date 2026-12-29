package main

import (
	"strings"
	"testing"
)

func TestGreet(t *testing.T) {
	var out strings.Builder
	command := root()
	command.SetOut(&out)
	command.SetArgs([]string{"greet", "Ada", "--loud"})
	if err := command.Execute(); err != nil {
		t.Fatal(err)
	}
	if out.String() != "HELLO, ADA!\n" {
		t.Errorf("greet Ada --loud says %q", out.String())
	}
}
