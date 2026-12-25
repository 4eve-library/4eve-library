// Release signing. When FOUR_EVE_ANDROID_KEYSTORE names a PKCS12 keystore, release builds are signed
// with it instead of the debug key; Gradle reads the keystore path, its password
// (FOUR_EVE_ANDROID_KEYSTORE_PASSWORD, also the key's) and the key alias (FOUR_EVE_ANDROID_KEY_ALIAS)
// from the environment when it builds, so no secret is written into the generated project. Without
// the variable nothing changes. The release workflow sets them from repository secrets.
const { withAppBuildGradle } = require("expo/config-plugins");

const signingConfigs = /(\n([ \t]*)signingConfigs \{\n)/;
const releaseBuildType = /(\n[ \t]*release \{\n(?:[ \t]*\/\/.*\n)*[ \t]*)signingConfig signingConfigs\.debug\n/;

module.exports = function withReleaseSigning(config) {
  if (!process.env.FOUR_EVE_ANDROID_KEYSTORE) return config;
  return withAppBuildGradle(config, (c) => {
    const gradle = c.modResults.contents;
    const found = signingConfigs.exec(gradle);
    if (!found || !releaseBuildType.test(gradle)) {
      throw new Error("plugins/release-signing.js: android/app/build.gradle no longer has the expected signing blocks");
    }
    const indent = `${found[2]}    `;
    const release = [
      "release {",
      '    storeFile file(System.getenv("FOUR_EVE_ANDROID_KEYSTORE"))',
      '    storeType "pkcs12"',
      '    storePassword System.getenv("FOUR_EVE_ANDROID_KEYSTORE_PASSWORD")',
      '    keyAlias System.getenv("FOUR_EVE_ANDROID_KEY_ALIAS")',
      '    keyPassword System.getenv("FOUR_EVE_ANDROID_KEYSTORE_PASSWORD")',
      "}",
    ].map((line) => indent + line);
    c.modResults.contents = gradle
      .replace(signingConfigs, `$1${release.join("\n")}\n`)
      .replace(releaseBuildType, "$1signingConfig signingConfigs.release\n");
    return c;
  });
};
