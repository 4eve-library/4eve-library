import type { Metadata } from "next";
import { isRouteLocale, translate, type MessageKey } from "@4eve/i18n";

export function pageMetadata(key: MessageKey) {
  return async ({ params }: { params: Promise<{ locale: string }> }): Promise<Metadata> => {
    const { locale } = await params;
    return { title: translate(isRouteLocale(locale) ? locale : "en", key) };
  };
}