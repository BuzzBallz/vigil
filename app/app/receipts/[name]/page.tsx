import type { Metadata } from "next";
import Link from "next/link";
import { notFound } from "next/navigation";
import type { ReactNode } from "react";

import { readReceiptText } from "../../../lib/receipts.ts";

export const dynamic = "force-dynamic";
export const metadata: Metadata = { title: "Receipt" };

export default async function Receipt({
  params,
}: {
  readonly params: Promise<{ readonly name: string }>;
}): Promise<ReactNode> {
  const { name } = await params;
  const text = await readReceiptText(name);
  if (text === null) notFound();
  return (
    <>
      <h1>Receipt</h1>
      <p>
        <Link href="/risk">Back to Risk</Link>
      </p>
      <pre className="receipt-text">{text}</pre>
    </>
  );
}
