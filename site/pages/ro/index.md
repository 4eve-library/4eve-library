---
title: 4Eve Library în română
hide:
  - navigation
  - toc
---

<div class="fe-hero" markdown>

![](../assets/logo.svg){ width="96" height="96" }

# 4Eve Library

<p class="fe-tagline">Citește azi. Păstrează pentru mâine.</p>

<p class="fe-lead">O bibliotecă digitală publică pe care și alți oameni decât fondatorii ei o pot
verifica, recupera, reconstrui și citi offline. Fiecare catalog este o versiune semnată pe care
oricine o poate copia; o referință de încredere obținută separat ajunge pentru a verifica o copie și
a recupera ce conține.</p>

[:material-download: Descarcă {{version}}](download.md){ .md-button .md-button--primary }
[:material-rocket-launch-outline: Primii pași (engleză)](../get-started.md){ .md-button }
[:material-file-document-outline: Specificația (engleză)](../spec/README.md){ .md-button }

<p class="fe-note">Software liber pentru Windows, macOS, Linux și Android · interfață în română și
engleză · <a href="../">English</a></p>

</div>

## Ce face

<div class="grid cards" markdown>

-   :material-book-open-page-variant-outline:{ .lg .middle } **Citești oriunde, și offline**

    ---

    În browser, în aplicația pentru calculator sau în aplicația Android, în română sau în engleză.
    Fiecare fișier este verificat față de versiunea semnată înainte de a fi afișat, și atunci când a
    fost salvat pentru mai târziu.

-   :material-shield-check-outline:{ .lg .middle } **Verifici orice copie**

    ---

    Cu o referință de încredere obținută separat, oricine poate audita o copie, poate găsi ce lipsește
    sau a fost modificat și poate restaura originalele exacte din copii deteriorate.

-   :material-lifebuoy:{ .lg .middle } **Recuperare fără fondatori**

    ---

    Un verificator Python scris independent și un cititor offline însoțesc fiecare pachet; un
    succesor poate reconstrui căutarea și poate continua o colecție sub propriul nume.

-   :material-account-group-outline:{ .lg .middle } **Colecții îngrijite împreună**

    ---

    Import pregătit și revizuit, aprobare de către mai mulți custozi, retrageri, corecturi și cazuri de
    drepturi aplicate imediat căutării, servirii și exporturilor.

-   :material-lan:{ .lg .middle } **Copii în multe locuri**

    ---

    Nodurile de bibliotecă păstrează colecțiile celorlalte ca oglinzi verificate, măsoară unde se află
    copiile și se opresc la versiuni contradictorii până decide un om.

-   :material-file-tree-outline:{ .lg .middle } **Formate deschise**

    ---

    Un format de schimb documentat, cu vectori de test publici; pachete BagIt, OCFL și PREMIS; import
    din MARCXML, Dublin Core, CSV, OAI-PMH, OPDS și IIIF.

</div>

## Arată așa

<div class="fe-shots" markdown>

![Pagina principală a bibliotecii demonstrative, în română](../docs/screenshots/1280-home-ro.png)

![Rezultatele unei căutări](../docs/screenshots/1280-search.png)

![Citirea unei ediții](../docs/screenshots/1280-reader.png)

![Pagina principală pe un telefon](../docs/screenshots/360-home.png)

</div>

<p class="fe-note">Capturi făcute de testele din browser pe biblioteca demonstrativă, ale cărei opere
și metadate sunt exemple fictive.</p>

## Încearcă în două minute

[Descarcă](download.md#cli) arhiva pentru linia de
comandă potrivită calculatorului tău, dezarhiveaz-o și, în folderul ei:

```sh
./4eve demo --workdir demo                   # .\4eve.exe pe Windows
./4eve serve --root demo/library --web web   # apoi deschide http://127.0.0.1:8080/
```

`demo` construiește o bibliotecă de exemplu, deteriorează intenționat copii, le auditează și le
restaurează, apoi lasă un exercițiu de recuperare pe care îl poți repeta de mână
([ghidul, în engleză](../get-started.md#first-recovery-exercise)). Interfața web pornește în engleză;
alege *Română* din antet, iar alegerea este reținută pe acel dispozitiv.

## Stadiu

Aceasta este versiunea {{version}}. Ce a fost verificat, pe ce platforme și cum, precum și ce lipsește
încă, se află în [Stadiu și dovezi](../docs/STATUS.md) (în engleză). Documentația completă este în
engleză. Întrebările și problemele se raportează pe
[GitHub](https://github.com/4eve-library/4eve-library/issues); problemele de securitate,
[în privat](../SECURITY.md).
