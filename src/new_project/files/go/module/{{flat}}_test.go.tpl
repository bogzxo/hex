package {{flat}}

import "testing"

func TestGreeting(t *testing.T) {
	if said := Greeting("Ada"); said != "Hello, Ada!" {
		t.Errorf("Greeting(\"Ada\") says %q", said)
	}
}
