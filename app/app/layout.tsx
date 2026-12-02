import type { Metadata } from "next";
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
            <strong>Vigil</strong>
            <WalletButton />
          </header>
          <main>{children}</main>
        </WalletProvider>
      </body>
    </html>
  );
}
