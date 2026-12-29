import express from "express";

export const app = express();

app.get("/", (_request, response) => {
  response.send("Hello, world!");
});

app.get("/greetings/:name", (request, response) => {
  response.json({ text: `Hello, ${request.params.name}!` });
});
