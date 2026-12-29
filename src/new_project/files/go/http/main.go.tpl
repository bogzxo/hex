package main

import (
	"encoding/json"
	"log"
	"net/http"
)

func main() {
	const address = "localhost:8080"
	log.Printf("Listening on http://%s", address)
	log.Fatal(http.ListenAndServe(address, routes()))
}

func routes() http.Handler {
	mux := http.NewServeMux()
	mux.HandleFunc("GET /{$}", func(w http.ResponseWriter, r *http.Request) {
		w.Write([]byte("Hello, world!"))
	})
	mux.HandleFunc("GET /greetings/{name}", greeting)
	return mux
}

func greeting(w http.ResponseWriter, r *http.Request) {
	w.Header().Set("Content-Type", "application/json")
	json.NewEncoder(w).Encode(map[string]string{"text": "Hello, " + r.PathValue("name") + "!"})
}
