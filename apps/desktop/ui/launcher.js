// The launcher: open a library folder, check a copy against a trusted reference, reopen recent
// libraries. Everything it does goes through the app's own commands; it never builds HTML from
// folder names or file contents.
const { invoke } = window.__TAURI__.core;

let language = "en";
let messages = {};
let lastCheck = null;

const $ = (id) => document.getElementById(id);

function t(key, vars = {}) {
  let value = messages[key] ?? key;
  if (typeof value === "object") value = value[new Intl.PluralRules(language).select(Number(vars.count ?? 0))] ?? value.other;
  return String(value).replace(/\{(\w+)\}/g, (match, name) => (name in vars ? String(vars[name]) : match));
}

function say(text, tone = "") {
  const status = $("status");
  status.textContent = text;
  status.dataset.tone = tone;
}

function failure(error) {
  const text = String(error);
  return text.startsWith("desktop.") ? t(text) : t("desktop.error", { message: text });
}

async function applyLanguage(next) {
  language = next === "ro" ? "ro" : "en";
  messages = await invoke("messages", { language });
  document.documentElement.lang = language;
  $("language").value = language;
  for (const el of document.querySelectorAll("[data-t]")) el.textContent = t(el.dataset.t);
  document.title = t("app.name");
  if (lastCheck) showCheck(lastCheck.result, lastCheck.path, lastCheck.trust);
  await renderRecent();
  fillHours();
  await renderVolunteer({ form: volunteer === null });
}

async function busy(button, work) {
  button.disabled = true;
  try {
    return await work();
  } finally {
    button.disabled = false;
  }
}

async function openLibrary(path, trust, button) {
  if (!path.trim()) {
    say(t("desktop.error.pathRequired"), "error");
    return;
  }
  say(t("desktop.starting"));
  await busy(button, async () => {
    try {
      const found = await invoke("inspect", { path });
      await invoke("open_library", { path, trust: trust.trim() || null });
      say(t("desktop.opened", { title: found.title }), "ok");
      await renderRecent();
    } catch (error) {
      say(failure(error), "error");
    }
  });
}

function showCheck(result, path, trust) {
  lastCheck = { result, path, trust };
  const box = $("check-result");
  const outcome = $("check-outcome");
  const problems = $("check-problems");
  const read = $("check-read");
  box.hidden = false;
  problems.replaceChildren();
  if (result.outcome === "valid") {
    box.dataset.tone = "ok";
    outcome.textContent = t("desktop.result.valid", { count: result.objects_expected, release: result.release ?? "?", collection: result.collection ?? "" });
    read.textContent = t("desktop.readCopy");
  } else if (result.outcome === "incomplete") {
    box.dataset.tone = "warn";
    outcome.textContent = t("desktop.result.incomplete", { count: result.objects_missing + result.objects_corrupt });
    read.textContent = t("desktop.readPresent");
  } else {
    box.dataset.tone = "error";
    outcome.textContent = t("desktop.result.invalid");
  }
  for (const problem of result.problems) {
    const item = document.createElement("li");
    item.textContent = problem;
    problems.append(item);
  }
  read.hidden = result.outcome === "invalid";
}

async function renderRecent() {
  let list = [];
  try {
    list = await invoke("recent");
  } catch (error) {
    say(failure(error), "error");
  }
  const ul = $("recent-list");
  ul.replaceChildren();
  $("recent-empty").hidden = list.length > 0;
  for (const entry of list) {
    const li = document.createElement("li");
    const what = document.createElement("div");
    what.className = "what";
    const title = document.createElement("p");
    title.className = "title";
    title.textContent = entry.title;
    const path = document.createElement("p");
    path.className = "path";
    path.textContent = `${t(`desktop.kind.${entry.kind}`)} · ${entry.path}`;
    what.append(title, path);
    const open = document.createElement("button");
    open.type = "button";
    open.className = "primary";
    open.textContent = t("desktop.open");
    open.setAttribute("aria-label", `${t("desktop.open")}: ${entry.title}`);
    open.addEventListener("click", () => openLibrary(entry.path, entry.trust ?? "", open));
    const forget = document.createElement("button");
    forget.type = "button";
    forget.textContent = t("desktop.recent.forget");
    forget.setAttribute("aria-label", `${t("desktop.recent.forget")}: ${entry.title}`);
    forget.addEventListener("click", async () => {
      await invoke("forget", { path: entry.path });
      await renderRecent();
    });
    li.append(what, open, forget);
    ul.append(li);
  }
}

function pick(command, input) {
  return async () => {
    try {
      const chosen = await invoke(command);
      if (chosen) input.value = chosen;
      input.focus();
    } catch (error) {
      say(failure(error), "error");
    }
  };
}

// --- Help preserve collections (volunteer mode, opt-in) -------------------------------------
const MB = 1_000_000;
let volunteer = null;
let copies = [];

function sayVolunteer(text, tone = "") {
  const status = $("volunteer-status");
  status.textContent = text;
  status.dataset.tone = tone;
}

function formatSize(bytes) {
  const [unit, size] = bytes >= 1e9 ? ["gigabyte", 1e9] : bytes >= 1e6 ? ["megabyte", 1e6] : ["kilobyte", 1e3];
  return new Intl.NumberFormat(language, { style: "unit", unit, unitDisplay: "short", maximumFractionDigits: 1 }).format(bytes / size);
}

function formatWhen(date) {
  return new Intl.DateTimeFormat(language, { dateStyle: "medium", timeStyle: "short" }).format(date);
}

/** Megabytes typed in `input` as bytes; null when empty. Throws a message key when not a whole number. */
function megabytes(input) {
  const text = input.value.trim();
  if (!text) return null;
  if (!/^\d{1,9}$/.test(text) || Number(text) === 0) throw "desktop.volunteer.error.number";
  return Number(text) * MB;
}

function fillHours() {
  for (const id of ["volunteer-quiet-from", "volunteer-quiet-to"]) {
    const select = $(id);
    const current = select.value;
    select.replaceChildren(new Option(t("desktop.volunteer.quietNone"), ""));
    for (let hour = 0; hour < 24; hour += 1) select.append(new Option(`${String(hour).padStart(2, "0")}:00`, String(hour)));
    select.value = current;
  }
}

function fillLimits() {
  const limits = volunteer?.limits ?? {};
  $("volunteer-every").value = limits.every_hours ? String(limits.every_hours) : "";
  $("volunteer-run").value = limits.run_bytes ? String(Math.round(limits.run_bytes / MB)) : "";
  $("volunteer-quiet-from").value = limits.quiet ? String(limits.quiet[0]) : "";
  $("volunteer-quiet-to").value = limits.quiet ? String(limits.quiet[1]) : "";
}

function describe(results) {
  return results
    .map((r) => {
      const title = copies.find((c) => c.name === r.name)?.title ?? r.name;
      if (r.findings?.includes("QUOTA_EXCEEDED")) return t("desktop.volunteer.finding.quota", { title });
      return t(`desktop.volunteer.outcome.${r.outcome}`, { title, release: r.release ?? "?" });
    })
    .join(" ");
}

function toneOf(results) {
  return results.some((r) => r.findings?.length || ["frozen", "needs_trust", "unreachable", "incomplete"].includes(r.outcome)) ? "warn" : "ok";
}

/** Show whether this person helps, and where; `form` also fills the limits form from what is saved. */
async function renderVolunteer({ form = false } = {}) {
  try {
    volunteer = await invoke("volunteer_state");
  } catch (error) {
    sayVolunteer(failure(error), "error");
    return;
  }
  $("volunteer-start").hidden = Boolean(volunteer);
  $("volunteer-on").hidden = !volunteer;
  if (!volunteer) return;
  $("volunteer-where").textContent = t("desktop.volunteer.where", { path: volunteer.folder });
  const auto = [];
  if (volunteer.last_auto) auto.push(t("desktop.volunteer.lastAuto", { when: formatWhen(new Date(volunteer.last_auto * 1000)) }));
  if (volunteer.last_auto_error) auto.push(t("desktop.volunteer.lastAutoError", { message: volunteer.last_auto_error }));
  $("volunteer-auto").textContent = auto.join(" ");
  if (form) fillLimits();
  await renderCopies();
}

/** List the kept collections; `focus` ({ name, action }) puts focus back on the button just used. */
async function renderCopies(focus = null) {
  try {
    copies = await invoke("volunteer_copies");
  } catch (error) {
    copies = [];
    sayVolunteer(failure(error), "error");
  }
  const list = $("volunteer-list");
  list.replaceChildren(...copies.map(copyItem));
  $("volunteer-none").hidden = copies.length > 0;
  if (focus) {
    const item = [...list.children].find((li) => li.dataset.name === focus.name);
    (item?.querySelector(`[data-action="${focus.action}"]`) ?? $("h-copies")).focus();
  }
}

function copyItem(copy) {
  const li = document.createElement("li");
  li.dataset.name = copy.name;
  const title = document.createElement("h4");
  title.textContent = copy.title;
  const facts = document.createElement("dl");
  const fact = (key, value) => {
    const dt = document.createElement("dt");
    dt.textContent = t(key);
    const dd = document.createElement("dd");
    dd.textContent = value;
    facts.append(dt, dd);
  };
  fact("desktop.volunteer.state", t(`desktop.volunteer.state.${copy.state}`));
  fact(
    "desktop.volunteer.release",
    copy.release == null ? t("desktop.volunteer.releaseNone") : copy.lag > 0 ? t("desktop.volunteer.releaseBehind", { release: copy.release, count: copy.lag }) : t("desktop.volunteer.releaseCurrent", { release: copy.release }),
  );
  fact("desktop.volunteer.stored", copy.quota_bytes ? t("desktop.volunteer.storedOf", { size: formatSize(copy.bytes), quota: formatSize(copy.quota_bytes) }) : formatSize(copy.bytes));
  fact("desktop.volunteer.lastUpdate", copy.last_success ? formatWhen(new Date(copy.last_success)) : t("desktop.volunteer.never"));
  fact("desktop.volunteer.sources", copy.sources.join(", "));

  const actions = document.createElement("div");
  actions.className = "actions";
  const button = (key, action, handler, parent = actions) => {
    const b = document.createElement("button");
    b.type = "button";
    b.dataset.action = action;
    b.textContent = t(key);
    b.setAttribute("aria-label", `${t(key)}: ${copy.title}`);
    b.addEventListener("click", () => handler(b));
    parent.append(b);
    return b;
  };
  button("desktop.volunteer.update", "update", (b) => runUpdate(copy.name, b));
  button("desktop.volunteer.check", "check", (b) => runCheck(copy, b));
  button(copy.state === "paused" ? "desktop.volunteer.resume" : "desktop.volunteer.pause", "pause", (b) => togglePause(copy, b));

  const confirm = document.createElement("div");
  confirm.className = "confirm";
  confirm.hidden = true;
  const question = document.createElement("p");
  question.tabIndex = -1;
  question.textContent = t("desktop.volunteer.removeConfirm", { title: copy.title });
  confirm.append(question);
  button("desktop.volunteer.remove", "remove", () => {
    confirm.hidden = false;
    question.focus();
  });
  button("desktop.volunteer.removeDelete", "remove-delete", (b) => removeCopy(copy, false, b), confirm);
  button("desktop.volunteer.removeKeep", "remove-keep", (b) => removeCopy(copy, true, b), confirm);
  button(
    "desktop.volunteer.cancel",
    "remove-cancel",
    () => {
      confirm.hidden = true;
      actions.querySelector('[data-action="remove"]').focus();
    },
    confirm,
  );
  li.append(title, facts, actions, confirm);
  return li;
}

async function runUpdate(name, button) {
  sayVolunteer(t("desktop.volunteer.updating"));
  await busy(button, async () => {
    try {
      const results = await invoke("volunteer_update", { name });
      await renderCopies(name ? { name, action: "update" } : null);
      sayVolunteer(describe(results), toneOf(results));
    } catch (error) {
      sayVolunteer(failure(error), "error");
    }
  });
}

async function runCheck(copy, button) {
  sayVolunteer(t("desktop.volunteer.checking", { title: copy.title }));
  await busy(button, async () => {
    try {
      const result = await invoke("volunteer_check", { name: copy.name });
      const damaged = result.objects_missing + result.objects_corrupt;
      if (result.outcome === "valid") sayVolunteer(t("desktop.volunteer.checked.valid", { title: copy.title, count: result.objects_expected, release: result.release ?? "?" }), "ok");
      else if (damaged > 0) sayVolunteer(t("desktop.volunteer.checked.problem", { title: copy.title, count: damaged }), "warn");
      else sayVolunteer([t("desktop.result.invalid"), ...result.problems].join(" "), "error");
    } catch (error) {
      sayVolunteer(failure(error), "error");
    }
  });
}

async function togglePause(copy, button) {
  const paused = copy.state !== "paused";
  await busy(button, async () => {
    try {
      await invoke("volunteer_pause", { name: copy.name, paused });
      await renderCopies({ name: copy.name, action: "pause" });
      sayVolunteer(t(paused ? "desktop.volunteer.paused" : "desktop.volunteer.resumed", { title: copy.title }), "ok");
    } catch (error) {
      sayVolunteer(failure(error), "error");
    }
  });
}

async function removeCopy(copy, keep, button) {
  await busy(button, async () => {
    try {
      await invoke("volunteer_remove", { name: copy.name, keep });
      await renderCopies({ name: "", action: "" });
      sayVolunteer(t("desktop.volunteer.removed", { title: copy.title }), "ok");
    } catch (error) {
      sayVolunteer(failure(error), "error");
    }
  });
}

function setUpVolunteer() {
  fillHours();
  $("volunteer-folder-browse").addEventListener("click", pick("pick_folder", $("volunteer-folder")));
  $("volunteer-trust-browse").addEventListener("click", pick("pick_trust", $("volunteer-trust")));
  $("volunteer-source-browse").addEventListener("click", pick("pick_folder", $("volunteer-source")));
  $("volunteer-start").addEventListener("submit", async (event) => {
    event.preventDefault();
    const folder = $("volunteer-folder").value;
    if (!folder.trim()) {
      sayVolunteer(t("desktop.error.pathRequired"), "error");
      return;
    }
    await busy(event.submitter ?? $("volunteer-start").querySelector("button[type=submit]"), async () => {
      try {
        volunteer = await invoke("volunteer_start", { folder });
        sayVolunteer(t("desktop.volunteer.started", { path: volunteer.folder }), "ok");
        await renderVolunteer({ form: true });
        $("volunteer-where").focus();
      } catch (error) {
        sayVolunteer(failure(error), "error");
      }
    });
  });
  $("volunteer-add").addEventListener("submit", async (event) => {
    event.preventDefault();
    const trust = $("volunteer-trust").value;
    const source = $("volunteer-source").value;
    if (!trust.trim() || !source.trim()) {
      sayVolunteer(t("desktop.volunteer.error.required"), "error");
      return;
    }
    let quotaBytes;
    try {
      quotaBytes = megabytes($("volunteer-quota"));
    } catch (key) {
      sayVolunteer(t(key), "error");
      $("volunteer-quota").focus();
      return;
    }
    sayVolunteer(t("desktop.volunteer.adding"));
    await busy(event.submitter ?? $("volunteer-add").querySelector("button[type=submit]"), async () => {
      try {
        const result = await invoke("volunteer_add", { trust, source, quotaBytes });
        for (const id of ["volunteer-trust", "volunteer-source", "volunteer-quota"]) $(id).value = "";
        await renderCopies({ name: result.name, action: "update" });
        sayVolunteer(describe([result]), toneOf([result]));
      } catch (error) {
        sayVolunteer(failure(error), "error");
      }
    });
  });
  $("volunteer-limits").addEventListener("submit", async (event) => {
    event.preventDefault();
    let runBytes;
    try {
      runBytes = megabytes($("volunteer-run"));
    } catch (key) {
      sayVolunteer(t(key), "error");
      $("volunteer-run").focus();
      return;
    }
    const from = $("volunteer-quiet-from").value;
    const until = $("volunteer-quiet-to").value;
    if ((from === "") !== (until === "") || (from !== "" && from === until)) {
      sayVolunteer(t("desktop.volunteer.error.quiet"), "error");
      $("volunteer-quiet-from").focus();
      return;
    }
    const every = $("volunteer-every").value;
    const limits = { every_hours: every ? Number(every) : null, run_bytes: runBytes, quiet: from === "" ? null : [Number(from), Number(until)] };
    try {
      volunteer = await invoke("volunteer_limits", { limits });
      sayVolunteer(t("desktop.volunteer.limitsSaved"), "ok");
    } catch (error) {
      sayVolunteer(failure(error), "error");
    }
  });
  $("volunteer-update-all").addEventListener("click", () => runUpdate(null, $("volunteer-update-all")));
  $("volunteer-read").addEventListener("click", () => {
    if (volunteer) openLibrary(volunteer.folder, "", $("volunteer-read"));
  });
  $("volunteer-stop").addEventListener("click", async () => {
    const path = volunteer?.folder ?? "";
    try {
      await invoke("volunteer_stop");
      await renderVolunteer({ form: true });
      sayVolunteer(t("desktop.volunteer.stopped", { path }), "ok");
      $("volunteer-folder").focus();
    } catch (error) {
      sayVolunteer(failure(error), "error");
    }
  });
  // Automatic updates run in the app; it says when one ended.
  window.__TAURI__.event.listen("volunteer-updated", () => renderVolunteer());
}

window.addEventListener("DOMContentLoaded", async () => {
  $("open-browse").addEventListener("click", pick("pick_folder", $("open-path")));
  $("open-trust-browse").addEventListener("click", pick("pick_trust", $("open-trust")));
  $("check-browse").addEventListener("click", pick("pick_folder", $("check-path")));
  $("check-trust-browse").addEventListener("click", pick("pick_trust", $("check-trust")));
  $("open-form").addEventListener("submit", (event) => {
    event.preventDefault();
    openLibrary($("open-path").value, $("open-trust").value, event.submitter ?? $("open-form").querySelector("button[type=submit]"));
  });
  $("check-form").addEventListener("submit", async (event) => {
    event.preventDefault();
    const path = $("check-path").value;
    const trust = $("check-trust").value;
    if (!path.trim() || !trust.trim()) {
      say(t("desktop.error.pathRequired"), "error");
      return;
    }
    const button = event.submitter ?? $("check-form").querySelector("button[type=submit]");
    say(t("desktop.checking"));
    await busy(button, async () => {
      try {
        const result = await invoke("check_copy", { path, trust });
        say("");
        showCheck(result, path, trust);
        $("check-outcome").focus?.();
      } catch (error) {
        $("check-result").hidden = true;
        say(failure(error), "error");
      }
    });
  });
  $("check-read").addEventListener("click", () => {
    if (lastCheck) openLibrary(lastCheck.path, lastCheck.trust, $("check-read"));
  });
  $("language").addEventListener("change", async (event) => {
    await invoke("set_language", { language: event.target.value });
    await applyLanguage(event.target.value);
  });
  setUpVolunteer();
  try {
    const settings = await invoke("settings");
    await applyLanguage(settings.language);
  } catch (error) {
    say(failure(error), "error");
  }
});
