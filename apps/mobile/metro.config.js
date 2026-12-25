// The app keeps its own node_modules (React Native needs its exact React version, which differs
// from the web app's), and shares only the interface strings with the rest of the repository.
// Metro watches nothing else: the repository's build folders are large.
const path = require("node:path");
const { getDefaultConfig } = require("expo/metro-config");

const projectRoot = __dirname;
const repo = path.resolve(projectRoot, "..", "..");
const config = getDefaultConfig(projectRoot);
config.watchFolders = [path.join(repo, "packages", "i18n", "messages")];
config.resolver.nodeModulesPaths = [path.join(projectRoot, "node_modules")];
module.exports = config;