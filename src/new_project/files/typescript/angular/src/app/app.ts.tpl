import { Component, signal } from "@angular/core";

@Component({
  selector: "app-root",
  templateUrl: "./app.html",
})
export class App {
  protected readonly count = signal(0);

  protected add(): void {
    this.count.update((count) => count + 1);
  }
}
