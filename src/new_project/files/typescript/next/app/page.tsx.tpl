import { greeting } from "../lib/greeting";
import { Counter } from "./counter";

export default async function Page({ searchParams }: { searchParams: Promise<{ name?: string }> }) {
  const { name } = await searchParams;
  return (
    <main>
      <h1>{greeting(name ?? "world")}</h1>
      <Counter />
    </main>
  );
}
