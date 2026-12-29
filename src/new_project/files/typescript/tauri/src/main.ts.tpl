import { invoke } from "@tauri-apps/api/core";

const form = document.querySelector("form")!;
const name = document.querySelector("input")!;
const answer = document.querySelector("output")!;

form.addEventListener("submit", async (event) => {
  event.preventDefault();
  // Calls greet in src-tauri/src/main.rs.
  answer.textContent = await invoke<string>("greet", { name: name.value });
});
