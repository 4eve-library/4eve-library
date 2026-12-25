// Plain constants shared by server and client code (this module must not be "use client").

export const PREF_KEYS = {
  locale: "4eve.locale",
  theme: "4eve.theme",
  motion: "4eve.motion",
  catalog: "4eve.catalog",
  view: "4eve.view",
  reader: "4eve.reader",
} as const;

/** Inline pre-paint script (hashed by the node's CSP); wrapped so it declares no globals. */
export const PREPAINT_SCRIPT = `(function(){try{var d=document.documentElement;var t=localStorage.getItem("${PREF_KEYS.theme}");if(t)d.setAttribute("data-theme",t);if(localStorage.getItem("${PREF_KEYS.motion}")==="reduce")d.setAttribute("data-motion","reduce");}catch(e){}})();`;

/** English unless the person chose another language on this device; browser language is ignored. */
export const ENTRY_REDIRECT_SCRIPT = `(function(){var l="en";try{if(localStorage.getItem("${PREF_KEYS.locale}")==="ro")l="ro";}catch(e){}window.location.replace("/"+l+"/");})();`;
