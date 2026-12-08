import { cookies } from "next/headers";
import type { Metadata, Viewport } from "next";
import { IBM_Plex_Mono, IBM_Plex_Sans, Jost } from "next/font/google";
import type { ReactNode } from "react";

import { DemoProvider } from "../components/demo/demo-book.tsx";
import { SiteFooter } from "../components/shell/site-footer.tsx";
import { SiteHeader } from "../components/shell/site-header.tsx";
import { WalletProvider } from "../components/wallet.tsx";
import { loadClock, themeAt } from "../lib/clock.ts";
import { VIEW_COOKIE, viewOf } from "../lib/view.ts";
import "./globals.css";

const jost = Jost({ subsets: ["latin"], weight: ["400", "500"], variable: "--font-jost" });
const plexSans = IBM_Plex_Sans({
  subsets: ["latin"],
  weight: ["400", "600"],
  variable: "--font-plex-sans",
});
const plexMono = IBM_Plex_Mono({
  subsets: ["latin"],
  weight: ["400", "500"],
  variable: "--font-plex-mono",
});

export const metadata: Metadata = {
  metadataBase: new URL(process.env["NEXT_PUBLIC_SITE_URL"] ?? "http://localhost:3000"),
  title: "Vigil",
  description: "Stock tokens as margin on Phoenix perps",
  icons: {
    icon: [
      { url: "/favicon.svg", type: "image/svg+xml" },
      { url: "/favicon.ico", sizes: "48x48" },
    ],
    apple: "/apple-touch-icon.png",
  },
  manifest: "/site.webmanifest",
  openGraph: { images: [{ url: "/og-image.png", width: 1200, height: 630 }] },
  twitter: { card: "summary_large_image" },
};

export const viewport: Viewport = { themeColor: "#15110E" };

// The theme follows the session in force at the request.
export const dynamic = "force-dynamic";

export default async function RootLayout({
  children,
}: {
  readonly children: ReactNode;
}): Promise<ReactNode> {
  const clock = await loadClock();
  const serverNow = Math.floor(Date.now() / 1000);
  const jar = await cookies();
  const saved = jar.get("vigil-theme")?.value;
  const view = viewOf(jar.get(VIEW_COOKIE)?.value);
  const choice = saved === "light" || saved === "dark" ? saved : "auto";
  const theme = choice === "auto" ? themeAt(clock, serverNow) : choice;
  return (
    <html
      lang="en"
      data-theme={theme}
      data-locked={choice === "auto" ? undefined : ""}
      className={`${jost.variable} ${plexSans.variable} ${plexMono.variable}`}
    >
      <body>
        <WalletProvider>
          <DemoProvider>
            <SiteHeader choice={choice} view={view} />
            <main>{children}</main>
            <SiteFooter
              calendar={clock.status === "ok" ? clock.calendar : null}
              serverNow={serverNow}
              view={view}
            />
          </DemoProvider>
        </WalletProvider>
      </body>
    </html>
  );
}
