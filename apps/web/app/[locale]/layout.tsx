import type { Metadata, Viewport } from "next";
import { notFound } from "next/navigation";
import type { ReactNode } from "react";
import { ROUTE_LOCALES, intlLocale, isRouteLocale, messagesFor, translate } from "@4eve/i18n";
import { Shell } from "@/components/Shell";
import { I18nProvider } from "@/lib/i18n";
import { PREPAINT_SCRIPT } from "@/lib/pref-keys";
import "../globals.css";

export const dynamicParams = false;

export function generateStaticParams() {
  return ROUTE_LOCALES.map((locale) => ({ locale }));
}

export async function generateMetadata({ params }: { params: Promise<{ locale: string }> }): Promise<Metadata> {
  const { locale } = await params;
  const l = isRouteLocale(locale) ? locale : "en";
  return {
    title: { default: translate(l, "app.name"), template: `%s · ${translate(l, "app.name")}` },
    description: translate(l, "app.tagline"),
    applicationName: "4Eve Library",
    referrer: "no-referrer",
    manifest: "/manifest.webmanifest",
    icons: { icon: [{ url: "/icons/icon.svg", type: "image/svg+xml" }], apple: "/icons/icon-192.png" },
    robots: locale === "en-XA" ? { index: false, follow: false } : undefined,
    formatDetection: { telephone: false },
  };
}

export const viewport: Viewport = {
  width: "device-width",
  initialScale: 1,
  colorScheme: "light dark",
  themeColor: "#0b5a5b",
};

export default async function LocaleLayout({ children, params }: { children: ReactNode; params: Promise<{ locale: string }> }) {
  const { locale } = await params;
  if (!isRouteLocale(locale)) notFound();
  return (
    <html lang={intlLocale(locale)} dir="ltr" suppressHydrationWarning>
      <head>
        <script dangerouslySetInnerHTML={{ __html: PREPAINT_SCRIPT }} />
      </head>
      <body className="flex min-h-dvh flex-col bg-paper text-ink antialiased">
        <I18nProvider locale={locale} messages={messagesFor(locale)}>
          <Shell>{children}</Shell>
        </I18nProvider>
      </body>
    </html>
  );
}
