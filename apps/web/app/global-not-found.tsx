import { Mark } from "@/components/Wordmark";
import "./globals.css";

export const metadata = { title: "Not found · 4Eve Library", referrer: "no-referrer" as const };

// Bilingual because unmatched URLs have no locale.
export default function GlobalNotFound() {
  return (
    <html lang="en" dir="ltr">
      <body className="bg-paper text-ink">
        <main className="mx-auto flex min-h-dvh max-w-xl flex-col items-center justify-center gap-4 p-6 text-center">
          <Mark size={56} />
          <h1 className="font-serif text-3xl font-semibold">Page not found</h1>
          <p>
            <a href="/en/">Go to the library home</a>
          </p>
          <div lang="ro">
            <h2 className="font-serif text-xl font-semibold">Pagina nu a fost găsită</h2>
            <p>
              <a href="/ro/" hrefLang="ro">
                Mergi la pagina principală a bibliotecii
              </a>
            </p>
          </div>
        </main>
      </body>
    </html>
  );
}
