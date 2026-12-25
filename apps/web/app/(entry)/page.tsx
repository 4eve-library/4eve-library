import { Mark } from "@/components/Wordmark";
import { ENTRY_REDIRECT_SCRIPT } from "@/lib/pref-keys";

// Opens English unless a language was chosen on this device (browser language is ignored).
export default function Entry() {
  return (
    <main className="mx-auto flex min-h-dvh max-w-xl flex-col items-center justify-center gap-4 p-6 text-center">
      <Mark size={56} />
      <h1 className="font-serif text-3xl font-semibold">4Eve Library</h1>
      <p>
        <a href="/en/">Continue in English</a>
        {" · "}
        <a href="/ro/" lang="ro" hrefLang="ro">
          Continuă în română
        </a>
      </p>
      <script dangerouslySetInnerHTML={{ __html: ENTRY_REDIRECT_SCRIPT }} />
    </main>
  );
}
