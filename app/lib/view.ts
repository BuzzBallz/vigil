/**
 * Which books the app pages show. "demo" is the fictional account of `demo.ts`, on the real weights, the live
 * clock and Phoenix's marks. "mainnet" is the chain, where the pool has been empty since the launch was exited
 * on 7 Dec 2026. The header's switch writes the choice in a cookie that the server reads. Without a cookie
 * the deployment decides: the demo, unless it sets NEXT_PUBLIC_DEMO_DATA=0.
 */
export type View = "demo" | "mainnet";

export const VIEW_COOKIE = "vigil-view";

export const DEFAULT_VIEW: View = process.env["NEXT_PUBLIC_DEMO_DATA"] === "0" ? "mainnet" : "demo";

/** A saved choice that is neither view counts as none. */
export function viewOf(saved: string | undefined, fallback: View = DEFAULT_VIEW): View {
  return saved === "demo" || saved === "mainnet" ? saved : fallback;
}

/** The cookie the switch writes: a year, the whole site. */
export function viewCookie(view: View): string {
  return `${VIEW_COOKIE}=${view}; path=/; max-age=31536000; samesite=lax`;
}
