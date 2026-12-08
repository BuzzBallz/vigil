import { cookies } from "next/headers";

import { VIEW_COOKIE, viewOf } from "./view.ts";
import type { View } from "./view.ts";

/** The visitor's view, from the cookie the header's switch writes. Server components only. */
export async function currentView(): Promise<View> {
  return viewOf((await cookies()).get(VIEW_COOKIE)?.value);
}
