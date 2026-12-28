const button = document.querySelector("button");
const count = document.querySelector("output");
let pressed = 0;

button.addEventListener("click", () => {
  pressed += 1;
  count.textContent = String(pressed);
});
