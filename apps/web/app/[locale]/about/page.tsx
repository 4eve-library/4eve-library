import { isRouteLocale, translate, type MessageKey } from "@4eve/i18n";
import { PrintButton } from "@/components/MiscViews";
import { pageMetadata } from "@/lib/metadata";

export const generateMetadata = pageMetadata("about.title");

export default async function AboutPage({ params }: { params: Promise<{ locale: string }> }) {
  const { locale } = await params;
  const l = isRouteLocale(locale) ? locale : "en";
  const t = (key: MessageKey) => translate(l, key);
  const steps: MessageKey[] = ["about.step1", "about.step2", "about.step3", "about.step4", "about.step5"];
  return (
    <article className="max-w-3xl">
      <h1 className="font-serif text-3xl font-semibold">{t("about.title")}</h1>
      <p className="mt-4 text-lg">{t("about.p1")}</p>
      <p className="mt-3">{t("about.p2")}</p>
      <p className="mt-3 text-muted">{t("about.limits")}</p>
      <section aria-labelledby="recovery" className="card mt-8 p-5 print:border-0 print:p-0">
        <h2 id="recovery" className="font-serif text-2xl font-semibold">
          {t("about.recovery")}
        </h2>
        <ol className="mt-3 list-decimal space-y-3 ps-6">
          {steps.map((s) => (
            <li key={s} className="break-words">
              {t(s)}
            </li>
          ))}
        </ol>
        <p className="mt-4 text-sm text-muted">{t("about.offlineCopy")}</p>
        <div className="mt-4">
          <PrintButton />
        </div>
      </section>
    </article>
  );
}
