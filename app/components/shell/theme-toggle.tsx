"use client";

import { useRouter } from "next/navigation";
import type { ReactNode } from "react";

const NEXT = { auto: "dark", dark: "light", light: "auto" } as const;
type Choice = keyof typeof NEXT;

/** Auto follows the market session; Dark and Light pin the theme in a cookie the layout reads. */
export function ThemeToggle({ choice }: { readonly choice: Choice }): ReactNode {
  const router = useRouter();
  const next = NEXT[choice];
  return (
    <button
      type="button"
      className="theme-toggle"
      aria-label={`Theme: ${choice}. Switch to ${next}.`}
      onClick={() => {
        document.cookie =
          next === "auto"
            ? "vigil-theme=; path=/; max-age=0"
            : `vigil-theme=${next}; path=/; max-age=31536000; samesite=lax`;
        if (next !== "auto") {
          document.documentElement.dataset["theme"] = next;
          document.documentElement.dataset["locked"] = "";
        } else {
          delete document.documentElement.dataset["locked"];
        }
        router.refresh();
      }}
    >
      {choice === "auto" ? "Auto" : choice === "dark" ? "Dark" : "Light"}
    </button>
  );
}
