let count = 0;
const button = document.getElementById("add")!;

button.addEventListener("click", () => {
  count += 1;
  button.textContent = `Clicks: ${count}`;
});

const versions = (window as unknown as { versions: { electron: string } }).versions;
document.getElementById("versions")!.textContent = `Electron ${versions.electron}`;
