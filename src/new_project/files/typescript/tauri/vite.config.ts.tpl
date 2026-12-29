import { defineConfig } from "vite";

export default defineConfig({
  clearScreen: false,
  // The window asks for the page at this port, as src-tauri/tauri.conf.json says.
  server: { port: 1420, strictPort: true, watch: { ignored: ["**/src-tauri/**"] } },
});
