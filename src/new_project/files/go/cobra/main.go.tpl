package main

import (
	"os"
	"strings"

	"github.com/spf13/cobra"
)

func main() {
	if err := root().Execute(); err != nil {
		os.Exit(1)
	}
}

func root() *cobra.Command {
	root := &cobra.Command{Use: "{{kebab}}", Short: "What it is for, in one line"}
	root.AddCommand(greet())
	return root
}

func greet() *cobra.Command {
	var loud bool
	command := &cobra.Command{
		Use:   "greet NAME",
		Short: "Greets somebody by name",
		Args:  cobra.ExactArgs(1),
		Run: func(command *cobra.Command, arguments []string) {
			text := "Hello, " + arguments[0] + "!"
			if loud {
				text = strings.ToUpper(text)
			}
			command.Println(text)
		},
	}
	command.Flags().BoolVar(&loud, "loud", false, "in capital letters")
	return command
}
