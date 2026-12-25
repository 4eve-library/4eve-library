// Windows builds: the Android SDK's CMake 3.22.1 bundles Ninja 1.10, which cannot create the long
// object paths React Native's native build produces (more than 260 characters), even with long
// paths enabled in Windows. When FOUR_EVE_ANDROID_CMAKE_DIR names a newer CMake (3.31 or later,
// whose Ninja 1.12 handles long paths; `sdkmanager "cmake;3.31.6"`), prebuild records it as
// `cmake.dir` in android/local.properties. Without the variable nothing changes.
const fs = require("node:fs");
const path = require("node:path");
const { withDangerousMod } = require("expo/config-plugins");

const escape = (p) => p.replace(/\\/g, "\\\\").replace(/:/g, "\\:");

module.exports = function withNativeBuild(config) {
  const cmake = process.env.FOUR_EVE_ANDROID_CMAKE_DIR;
  if (!cmake) return config;
  return withDangerousMod(config, [
    "android",
    async (c) => {
      const lines = [`cmake.dir=${escape(path.resolve(cmake))}`];
      const sdk = process.env.ANDROID_HOME ?? process.env.ANDROID_SDK_ROOT;
      if (sdk) lines.push(`sdk.dir=${escape(path.resolve(sdk))}`);
      fs.writeFileSync(path.join(c.modRequest.platformProjectRoot, "local.properties"), `${lines.join("\n")}\n`);
      return c;
    },
  ]);
};