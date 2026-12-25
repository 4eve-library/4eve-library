# App stores

What each app store needs, what this repository already provides, and what only the owner can do:
accounts, fees, identity checks and a few decisions that become permanent at the first upload.
Status on 2026-12-25: no store listing exists yet. Every app is also published, free, on the
project's [download page](https://4eve-library.github.io/4eve-library/download/).

## Ready in the repository

| What stores ask for | Where |
| --- | --- |
| Privacy policy (a public address, and a link inside the app) | <https://4eve-library.github.io/4eve-library/privacy/> and [in Romanian](https://4eve-library.github.io/4eve-library/ro/privacy/) (`site/pages/privacy.md`); linked from the Android app's Settings |
| Website and support | <https://4eve-library.github.io/4eve-library/>; questions and bugs at <https://github.com/4eve-library/4eve-library/issues> |
| Listing texts in English and Romanian (name, short and full description, release notes) | `apps/mobile/fastlane/metadata/android/<locale>/` (the layout fastlane supply and F-Droid read) |
| Icon (512 x 512), feature graphic (1024 x 500), phone screenshots (1080 x 1920) | `.../images/`: screenshots come from `ANDROID_SERIAL=emulator-NNNN node apps/mobile/tests/mobile.e2e.mjs --apk <apk> --screenshots apps/mobile/fastlane/metadata/android`, then `node scripts/store-graphics.mjs` draws the feature graphics and flattens the screenshots to RGB |
| Android App Bundle (`.aab`), signed with the project's key | every GitHub release (`4eve-android-X.Y.Z.aab`), built and attested by the release workflow |
| iOS build | `app.json` (bundle identifier, export compliance, local networking); `.github/workflows/ios.yml` builds the app for the simulator with Xcode 26 and checks that it starts |

## Missing: a library reviewers can open

The app opens on a screen that asks for a library address and shows nothing without one. Google's
and Apple's reviewers must be able to use it (Apple's guideline 2.1), so a **public library node
over HTTPS** with the demo collection is needed before the first submission: for example the
container image (`deploy/README.md`) on a small host, `4eve demo` for the content (clearly labeled
as sample works), behind HTTPS on a domain or the host's own address. Its address goes into the
review notes (Google Play: *App content → App access*; App Store Connect: *App Review Information*),
and the same node lets people try the app. This is an owner decision: it costs money and someone
keeps it running.

## Decisions before the first upload

1. **Identifier.** `io.github.dragoscv.foureve` (ADR-0022) becomes permanent in Google Play and the App
   Store at the first upload. Keep it, or choose another before then.
2. **Publisher.** A store shows the developer account's name: a personal account shows the person's
   name; an organization account (which needs a D-U-N-S number) shows the organization's.
3. **Android signing in Google Play** (below): share the project's key with Play (recommended), or
   let Google create a separate one.

## Google Play (Android)

The owner:

1. Creates a [Google Play Console](https://play.google.com/console) developer account (a one-time
   fee and identity verification). New personal accounts must run a closed test with at least 12
   testers for 14 days before they can publish to everyone; organization accounts need a D-U-N-S
   number.
2. Creates the app: package `io.github.dragoscv.foureve`, default language English (United States),
   free.
3. Chooses app signing. Recommended: *use your own key* and upload the project's release key
   (`%USERPROFILE%\.4eve-signing\4eve-android-release.p12`, alias `foureve`) encrypted with
   Google's PEPK tool, as Play Console explains at that step. Play's copies and the APK on GitHub
   then share one signature: people can move between them, and the fingerprint published in
   `apps/mobile/release-certificate.txt` stays true. If Google creates the key instead, Play's app
   is a different app for Android, and the GitHub APK can neither update it nor be updated by it.
   The release workflow signs the `.aab` with the same key, which Play accepts as the upload key; a
   separate upload key can be registered later (*Test and release → App integrity*).
4. Uploads `4eve-android-X.Y.Z.aab` from the GitHub release to a testing track, then to production.
5. Fills in the store listing from `apps/mobile/fastlane/metadata/android` (or uploads it with
   `fastlane supply`): category *Books & Reference*, contact email (shown publicly), website and
   the privacy policy address.
6. Fills in *App content*. Facts for the forms:
   * **Data safety:** the developer receives no data; the app has no account, analytics, ads or
     crash reporting. It sends requests (search words, the editions opened) only to the library
     address the person enters, keeps the address, language and saved editions on the device, and
     excludes them from device backups. Only the Internet permission is used.
   * **Content rating:** an e-reader and catalog; content comes from the libraries a person chooses;
     no communication between users, no purchases, no location.
   * **Ads:** none. **Target audience:** a choice for the owner (the app collects nothing from anyone).
   * **App access:** the public library address above.

Google also requires, country by country since September 2026, that apps installed on certified
Android devices come from verified developers, including apps downloaded outside Play such as the
APK on GitHub. Registering the package name and the release key in Google's developer verification
keeps the GitHub APK installable everywhere; check Google's current schedule.

## F-Droid

Free, and close to the project's values: F-Droid builds the app from source and publishes it in
its own repository. It reads the listing from `apps/mobile/fastlane/metadata/android`. Inclusion
starts with a merge request to [fdroiddata](https://gitlab.com/fdroid/fdroiddata) that adds a
build recipe (`expo prebuild`, then Gradle) and passes F-Droid's review of the dependencies. F-Droid
signs with its own key unless its build reproduces the project's APK exactly.

## Apple App Store (iPhone and iPad)

The owner enrolls in the [Apple Developer Program](https://developer.apple.com/programs/) (a yearly
fee; an organization needs a D-U-N-S number), registers the bundle identifier
`io.github.dragoscv.foureve`, creates the app in App Store Connect and an App Store Connect API key
for the release workflow. Then the project adds:

* a release job on a macOS runner that archives the app with that key and uploads it to TestFlight;
* screenshots for the 6.9-inch iPhone and the 13-inch iPad (the app supports tablets);
* the privacy details (*Data not collected*) and the export compliance answer (standard encryption
  only, already declared in `app.json`).

Today the iOS app is built and started in the simulator by `.github/workflows/ios.yml`; its journeys
(the Android harness uses adb) have not run on iOS, and no physical iPhone or iPad was used.

## Microsoft Store (Windows)

A [Partner Center](https://partner.microsoft.com/dashboard) developer account (individual or
company). Two routes:

* **MSIX package (recommended):** the Store signs MSIX packages itself, so no certificate is needed.
  The desktop app has to be packaged as MSIX with the identity Partner Center assigns; not built yet.
* **The existing installer** as an *MSI or EXE app*: the installer and its programs must be signed
  with a code-signing certificate that chains to Microsoft's Trusted Root Program, which the project
  does not have.

## Linux

Optional: [Flathub](https://flathub.org) builds from a manifest that compiles the app from source
(the offline build kit, `scripts/offline-kit.mjs`, already gathers the sources it needs), and the
[Snap Store](https://snapcraft.io) takes a `snapcraft.yaml`. Neither is started.
