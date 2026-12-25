import type { ReactNode } from "react";
import { PREPAINT_SCRIPT } from "@/lib/pref-keys";
import "../globals.css";

export const metadata = { title: "4Eve Library", referrer: "no-referrer" as const, manifest: "/manifest.webmanifest" };

export default function EntryLayout({ children }: { children: ReactNode }) {
  return (
    <html lang="en" dir="ltr" suppressHydrationWarning>
      <head>
        <script dangerouslySetInnerHTML={{ __html: PREPAINT_SCRIPT }} />
      </head>
      <body className="bg-paper text-ink">{children}</body>
    </html>
  );
}
