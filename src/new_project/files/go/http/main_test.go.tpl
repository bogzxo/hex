package main

import (
	"net/http/httptest"
	"strings"
	"testing"
)

func TestGreeting(t *testing.T) {
	response := httptest.NewRecorder()
	routes().ServeHTTP(response, httptest.NewRequest("GET", "/greetings/Ada", nil))
	if said := strings.TrimSpace(response.Body.String()); said != `{"text":"Hello, Ada!"}` {
		t.Errorf("GET /greetings/Ada says %s", said)
	}
}
