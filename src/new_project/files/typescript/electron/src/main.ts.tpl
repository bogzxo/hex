import { app, BrowserWindow } from "electron";
import path from "node:path";

async function open(): Promise<void> {
  const window = new BrowserWindow({
    width: 900,
    height: 600,
    webPreferences: { preload: path.join(__dirname, "preload.js") },
  });
  await window.loadFile("index.html");
}

app.whenReady().then(open);

app.on("activate", () => {
  if (BrowserWindow.getAllWindows().length === 0) void open();
});

app.on("window-all-closed", () => {
  if (process.platform !== "darwin") app.quit();
});
