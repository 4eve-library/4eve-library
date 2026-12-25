import nextVitals from "eslint-config-next/core-web-vitals";
import nextTs from "eslint-config-next/typescript";

const config = [
  ...nextVitals,
  ...nextTs,
  {
    // These pages sit outside the locale root layout: moving between root layouts is always a
    // full document navigation, and they must work before (or without) JavaScript.
    files: ["app/(entry)/page.tsx", "app/global-not-found.tsx"],
    rules: { "@next/next/no-html-link-for-pages": "off" },
  },
  {
    ignores: [".next/**", "out/**", "public/vendor/**", "public/sw.js", "next-env.d.ts", "test-results/**", "playwright-report/**"],
  },
];

export default config;
