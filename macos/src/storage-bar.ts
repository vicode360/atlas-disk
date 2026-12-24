import {
  AppWindow,
  ChevronRight,
  Code2,
  Folder,
  Globe,
  Link2,
  Map as MapIcon,
  PackageX,
  Sparkles,
  type IconNode,
} from "lucide";
import { el, icon } from "./dom";
import { formatBytes, formatInt, getCopy } from "./i18n";
import type { AppLanguage, ScanItem, ScanSummary, StorageCategoryKey } from "./types";

interface CategoryBucket {
  key: StorageCategoryKey;
  bytes: number;
  count: number;
}

const CATEGORY_ICONS: Record<StorageCategoryKey, IconNode> = {
  developer: Code2,
  orphan: PackageX,
  browser: Globe,
  ai: Sparkles,
  apps: AppWindow,
  other: Folder,
};

export function getItemStorageCategory(item: ScanItem): StorageCategoryKey {
  if (item.isOrphanApp || item.category === "orphan") {
    return "orphan";
  }
  if (item.category === "developer") {
    return "developer";
  }
  if (item.category === "browser") {
    return "browser";
  }
  if (item.category === "ai") {
    return "ai";
  }
  if (item.category === "apps") {
    return "apps";
  }
  return "other";
}

export function createStorageBreakdownCard(params: {
  summary: ScanSummary;
  language: AppLanguage;
  onSelectCategory: (category: StorageCategoryKey) => void;
  onOpenDiskMap?: () => void;
}): HTMLElement | null {
  const { summary, language, onSelectCategory, onOpenDiskMap } = params;
  const copy = getCopy(language);
  const sCopy = copy.storage;

  const totals = new Map<StorageCategoryKey, { bytes: number; count: number }>();
  for (const item of summary.items) {
    const key = getItemStorageCategory(item);
    const prev = totals.get(key) ?? { bytes: 0, count: 0 };
    prev.bytes += Math.max(0, item.sizeBytes);
    prev.count += 1;
    totals.set(key, prev);
  }

  const buckets: CategoryBucket[] = Array.from(totals.entries())
    .map(([key, stats]) => ({ key, bytes: stats.bytes, count: stats.count }))
    .filter((b) => b.bytes > 0)
    .sort((a, b) => b.bytes - a.bytes);

  if (buckets.length === 0) {
    return null;
  }

  const totalBytes = Math.max(
    1,
    buckets.reduce((acc, b) => acc + b.bytes, 0),
  );

  const section = el("section", "settings-section storage-breakdown-section");

  const head = el("div", "section-header-row");
  head.append(el("h2", "section-label", sCopy.title));
  if (onOpenDiskMap) {
    const mapLink = el("button", "section-link-btn topo-map-link");
    mapLink.type = "button";
    mapLink.title = copy.header.openMapAria;
    mapLink.append(icon(MapIcon, 12), document.createTextNode(copy.summary.openFullMap));
    mapLink.addEventListener("click", () => {
      onOpenDiskMap();
    });
    head.append(mapLink);
  } else {
    head.append(el("span", "section-meta", sCopy.clickToFilter));
  }
  section.append(head);

  const group = el("div", "inset-group storage-breakdown-group");

  // Signature Move: Topographic Storage Strip (proportional mini-treemap preview)
  const stripWrap = el("div", "topo-strip-wrap");
  const strip = el("div", "topo-strip");
  strip.setAttribute("role", "group");
  strip.setAttribute("aria-label", sCopy.title);

  const rowByKey = new Map<StorageCategoryKey, HTMLButtonElement>();
  const setHover = (activeKey: StorageCategoryKey | null): void => {
    for (const [k, rowEl] of rowByKey) {
      rowEl.classList.toggle("is-topo-active", k === activeKey);
    }
    for (const segEl of strip.querySelectorAll<HTMLButtonElement>(".topo-block")) {
      segEl.classList.toggle("is-dimmed", activeKey !== null && segEl.dataset.cat !== activeKey);
    }
  };

  for (const bucket of buckets) {
    const pct = (bucket.bytes / totalBytes) * 100;
    const pctRounded = pct < 1 ? "<1%" : `${Math.round(pct)}%`;
    const label = sCopy.categories[bucket.key];
    const formatted = formatBytes(bucket.bytes, language);

    const block = el("button", `topo-block is-${bucket.key}`);
    block.type = "button";
    block.dataset.cat = bucket.key;
    block.style.flexGrow = String(bucket.bytes);
    block.style.flexBasis = `${Math.max(4, pct).toFixed(2)}%`;
    block.title = `${label} · ${formatted} (${pctRounded})`;
    block.setAttribute("aria-label", `${label}: ${formatted} (${pctRounded})`);

    if (pct >= 20) {
      block.append(
        el("span", "topo-block-name", label),
        el("span", "topo-block-pct tabular", pctRounded),
      );
    } else if (pct >= 11) {
      block.append(el("span", "topo-block-pct tabular", pctRounded));
    }

    block.addEventListener("pointerenter", () => setHover(bucket.key));
    block.addEventListener("pointerleave", () => setHover(null));
    block.addEventListener("focus", () => setHover(bucket.key));
    block.addEventListener("blur", () => setHover(null));
    block.addEventListener("click", () => {
      onSelectCategory(bucket.key);
    });
    strip.append(block);
  }
  stripWrap.append(strip);
  group.append(stripWrap);

  for (const bucket of buckets) {
    const pct = (bucket.bytes / totalBytes) * 100;
    const pctRounded = pct < 1 ? "<1%" : `${Math.round(pct)}%`;
    const label = sCopy.categories[bucket.key];
    const formatted = formatBytes(bucket.bytes, language);

    const row = el("button", "group-row is-interactive storage-cat-row");
    row.type = "button";
    row.title = `${label} · ${formatted} (${pctRounded})`;
    rowByKey.set(bucket.key, row);

    const swatch = el("span", `storage-dot is-${bucket.key}`);
    swatch.setAttribute("aria-hidden", "true");

    const catIcon = el("span", "storage-cat-icon");
    catIcon.setAttribute("aria-hidden", "true");
    catIcon.append(icon(CATEGORY_ICONS[bucket.key], 13));

    const main = el("span", "group-row-main");
    main.append(el("span", "group-row-title", label));

    const trailing = el("span", "group-row-trailing");
    trailing.append(
      el("span", "storage-cat-pct tabular", pctRounded),
      el("span", "group-row-value tabular mono-val", formatted),
      el("span", "row-chevron"),
    );
    trailing.lastElementChild?.append(icon(ChevronRight, 13));

    row.append(swatch, catIcon, main, trailing);
    row.addEventListener("pointerenter", () => setHover(bucket.key));
    row.addEventListener("pointerleave", () => setHover(null));
    row.addEventListener("focus", () => setHover(bucket.key));
    row.addEventListener("blur", () => setHover(null));
    row.addEventListener("click", () => {
      onSelectCategory(bucket.key);
    });
    group.append(row);
  }

  if (summary.deduplicatedHardlinks > 0) {
    const footnote = el("div", "group-row hardlink-footnote tabular");
    footnote.append(
      icon(Link2, 12),
      el(
        "span",
        undefined,
        sCopy.hardlinksDedup(
          formatInt(summary.deduplicatedHardlinks, language),
          formatBytes(summary.hardlinkSavedBytes, language),
        ),
      ),
    );
    group.append(footnote);
  }

  section.append(group);
  return section;
}
