"use client";

import Link from "next/link";
import { useEffect, useRef, useState } from "react";
import { catalogPath } from "@/lib/api";
import { useCatalogs } from "@/lib/catalogs";
import { useApi } from "@/lib/hooks";
import { useI18n } from "@/lib/i18n";
import { editionHref, workHref } from "@/lib/links";
import type { GraphEdge, GraphNeighborhood, GraphNode, GraphOverview } from "@/lib/types";
import { ErrorState, Loading, Notice } from "./ui";

/** A node at the other end of an edge: a link to its page where it has one, and a way to explore it. */
function NodeLabel({ node, catalog, onOpen }: { node: GraphNode; catalog: string; onOpen: (id: string) => void }) {
  const { t, tx, locale } = useI18n();
  const page = node.kind === "edition" ? editionHref(locale, catalog, node.id) : node.kind === "work" ? workHref(locale, catalog, node.id) : null;
  const label =
    node.kind === "claim" ? (
      <blockquote lang={node.language} className="font-serif">
        {"\u201c"}
        {node.label}
        {"\u201d"}
      </blockquote>
    ) : page ? (
      <Link href={page} lang={node.language}>
        {node.label}
      </Link>
    ) : (
      <span lang={node.language}>{node.label}</span>
    );
  return (
    <div className="flex flex-wrap items-baseline gap-x-2 gap-y-1">
      {label}
      <span className="text-sm text-muted">({tx(`graph.kind.${node.kind}`, node.kind)})</span>
      <button type="button" className="btn btn-sm" aria-label={t("graph.exploreNamed", { label: node.label })} onClick={() => onOpen(node.id)}>
        {t("graph.explore")}
      </button>
    </div>
  );
}

/** How a connection was made: a signed record, a quotation, or a named method with its confidence. */
function Basis({ edge }: { edge: GraphEdge }) {
  const { t } = useI18n();
  if (edge.basis === "declared") return <>{t("graph.basis.declared")}</>;
  if (edge.basis === "quoted") return <>{t("graph.basis.quoted")}</>;
  const review = edge.review?.decision === "confirmed" ? t("graph.review.confirmed") : t("graph.review.unreviewed");
  return (
    <>
      {t("graph.basis.inferred", { method: edge.provenance.method, confidence: Math.round(edge.confidence_permille / 10) })} · {review}
    </>
  );
}

function EdgeItem({ edge, focus, nodes, catalog, onOpen }: { edge: GraphEdge; focus: string; nodes: Map<string, GraphNode>; catalog: string; onOpen: (id: string) => void }) {
  const { t, tx } = useI18n();
  const outgoing = edge.source === focus;
  const other = nodes.get(outgoing ? edge.target : edge.source);
  if (!other) return null;
  const role = edge.kind === "contributor" && edge.role ? tx(`role.${edge.role}`, edge.role) : edge.kind === "relation" && edge.role ? tx(`relation.${edge.role}`, edge.role) : null;
  // Quotations that support the connection, unless the other end is that very statement.
  const quotes = (edge.evidence ?? []).filter((q) => other.kind !== "claim" || q.quote !== other.label);
  return (
    <li className="border-t border-line py-3">
      <p className="font-semibold">
        {tx(`graph.edge.${edge.kind}.${outgoing ? "out" : "in"}`, edge.kind)}
        {role ? ` (${role})` : ""}
      </p>
      <div className="mt-1">
        <NodeLabel node={other} catalog={catalog} onOpen={onOpen} />
      </div>
      {quotes.map((q) => (
        <figure key={`${q.artifact_id}-${q.start}`} className="mt-2 border-l-2 border-line pl-3">
          <blockquote lang={nodes.get(q.edition_id)?.language} className="font-serif">
            {"\u201c"}
            {q.quote}
            {"\u201d"}
          </blockquote>
          {q.page ? <figcaption className="text-sm text-muted">{t("graph.page", { page: q.page })}</figcaption> : null}
        </figure>
      ))}
      <p className="mt-1 text-sm text-muted">
        <Basis edge={edge} />
      </p>
    </li>
  );
}

/** Moves focus to a heading when it appears after the reader chose where to go. */
function useFocusOnMount(active: boolean) {
  const ref = useRef<HTMLHeadingElement>(null);
  useEffect(() => {
    if (active) ref.current?.focus();
  }, [active]);
  return ref;
}

function Neighborhood({ data, catalog, level, moved, onOpen }: { data: GraphNeighborhood; catalog: string; level: 2 | 3; moved: boolean; onOpen: (id: string) => void }) {
  const { t, tx } = useI18n();
  const heading = useFocusOnMount(moved);
  const Heading = level === 2 ? "h2" : "h3";
  const nodes = new Map<string, GraphNode>([[data.focus.id, data.focus], ...data.nodes.map((n): [string, GraphNode] => [n.id, n])]);
  return (
    <div>
      <Heading ref={heading} tabIndex={-1} className="font-serif text-xl font-semibold">
        {t("graph.of", { label: data.focus.label })} <span className="text-base font-normal text-muted">({tx(`graph.kind.${data.focus.kind}`, data.focus.kind)})</span>
      </Heading>
      {data.edges.length === 0 ? (
        <p className="mt-2 text-muted">{t("graph.none")}</p>
      ) : (
        <ul className="mt-2">
          {data.edges.map((e) => (
            <EdgeItem key={e.id} edge={e} focus={data.focus.id} nodes={nodes} catalog={catalog} onOpen={onOpen} />
          ))}
        </ul>
      )}
      {data.omitted > 0 && (
        <div className="mt-3">
          <Notice>{t("graph.omitted", { count: data.omitted })}</Notice>
        </div>
      )}
    </div>
  );
}

function Hubs({ data, level, moved, onOpen }: { data: GraphOverview; level: 2 | 3; moved: boolean; onOpen: (id: string) => void }) {
  const { t, tx } = useI18n();
  const heading = useFocusOnMount(moved);
  const Heading = level === 2 ? "h2" : "h3";
  if (data.hubs.length === 0) return <p className="text-muted">{t("graph.none")}</p>;
  return (
    <div>
      <Heading ref={heading} tabIndex={-1} className="font-serif text-xl font-semibold">
        {t("graph.start")}
      </Heading>
      <ul className="mt-2 flex flex-wrap gap-2">
        {data.hubs.map((h) => (
          <li key={h.node.id}>
            <button type="button" className="btn btn-sm" onClick={() => onOpen(h.node.id)}>
              <span lang={h.node.language}>{h.node.label}</span>{" "}
              <span className="text-muted">
                ({tx(`graph.kind.${h.node.kind}`, h.node.kind)}, {t("graph.hubEdges", { count: h.edges })})
              </span>
            </button>
          </li>
        ))}
      </ul>
    </div>
  );
}

/**
 * The catalog's knowledge graph, explored one node at a time: from `start` (an edition) or from the
 * most connected people, institutions and subjects. Only what the node may show now is received.
 */
export function Connections({ catalog, start, level = 2 }: { catalog: string; start?: string; level?: 2 | 3 }) {
  const { t } = useI18n();
  const [trail, setTrail] = useState<string[]>(start ? [start] : []);
  // Focus follows the reader's own steps, never the first load.
  const [moved, setMoved] = useState(false);
  const focus = trail.at(-1) ?? null;
  const overview = useApi<GraphOverview>(focus ? null : catalogPath(catalog, "/graph"));
  const hood = useApi<GraphNeighborhood>(focus ? catalogPath(catalog, `/graph?node=${encodeURIComponent(focus)}`) : null);
  const go = (next: (tr: string[]) => string[]) => {
    setMoved(true);
    setTrail(next);
  };
  const open = (id: string) => go((tr) => [...tr, id]);
  const current = focus ? hood : overview;
  return (
    <div aria-busy={current.loading}>
      {trail.length > (start ? 1 : 0) && (
        <button type="button" className="btn btn-sm mb-3" onClick={() => go((tr) => tr.slice(0, -1))}>
          {t("graph.back")}
        </button>
      )}
      {current.loading && <Loading />}
      {current.error !== null && <ErrorState error={current.error} onRetry={current.reload} notFound={t("graph.none")} />}
      {focus && hood.data && <Neighborhood key={focus} data={hood.data} catalog={catalog} level={level} moved={moved} onOpen={open} />}
      {!focus && overview.data && <Hubs data={overview.data} level={level} moved={moved} onOpen={open} />}
    </div>
  );
}

/** Whether the node serving this catalog offers its knowledge graph. */
export function useGraphOffered(catalog: string): boolean {
  const { catalogs } = useCatalogs();
  return catalogs.find((c) => c.slug === catalog)?.graph === true;
}

/** The Connections page: the current catalog's graph, from its most connected starting points. */
export function ConnectionsView() {
  const { t } = useI18n();
  const { current, loading, error } = useCatalogs();
  if (loading) return <Loading />;
  if (error) return <ErrorState error={error} />;
  return (
    <div className="max-w-3xl">
      <h1 className="font-serif text-3xl font-semibold">{t("graph.title")}</h1>
      <p className="mt-2 text-muted">{t("graph.intro")}</p>
      <div className="mt-6">{current?.graph ? <Connections key={current.slug} catalog={current.slug} /> : <Notice>{t("graph.unavailable")}</Notice>}</div>
    </div>
  );
}
