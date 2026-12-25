// 4Eve Library on phones and tablets (AR-06): connect to a library node, browse its collections,
// search, read editions, and keep a chosen few on the device to read without a connection.
import type { ArtifactView, CatalogInfo, EditionHit, EditionResponse } from "@4eve/contracts";
import { StatusBar } from "expo-status-bar";
import { type ReactNode, useCallback, useEffect, useMemo, useState } from "react";
import { ActivityIndicator, BackHandler, FlatList, Linking, Pressable, ScrollView, StyleSheet, Text, TextInput, View, useColorScheme } from "react-native";
import { SafeAreaProvider, SafeAreaView } from "react-native-safe-area-context";
import en from "../../packages/i18n/messages/en.json";
import ro from "../../packages/i18n/messages/ro.json";
import { normalizeAddress } from "./src/address.ts";
import { sha256Hex } from "./src/digest.ts";
import { disk } from "./src/disk.ts";
import { formatSize, type Language, type Messages, type Translate, translator } from "./src/i18n.ts";
import { type Library, LibraryError, library } from "./src/library.ts";
import { type SavedEdition, Shelf, ShelfError } from "./src/shelf.ts";
import { decodeUtf8 } from "./src/utf8.ts";

const shelf = new Shelf(disk, sha256Hex);
const MESSAGES: Record<Language, Messages> = { en: en as Messages, ro: ro as Messages };
const PREFS = "prefs.json";
const TEXT_TYPES = /^text\/(plain|markdown)\b/;
// The apps' privacy policy (site/pages/privacy.md), which app stores ask the app to link to.
const PRIVACY_POLICY: Record<Language, string> = {
  en: "https://4eve-library.github.io/4eve-library/privacy/",
  ro: "https://4eve-library.github.io/4eve-library/ro/privacy/",
};

type Screen =
  | { name: "connect" }
  | { name: "catalogs" }
  | { name: "search"; catalog: CatalogInfo }
  | { name: "edition"; catalog: string; id: string; title: string }
  | { name: "reader"; title: string; text: string; fromDevice: boolean }
  | { name: "saved" }
  | { name: "settings" };

interface Theme {
  paper: string;
  surface: string;
  ink: string;
  muted: string;
  line: string;
  accent: string;
  accentInk: string;
  error: string;
  ok: string;
}

const LIGHT: Theme = { paper: "#f8f4ec", surface: "#ffffff", ink: "#1d1b18", muted: "#5b554d", line: "#d8cfc1", accent: "#0b5a5b", accentInk: "#ffffff", error: "#a3261b", ok: "#1f6b3a" };
const DARK: Theme = { paper: "#171614", surface: "#211f1c", ink: "#f1ece4", muted: "#c3bbb0", line: "#48423a", accent: "#6cc3c1", accentInk: "#0b1b1b", error: "#ff9d92", ok: "#8fd6a5" };

/** A message for a failure: reason codes from the node and the shelf are localized; others name their code. */
function explain(t: Translate, error: unknown): string {
  const code = error instanceof LibraryError || error instanceof ShelfError ? error.code : "INTERNAL";
  if (code === "NETWORK" || code === "NOT_SAVED") return t(`mobile.error.${code}`);
  const reason = t(`reason.${code}`);
  return reason !== `reason.${code}` ? reason : t("mobile.error.generic", { code });
}

function formatDate(iso: string, language: Language): string {
  const d = new Date(iso);
  if (Number.isNaN(d.getTime())) return iso;
  const pad = (n: number) => String(n).padStart(2, "0");
  return language === "ro" ? `${pad(d.getDate())}.${pad(d.getMonth() + 1)}.${d.getFullYear()}` : `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())}`;
}

export default function App() {
  const scheme = useColorScheme();
  const theme = scheme === "dark" ? DARK : LIGHT;
  const styles = useMemo(() => makeStyles(theme), [theme]);
  const [language, setLanguage] = useState<Language>("en");
  const [address, setAddress] = useState<string | null>(null);
  const [stack, setStack] = useState<Screen[]>([{ name: "connect" }]);
  const [ready, setReady] = useState(false);
  const t = useMemo(() => translator(MESSAGES[language], language), [language]);
  const lib = useMemo(() => (address ? library(address) : null), [address]);

  useEffect(() => {
    disk
      .readText(PREFS)
      .then((text) => {
        const prefs = text ? (JSON.parse(text) as { language?: string; address?: string }) : {};
        if (prefs.language === "ro") setLanguage("ro");
        if (typeof prefs.address === "string" && normalizeAddress(prefs.address)) setAddress(prefs.address);
      })
      .catch(() => undefined)
      .finally(() => setReady(true));
  }, []);

  const savePrefs = useCallback((next: { language: Language; address: string | null }) => disk.writeText(PREFS, JSON.stringify(next)).catch(() => undefined), []);
  const push = useCallback((screen: Screen) => setStack((s) => [...s, screen]), []);
  const go = useCallback((screen: Screen) => setStack(screen.name === "connect" ? [screen] : [{ name: "connect" }, screen]), []);
  const back = useCallback(() => setStack((s) => (s.length > 1 ? s.slice(0, -1) : s)), []);

  useEffect(() => {
    const sub = BackHandler.addEventListener("hardwareBackPress", () => {
      if (stack.length > 1) {
        back();
        return true;
      }
      return false;
    });
    return () => sub.remove();
  }, [stack.length, back]);

  const screen = stack[stack.length - 1];
  const common = { t, language, styles, theme, lib, push };
  let body: ReactNode = null;
  if (!ready) body = <ActivityIndicator color={theme.accent} accessibilityLabel={t("mobile.edition.loading")} />;
  else if (screen.name === "connect")
    body = (
      <ConnectScreen
        {...common}
        address={address}
        onConnected={(next) => {
          setAddress(next);
          void savePrefs({ language, address: next });
          push({ name: "catalogs" });
        }}
      />
    );
  else if (screen.name === "catalogs") body = <CatalogsScreen {...common} />;
  else if (screen.name === "search") body = <SearchScreen {...common} catalog={screen.catalog} />;
  else if (screen.name === "edition") body = <EditionScreen key={`${screen.catalog}/${screen.id}`} {...common} catalog={screen.catalog} id={screen.id} title={screen.title} />;
  else if (screen.name === "reader") body = <ReaderScreen {...common} title={screen.title} text={screen.text} fromDevice={screen.fromDevice} />;
  else if (screen.name === "saved") body = <SavedScreen {...common} />;
  else
    body = (
      <SettingsScreen
        {...common}
        onLanguage={(next) => {
          setLanguage(next);
          void savePrefs({ language: next, address });
        }}
      />
    );

  return (
    <SafeAreaProvider>
      <SafeAreaView style={styles.app} edges={["top", "bottom", "left", "right"]}>
        <StatusBar style={scheme === "dark" ? "light" : "dark"} />
        <View style={styles.bar}>
          {stack.length > 1 ? <Button styles={styles} label={t("mobile.nav.back")} onPress={back} testID="nav-back" /> : null}
          <View style={styles.brand}>
            <Text style={styles.brandName}>{t("app.name")}</Text>
            <Text style={styles.brandTagline}>{t("app.tagline")}</Text>
          </View>
        </View>
        <View style={styles.nav} accessibilityRole="tablist">
          {address ? <Button styles={styles} label={t("mobile.nav.collections")} onPress={() => go({ name: "catalogs" })} testID="nav-collections" selected={screen.name === "catalogs"} /> : null}
          <Button styles={styles} label={t("mobile.nav.saved")} onPress={() => go({ name: "saved" })} testID="nav-saved" selected={screen.name === "saved"} />
          <Button styles={styles} label={t("mobile.nav.settings")} onPress={() => go({ name: "settings" })} testID="nav-settings" selected={screen.name === "settings"} />
        </View>
        <View style={styles.main}>{body}</View>
      </SafeAreaView>
    </SafeAreaProvider>
  );
}

type Styles = ReturnType<typeof makeStyles>;

interface Common {
  t: Translate;
  language: Language;
  styles: Styles;
  theme: Theme;
  lib: Library | null;
  push: (screen: Screen) => void;
}

function Button(props: { styles: Styles; label: string; onPress: () => void; testID: string; primary?: boolean; disabled?: boolean; selected?: boolean; accessibilityLabel?: string }) {
  const { styles } = props;
  return (
    <Pressable
      accessibilityRole="button"
      accessibilityLabel={props.accessibilityLabel ?? props.label}
      accessibilityState={{ disabled: !!props.disabled, selected: props.selected }}
      disabled={props.disabled}
      onPress={props.onPress}
      testID={props.testID}
      style={({ pressed }) => [styles.button, props.primary && styles.primary, props.selected && styles.selected, (pressed || props.disabled) && styles.dim]}
    >
      <Text style={[styles.buttonText, props.primary && styles.primaryText]}>{props.label}</Text>
    </Pressable>
  );
}

function Status({ styles, text, tone }: { styles: Styles; text: string; tone?: "error" | "ok" }) {
  if (!text) return null;
  return (
    <Text accessibilityLiveRegion="polite" testID="status" style={[styles.status, tone === "error" && styles.statusError, tone === "ok" && styles.statusOk]}>
      {text}
    </Text>
  );
}

function ConnectScreen({ t, styles, theme, address, onConnected }: Common & { address: string | null; onConnected: (address: string) => void }) {
  const [value, setValue] = useState(address ?? "");
  const [status, setStatus] = useState<{ text: string; tone?: "error" | "ok" }>({ text: "" });
  const [busy, setBusy] = useState(false);
  const connect = async () => {
    const normalized = normalizeAddress(value);
    if (!normalized) {
      setStatus({ text: t("mobile.error.address"), tone: "error" });
      return;
    }
    setBusy(true);
    setStatus({ text: t("mobile.connect.connecting") });
    try {
      await library(normalized).catalogs();
      setStatus({ text: t("mobile.connect.connected", { address: normalized }), tone: "ok" });
      onConnected(normalized);
    } catch (error) {
      setStatus({ text: explain(t, error), tone: "error" });
    } finally {
      setBusy(false);
    }
  };
  return (
    <ScrollView contentContainerStyle={styles.page} keyboardShouldPersistTaps="handled">
      <Text accessibilityRole="header" style={styles.h1}>
        {t("mobile.connect.title")}
      </Text>
      <Text style={styles.help}>{t("mobile.connect.help")}</Text>
      <Text nativeID="address-label" style={styles.label}>
        {t("mobile.connect.address")}
      </Text>
      <TextInput
        testID="address"
        accessibilityLabel={t("mobile.connect.address")}
        accessibilityLabelledBy="address-label"
        value={value}
        onChangeText={setValue}
        onSubmitEditing={connect}
        autoCapitalize="none"
        autoCorrect={false}
        keyboardType="url"
        placeholder="https://"
        placeholderTextColor={theme.muted}
        style={styles.input}
      />
      <Button styles={styles} label={t("mobile.connect.go")} onPress={connect} testID="connect" primary disabled={busy} />
      <Status styles={styles} {...status} />
    </ScrollView>
  );
}

function CatalogsScreen({ t, styles, theme, lib, push }: Common) {
  const [catalogs, setCatalogs] = useState<CatalogInfo[] | null>(null);
  const [error, setError] = useState("");
  useEffect(() => {
    if (!lib) return;
    lib.catalogs().then(setCatalogs, (e: unknown) => setError(explain(t, e)));
  }, [lib, t]);
  return (
    <FlatList
      contentContainerStyle={styles.page}
      data={catalogs ?? []}
      keyExtractor={(c) => c.slug}
      ListHeaderComponent={
        <View>
          <Text accessibilityRole="header" style={styles.h1}>
            {t("mobile.catalogs.title")}
          </Text>
          {catalogs === null && !error ? <ActivityIndicator color={theme.accent} /> : null}
          <Status styles={styles} text={error} tone="error" />
          {catalogs?.length === 0 ? <Text style={styles.help}>{t("mobile.catalogs.empty")}</Text> : null}
        </View>
      }
      renderItem={({ item }) => (
        <Pressable accessibilityRole="button" testID={`catalog-${item.slug}`} onPress={() => push({ name: "search", catalog: item })} style={({ pressed }) => [styles.card, pressed && styles.dim]}>
          <Text style={styles.cardTitle}>{item.title}</Text>
          {item.description ? <Text style={styles.help}>{item.description}</Text> : null}
          <Text style={styles.meta}>
            {t("mobile.catalogs.release", { release: item.release.sequence })}
            {item.demo ? ` · ${t("mobile.catalogs.demo")}` : ""}
          </Text>
        </Pressable>
      )}
    />
  );
}

function SearchScreen({ t, styles, theme, lib, push, catalog }: Common & { catalog: CatalogInfo }) {
  const [query, setQuery] = useState("");
  const [hits, setHits] = useState<EditionHit[] | null>(null);
  const [total, setTotal] = useState(0);
  const [cursor, setCursor] = useState<string | null>(null);
  const [status, setStatus] = useState<{ text: string; tone?: "error" | "ok" }>({ text: "" });
  const run = async (more: boolean) => {
    if (!lib) return;
    setStatus({ text: t("mobile.search.searching") });
    try {
      const r = await lib.search(catalog.slug, query.trim(), more ? cursor : null);
      const found = r.groups.flatMap((g) => g.editions);
      setHits((h) => (more && h ? [...h, ...found] : found));
      setTotal(r.total_editions);
      setCursor(r.next_cursor);
      setStatus({ text: r.total_editions === 0 ? t("mobile.search.none") : t("mobile.search.count", { count: r.total_editions }) });
    } catch (error) {
      setStatus({ text: explain(t, error), tone: "error" });
    }
  };
  return (
    <FlatList
      contentContainerStyle={styles.page}
      keyboardShouldPersistTaps="handled"
      data={hits ?? []}
      keyExtractor={(h) => h.edition_id}
      ListHeaderComponent={
        <View>
          <Text accessibilityRole="header" style={styles.h1}>
            {catalog.title}
          </Text>
          <Text nativeID="query-label" style={styles.label}>
            {t("mobile.search.label")}
          </Text>
          <TextInput
            testID="query"
            accessibilityLabel={t("mobile.search.label")}
            accessibilityLabelledBy="query-label"
            value={query}
            onChangeText={setQuery}
            onSubmitEditing={() => run(false)}
            returnKeyType="search"
            placeholderTextColor={theme.muted}
            style={styles.input}
          />
          <Button styles={styles} label={t("mobile.search.go")} onPress={() => run(false)} testID="search" primary />
          <Status styles={styles} {...status} />
        </View>
      }
      ListFooterComponent={cursor && hits && hits.length < total ? <Button styles={styles} label={t("mobile.search.more")} onPress={() => run(true)} testID="search-more" /> : undefined}
      renderItem={({ item }) => (
        <Pressable accessibilityRole="button" testID={`hit-${item.edition_id}`} onPress={() => push({ name: "edition", catalog: catalog.slug, id: item.edition_id, title: item.title })} style={({ pressed }) => [styles.card, pressed && styles.dim]}>
          <Text style={styles.cardTitle}>{item.title}</Text>
          {item.contributors.length ? <Text style={styles.help}>{item.contributors.join(", ")}</Text> : null}
          <Text style={styles.meta}>{[item.year ?? "", item.language, item.formats.join(", "), item.license ?? ""].filter(Boolean).join(" · ")}</Text>
        </Pressable>
      )}
    />
  );
}

function EditionScreen({ t, language, styles, theme, lib, push, catalog, id, title }: Common & { catalog: string; id: string; title: string }) {
  const [response, setResponse] = useState<EditionResponse | null>(null);
  const [saved, setSaved] = useState<SavedEdition | null>(null);
  const [fromDevice, setFromDevice] = useState(false);
  const [status, setStatus] = useState<{ text: string; tone?: "error" | "ok" }>({ text: t("mobile.edition.loading") });
  const [busy, setBusy] = useState(false);
  const key = lib ? Shelf.key(lib.base, catalog, id) : null;

  useEffect(() => {
    let live = true;
    (async () => {
      const copy = key ? await shelf.get(key) : (await shelf.list()).find((e) => e.catalog === catalog && e.id === id) ?? null;
      if (live) setSaved(copy);
      if (!lib) {
        if (copy && live) {
          setResponse(copy.response);
          setFromDevice(true);
          setStatus({ text: t("mobile.edition.offline") });
        }
        return;
      }
      try {
        const r = await lib.edition(catalog, id);
        if (live) {
          setResponse(r);
          setStatus({ text: "" });
        }
      } catch (error) {
        if (!live) return;
        if (error instanceof LibraryError && error.code === "NETWORK" && copy) {
          setResponse(copy.response);
          setFromDevice(true);
          setStatus({ text: t("mobile.edition.offline") });
        } else if (error instanceof LibraryError && error.code === "WITHDRAWN" && copy) {
          // A saved copy is a controlled cache: a withdrawn edition leaves this device.
          await shelf.remove(copy.key);
          setSaved(null);
          setStatus({ text: t("reason.WITHDRAWN_SAVED_REMOVED"), tone: "error" });
        } else setStatus({ text: explain(t, error), tone: "error" });
      }
    })();
    return () => {
      live = false;
    };
  }, [lib, catalog, id, key, t]);

  const readable = (a: ArtifactView) => TEXT_TYPES.test(a.media_type) && (fromDevice ? !!saved?.files.some((f) => f.artifact === a.id) : a.actions.read.allowed);
  const read = async (a: ArtifactView) => {
    setBusy(true);
    try {
      let data: Uint8Array;
      let local = false;
      if (saved?.files.some((f) => f.artifact === a.id)) {
        data = await shelf.read(saved.key, a.id);
        local = true;
      } else {
        if (!lib) throw new LibraryError("NETWORK");
        data = await lib.content(catalog, a.id);
        if (sha256Hex(data) !== a.sha256.toLowerCase()) throw new ShelfError("CHECKSUM_MISMATCH");
      }
      push({ name: "reader", title: response?.edition.title ?? title, text: decodeUtf8(data), fromDevice: local });
    } catch (error) {
      setStatus({ text: explain(t, error), tone: "error" });
    } finally {
      setBusy(false);
    }
  };
  const save = async () => {
    if (!lib || !response) return;
    setBusy(true);
    setStatus({ text: t("mobile.edition.saving") });
    try {
      setSaved(await shelf.save(lib, catalog, response));
      setStatus({ text: t("mobile.edition.saved"), tone: "ok" });
    } catch (error) {
      setStatus({ text: explain(t, error), tone: "error" });
    } finally {
      setBusy(false);
    }
  };
  const remove = async () => {
    if (!saved) return;
    await shelf.remove(saved.key);
    setSaved(null);
    setStatus({ text: t("mobile.edition.removed"), tone: "ok" });
  };

  const edition = response?.edition;
  const savable = response?.artifacts.filter((a) => a.actions.save_offline.allowed) ?? [];
  const names = (edition?.contributors ?? []).map((c) => c.name);
  return (
    <ScrollView contentContainerStyle={styles.page}>
      <Text accessibilityRole="header" style={styles.h1}>
        {edition?.title ?? title}
      </Text>
      {names.length ? <Text style={styles.help}>{t("mobile.edition.by", { names: names.join(", ") })}</Text> : null}
      {edition ? <Text style={styles.meta}>{[edition.publisher, edition.language].filter(Boolean).join(" · ")}</Text> : null}
      {!response && !status.tone ? <ActivityIndicator color={theme.accent} /> : null}
      <Status styles={styles} {...status} />
      {saved ? <Text style={styles.meta}>{t("mobile.edition.isSaved", { date: formatDate(saved.saved, language) })}</Text> : null}
      {response ? (
        <View style={styles.actions}>
          {!fromDevice && !saved && savable.length ? (
            <Button styles={styles} label={t("mobile.edition.save", { size: formatSize(savable.reduce((s, a) => s + a.bytes, 0), language) })} onPress={save} testID="save" disabled={busy} />
          ) : null}
          {saved ? <Button styles={styles} label={t("mobile.edition.remove")} onPress={remove} testID="remove" disabled={busy} /> : null}
        </View>
      ) : null}
      {response ? (
        <Text accessibilityRole="header" style={styles.h2}>
          {t("mobile.edition.files")}
        </Text>
      ) : null}
      {response?.artifacts
        .filter((a) => a.included)
        .map((a) => (
          <View key={a.id} style={styles.card}>
            <Text style={styles.cardTitle}>{a.label ?? a.media_type}</Text>
            <Text style={styles.meta}>{[a.media_type, formatSize(a.bytes, language), a.role].join(" · ")}</Text>
            {readable(a) ? (
              <Button styles={styles} label={t("mobile.edition.read")} accessibilityLabel={`${t("mobile.edition.read")}: ${a.label ?? a.media_type}`} onPress={() => read(a)} testID={`read-${a.id}`} primary disabled={busy} />
            ) : !a.actions.read.allowed ? (
              <Text style={styles.help}>{t("mobile.edition.cannotRead", { reason: explain(t, new LibraryError(a.actions.read.reason_code)) })}</Text>
            ) : (
              <Text style={styles.help}>{t("mobile.edition.otherFormat")}</Text>
            )}
          </View>
        ))}
    </ScrollView>
  );
}

function ReaderScreen({ t, styles, title, text, fromDevice }: Common & { title: string; text: string; fromDevice: boolean }) {
  const [size, setSize] = useState(18);
  return (
    <ScrollView contentContainerStyle={styles.page} testID="reader">
      <Text accessibilityRole="header" style={styles.h1}>
        {title}
      </Text>
      <Text style={styles.meta}>{fromDevice ? t("mobile.reader.fromDevice") : t("mobile.reader.verified")}</Text>
      <View style={styles.actions}>
        <Button styles={styles} label={t("mobile.reader.smaller")} onPress={() => setSize((s) => Math.max(12, s - 2))} testID="smaller" />
        <Button styles={styles} label={t("mobile.reader.larger")} onPress={() => setSize((s) => Math.min(40, s + 2))} testID="larger" />
      </View>
      <Text selectable style={[styles.text, { fontSize: size, lineHeight: Math.round(size * 1.5) }]} testID="text">
        {text}
      </Text>
    </ScrollView>
  );
}

function SavedScreen({ t, language, styles, lib, push }: Common) {
  const [list, setList] = useState<SavedEdition[] | null>(null);
  const [status, setStatus] = useState<{ text: string; tone?: "error" | "ok" }>({ text: "" });
  const reload = useCallback(() => shelf.list().then(setList), []);
  useEffect(() => {
    void reload();
  }, [reload]);
  const check = async () => {
    if (!lib) return;
    setStatus({ text: t("mobile.saved.checking") });
    const result = await shelf.check(lib);
    await reload();
    if (!result.reachable) setStatus({ text: t("mobile.saved.unreachable"), tone: "error" });
    else if (result.removed.length) setStatus({ text: t("mobile.saved.withdrawn", { count: result.removed.length }), tone: "error" });
    else setStatus({ text: t("mobile.saved.current"), tone: "ok" });
  };
  const used = (list ?? []).reduce((s, e) => s + e.bytes, 0);
  return (
    <FlatList
      contentContainerStyle={styles.page}
      data={list ?? []}
      keyExtractor={(e) => e.key}
      ListHeaderComponent={
        <View>
          <Text accessibilityRole="header" style={styles.h1}>
            {t("mobile.saved.title")}
          </Text>
          {list && list.length ? <Text style={styles.meta}>{t("mobile.saved.total", { count: list.length, size: formatSize(used, language) })}</Text> : null}
          {list && list.length === 0 ? <Text style={styles.help}>{t("mobile.saved.empty")}</Text> : null}
          {lib && list && list.length ? <Button styles={styles} label={t("mobile.saved.check")} onPress={check} testID="check" /> : null}
          <Status styles={styles} {...status} />
        </View>
      }
      renderItem={({ item }) => (
        <View style={styles.card}>
          <Text style={styles.cardTitle}>{item.title}</Text>
          {item.contributors.length ? <Text style={styles.help}>{item.contributors.join(", ")}</Text> : null}
          <Text style={styles.meta}>{`${formatSize(item.bytes, language)} · ${formatDate(item.saved, language)}`}</Text>
          <View style={styles.actions}>
            <Button styles={styles} label={t("mobile.saved.open")} accessibilityLabel={`${t("mobile.saved.open")}: ${item.title}`} onPress={() => push({ name: "edition", catalog: item.catalog, id: item.id, title: item.title })} testID={`open-${item.id}`} primary />
            <Button
              styles={styles}
              label={t("mobile.saved.remove")}
              accessibilityLabel={`${t("mobile.saved.remove")}: ${item.title}`}
              onPress={async () => {
                await shelf.remove(item.key);
                await reload();
              }}
              testID={`remove-${item.id}`}
            />
          </View>
        </View>
      )}
    />
  );
}

function SettingsScreen({ t, language, styles, onLanguage }: Common & { onLanguage: (language: Language) => void }) {
  return (
    <ScrollView contentContainerStyle={styles.page}>
      <Text accessibilityRole="header" style={styles.h1}>
        {t("mobile.settings.title")}
      </Text>
      <Text accessibilityRole="header" style={styles.h2}>
        {t("mobile.settings.language")}
      </Text>
      <View style={styles.actions} accessibilityRole="radiogroup">
        <Button styles={styles} label="English" onPress={() => onLanguage("en")} testID="language-en" selected={language === "en"} />
        <Button styles={styles} label="Română" onPress={() => onLanguage("ro")} testID="language-ro" selected={language === "ro"} />
      </View>
      <Text style={styles.help}>{t("mobile.settings.privacy")}</Text>
      <Pressable
        accessibilityRole="link"
        accessibilityLabel={t("mobile.settings.privacyPolicy")}
        accessibilityHint={t("mobile.settings.opensBrowser")}
        onPress={() => void Linking.openURL(PRIVACY_POLICY[language])}
        testID="privacy-policy"
        style={({ pressed }) => [styles.link, pressed && styles.dim]}
      >
        <Text style={styles.linkText}>{t("mobile.settings.privacyPolicy")}</Text>
      </Pressable>
      <Text style={styles.help}>{t("mobile.settings.recovery")}</Text>
    </ScrollView>
  );
}

function makeStyles(c: Theme) {
  return StyleSheet.create({
    app: { flex: 1, backgroundColor: c.paper },
    bar: { flexDirection: "row", alignItems: "center", gap: 8, paddingHorizontal: 16, paddingVertical: 8, backgroundColor: c.surface, borderBottomWidth: 1, borderBottomColor: c.line },
    brand: { flex: 1 },
    brandName: { color: c.ink, fontSize: 18, fontWeight: "700" },
    brandTagline: { color: c.muted, fontSize: 13 },
    nav: { flexDirection: "row", flexWrap: "wrap", gap: 8, paddingHorizontal: 16, paddingVertical: 8, borderBottomWidth: 1, borderBottomColor: c.line },
    main: { flex: 1 },
    page: { padding: 16, gap: 12 },
    h1: { color: c.ink, fontSize: 24, fontWeight: "700" },
    h2: { color: c.ink, fontSize: 19, fontWeight: "700", marginTop: 8 },
    help: { color: c.muted, fontSize: 15, lineHeight: 22 },
    meta: { color: c.muted, fontSize: 14 },
    label: { color: c.ink, fontSize: 15, fontWeight: "600" },
    input: { minHeight: 48, borderWidth: 1, borderColor: c.muted, borderRadius: 8, paddingHorizontal: 12, color: c.ink, backgroundColor: c.surface, fontSize: 16 },
    button: { minHeight: 48, minWidth: 48, paddingHorizontal: 16, justifyContent: "center", borderRadius: 8, borderWidth: 1, borderColor: c.accent, backgroundColor: c.surface },
    primary: { backgroundColor: c.accent },
    selected: { borderWidth: 3 },
    dim: { opacity: 0.6 },
    buttonText: { color: c.accent, fontSize: 16, fontWeight: "600", textAlign: "center" },
    link: { minHeight: 48, justifyContent: "center", alignSelf: "flex-start" },
    linkText: { color: c.accent, fontSize: 16, fontWeight: "600", textDecorationLine: "underline" },
    primaryText: { color: c.accentInk },
    actions: { flexDirection: "row", flexWrap: "wrap", gap: 8 },
    card: { padding: 12, gap: 6, borderRadius: 10, borderWidth: 1, borderColor: c.line, backgroundColor: c.surface, marginBottom: 8 },
    cardTitle: { color: c.ink, fontSize: 17, fontWeight: "600" },
    status: { color: c.ink, fontSize: 15, padding: 10, borderRadius: 8, borderWidth: 1, borderColor: c.line },
    statusError: { borderColor: c.error, color: c.error },
    statusOk: { borderColor: c.ok },
    text: { color: c.ink },
  });
}
