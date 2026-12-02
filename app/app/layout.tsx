import type { Metadata } from "next";
import Link from "next/link";
import type { ReactNode } from "react";

import { WalletButton, WalletProvider } from "../components/wallet.tsx";
import "./globals.css";

export const metadata: Metadata = {
  title: "Vigil",
  description: "Stock tokens as margin on Phoenix perps",
};

export default function RootLayout({ children }: { readonly children: ReactNode }): ReactNode {
  return (
    <html lang="en">
      <body>
        <WalletProvider>
          <header>
            <nav>
              <strong>Vigil</strong>
              <Link href="/">Home</Link>
              <Link href="/borrow">Borrow</Link>
              <Link href="/borrow/clock">Clock</Link>
              <Link href="/lend">Lend</Link>
              <Link href="/judge">Judge</Link>
              <Link href="/risk">Risk</Link>
            </nav>
            <WalletButton />
          </header>
          <main>{children}</main>
        </WalletProvider>
      </body>
    </html>
  );
}
