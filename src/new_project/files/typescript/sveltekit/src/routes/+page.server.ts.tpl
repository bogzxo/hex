import { greeting } from "#lib/greeting.ts";

import type { PageServerLoad } from "./$types";

export const load: PageServerLoad = ({ url }) => {
  return { text: greeting(url.searchParams.get("name") ?? "world") };
};
