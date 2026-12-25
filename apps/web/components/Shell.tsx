"use client";

import Link from "next/link";
import { usePathname, useSearchParams } from "next/navigation";
import { Suspense, useEffect, useState, type ReactNode } from "react";
import { isLocale, LOCALES, LOCALE_NAMES, type Locale } from "@4eve/i18n/format";
import { CatalogProvider, useCatalogs } from "@/lib/catalogs";
import { useOnline } from "@/lib/hooks";
import { useI18n } from "@/lib/i18n";
import { href, switchLocalePath, type Page } from "@/lib/links";
import { PREF_KEYS, writePref } from "@/lib/prefs";
import { Wordmark } from "./Wordmark";

type NavKey = "nav.home" | "nav.search" | "nav.ask" | "nav.connections" | "nav.library" | "nav.preserve" | "nav.about" | "nav.settings";

const NAV: { page: Page; key: NavKey }[] = [
  { page: "", key: "nav.home" },
  { page: "search", key: "nav.search" },
  { page: "ask", key: "nav.ask" },
  { page: "connections", key: "nav.connections" },
  { page: "library", key: "nav.library" },
  { page: "preserve", key: "nav.preserve" },
  { page: "about", key: "nav.about" },
  { page: "settings", key: "nav.settings" },
];

function LanguageLinks({ search }: { search: string }) {
  const { t, locale } = useI18n();
  const pathname = usePathname() ?? `/${locale}/`;
  return (
    <div role="group" aria-label={t("lang.label")} className="flex items-center gap-1 text-sm">
      {LOCALES.map((target: Locale) => {
        const current = locale === target;
        return (
          <a
            key={target}
            // "#lang" marks a deliberate choice; the target page stores it even if this page was not hydrated yet.
            href={`${switchLocalePath(pathname, search, target)}#lang`}
            hrefLang={target}
            lang={target}
            aria-current={current ? "true" : undefined}
            className={`rounded-md px-2 py-1.5 font-semibold no-underline ${current ? "bg-accent-soft text-ink" : "text-accent"}`}
          >
            {LOCALE_NAMES[target]}
          </a>
        );
      })}
    </div>
  );
}

function LanguageLinksWithQuery() {
  const params = useSearchParams();
  const query = params.toString();
  return <LanguageLinks search={query ? `?${query}` : ""} />;
}

function LanguageSwitch() {
  return (
    <Suspense fallback={<LanguageLinks search="" />}>
      <LanguageLinksWithQuery />
    </Suspense>
  );
}

/** Persist a language chosen through a "#lang" link, then remove the marker from the address. */
function RememberLanguage() {
  const { locale } = useI18n();
  useEffect(() => {
    const check = () => {
      if (window.location.hash !== "#lang") return;
      if (isLocale(locale)) writePref(PREF_KEYS.locale, locale);
      window.history.replaceState(window.history.state, "", window.location.pathname + window.location.search);
    };
    check();
    window.addEventListener("hashchange", check);
    return () => window.removeEventListener("hashchange", check);
  }, [locale]);
  return null;
}

function Banners() {
  const { t } = useI18n();
  const online = useOnline();
  const { current } = useCatalogs();
  return (
    <>
      {!online && (
        <div role="status" className="border-b border-warn bg-warn-soft px-4 py-2 text-center text-sm text-ink">
          {t("state.offline")}
        </div>
      )}
      {current?.demo && <div className="border-b border-line bg-amber-soft px-4 py-2 text-center text-sm text-ink">{t("demo.banner")}</div>}
    </>
  );
}

function Footer() {
  const { t, locale, date } = useI18n();
  const { current } = useCatalogs();
  return (
    <footer role="contentinfo" className="mt-16 border-t border-line bg-sunken">
      <div className="mx-auto flex max-w-6xl flex-col gap-2 px-4 py-6 text-sm text-muted sm:px-6">
        <p>{t("footer.privacy")}</p>
        {current && <p>{t("footer.snapshot", { collection: current.title, sequence: current.release.sequence, date: date(current.release.created) })}</p>}
        <p>
          <Link href={href(locale, "about")}>{t("preserve.recovery")}</Link>
          {" · "}
          <Link href={href(locale, "catalogs")}>{t("catalogs.title")}</Link>
          {" · "}
          <Link href={href(locale, "curate")}>{t("nav.curate")}</Link>
        </p>
      </div>
    </footer>
  );
}

function ServiceWorker() {
  useEffect(() => {
    if (process.env.NODE_ENV !== "production" || !("serviceWorker" in navigator)) return;
    navigator.serviceWorker.register("/sw.js", { scope: "/" }).catch(() => {
      // Offline start is unavailable when registration fails (for example on plain-HTTP LAN origins).
    });
  }, []);
  return null;
}

/** Main navigation; the research assistant and the connections are listed only where the node offers them. */
function PrimaryNav({ open, active, onNavigate }: { open: boolean; active: (page: Page) => boolean; onNavigate: () => void }) {
  const { t, locale } = useI18n();
  const { current } = useCatalogs();
  const items = NAV.filter(({ page }) => (page !== "ask" || current?.assistant === true) && (page !== "connections" || current?.graph === true));
  return (
    <nav id="primary-nav" aria-label={t("nav.primary")} className={`${open ? "block" : "hidden"} w-full md:block`}>
      <ul className="flex flex-col gap-1 md:flex-row md:flex-wrap md:gap-2">
        {items.map(({ page, key }) => (
          <li key={key}>
            <Link
              href={href(locale, page)}
              aria-current={active(page) ? "page" : undefined}
              onClick={onNavigate}
              className={`block rounded-md px-3 py-2 font-medium no-underline ${active(page) ? "bg-accent-soft text-ink" : "text-ink hover:bg-sunken"}`}
            >
              {t(key)}
            </Link>
          </li>
        ))}
      </ul>
    </nav>
  );
}

export function Shell({ children }: { children: ReactNode }) {
  const { t, locale } = useI18n();
  const pathname = usePathname() ?? "";
  const [menu, setMenu] = useState(false);
  const active = (page: Page) => {
    const rest = pathname.split("/").slice(2).join("/").replace(/\/$/, "");
    return page === "" ? rest === "" : rest === page || (page === "search" && ["work", "edition", "read", "compare"].includes(rest));
  };
  return (
    <CatalogProvider>
      <a href="#main" className="visually-hidden focus:not-sr-only focus:absolute focus:left-3 focus:top-3 focus:z-50 focus:rounded-md focus:bg-surface focus:px-4 focus:py-2 focus:shadow-lg">
        {t("nav.skip")}
      </a>
      <header role="banner" className="border-b border-line bg-surface">
        <div className="mx-auto flex max-w-6xl flex-wrap items-center justify-between gap-3 px-4 py-3 sm:px-6">
          <Link href={href(locale, "")} className="no-underline" aria-label={`${t("app.name")} – ${t("nav.home")}`}>
            <Wordmark />
          </Link>
          <div className="flex items-center gap-2">
            <LanguageSwitch />
            <button type="button" className="btn btn-sm md:hidden" aria-expanded={menu} aria-controls="primary-nav" onClick={() => setMenu((m) => !m)}>
              {t("nav.menu")}
            </button>
          </div>
          <PrimaryNav open={menu} active={active} onNavigate={() => setMenu(false)} />
        </div>
      </header>
      <Banners />
      <main id="main" tabIndex={-1} className="mx-auto w-full max-w-6xl px-4 py-6 outline-none sm:px-6 sm:py-8">
        {children}
      </main>
      <Footer />
      <ServiceWorker />
      <RememberLanguage />
    </CatalogProvider>
  );
}
