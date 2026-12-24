import { invoke } from "@tauri-apps/api/core";
import { ChevronRight, RefreshCw, ScanSearch, ShieldAlert, Trash2, X } from "lucide";
import { showToast } from "../confirm-bar";
import { el, icon, iconWell } from "../dom";
import { formatBytes, formatInt, getCopy } from "../i18n";
import { animateByteValue, createProgressRing } from "../microinteractions";
import {
  collectSafeTargets,
  dismissFdaBanner,
  isMutating,
  isScanningAny,
  sanitizeAiConfigForSave,
  state,
} from "../state";
import { createStorageBreakdownCard } from "../storage-bar";
import type { ScanItem, ScanProfile, StorageCategoryKey } from "../types";

export interface SummaryViewDeps {
  panel: HTMLElement;
  onRunScan: () => Promise<void>;
  onRequestCleanSafe: (items?: ScanItem[]) => void;
  onSaveScanProfile: (profile: ScanProfile, notifyToast: boolean) => Promise<void>;
  onSelectCategory: (category: StorageCategoryKey) => void;
  onViewAllItems: () => void;
  onInspectItem: (item: ScanItem) => void;
  onOpenDiskMap: () => void;
}

export interface SummaryViewController {
  render: () => void;
  updateProgressText: (text: string) => void;
}

export function createAiRefiningPill(): HTMLElement {
  const copy = getCopy(state.language);
  const pill = el("span", "ai-refining-pill");
  pill.setAttribute("role", "status");
  pill.setAttribute("aria-live", "polite");
  pill.append(
    el("span", "ai-refining-dot"),
    document.createTextNode(copy.summary.aiRefining(state.aiRefiningCount)),
  );
  return pill;
}

export function createSummaryView(deps: SummaryViewDeps): SummaryViewController {
  let lastHeroAvailableBytes: number | null = null;
  let lastReclaimableBytes: number | null = null;

  function buildFdaBanner(): HTMLElement {
    const copy = getCopy(state.language);
    const banner = el("div", "fda-banner");
    banner.setAttribute("role", "status");

    const textEl = el("span", "fda-banner-text", copy.disk.fdaBannerText);
    textEl.title = copy.disk.fdaBannerTooltip;

    const actions = el("div", "fda-banner-actions");
    const grantBtn = el("button", "btn btn-secondary btn-xs", copy.disk.fdaGrantAction);
    grantBtn.id = "fda-grant-btn";
    grantBtn.type = "button";
    grantBtn.addEventListener("click", () => {
      void invoke("open_full_disk_access_settings").catch((err) => {
        showToast(getCopy(state.language).disk.fdaOpenError(String(err)), "error");
      });
    });

    const dismissBtn = el("button", "fda-dismiss-btn");
    dismissBtn.id = "fda-dismiss-btn";
    dismissBtn.type = "button";
    dismissBtn.setAttribute("aria-label", copy.disk.fdaDismissAria);
    dismissBtn.title = copy.disk.fdaDismissAria;
    dismissBtn.append(icon(X, 13));
    dismissBtn.addEventListener("click", () => {
      dismissFdaBanner();
      render();
    });

    actions.append(grantBtn, dismissBtn);
    banner.append(iconWell(ShieldAlert, "warn", 14), textEl, actions);
    return banner;
  }

  function buildDiskHero(): HTMLElement {
    const copy = getCopy(state.language);
    const hero = el("section", "storage-hero");
    const head = el("div", "storage-hero-head");
    head.append(
      el("h2", "storage-hero-volume", state.diskHealth?.volumeName ?? copy.disk.localFallback),
    );

    if (state.diskHealth && state.diskHealth.totalBytes > 0) {
      const { totalBytes, availableBytes, usedBytes, usedPercent } = state.diskHealth;
      const purgeableBytes = Math.max(0, state.diskHealth.purgeableBytes ?? 0);
      const finderAvailableBytes =
        state.diskHealth.finderAvailableBytes > 0
          ? state.diskHealth.finderAvailableBytes
          : Math.min(totalBytes, availableBytes + purgeableBytes);

      const statusMeta = el("span", "disk-status-meta tabular");
      statusMeta.title =
        usedPercent >= 90
          ? copy.disk.critical
          : usedPercent >= 75
            ? copy.disk.warn
            : copy.disk.healthy;
      statusMeta.append(
        el("span", "disk-status-dot"),
        document.createTextNode(copy.disk.usedPct(usedPercent)),
      );
      head.append(statusMeta);

      const heroValueEl = el("span", "storage-hero-value tabular");
      const fromBytes = lastHeroAvailableBytes ?? finderAvailableBytes;
      animateByteValue(heroValueEl, fromBytes, finderAvailableBytes, (b) =>
        formatBytes(b, state.language),
      );
      lastHeroAvailableBytes = finderAvailableBytes;

      const metricRow = el("div", "storage-hero-metric");
      metricRow.append(
        heroValueEl,
        el(
          "span",
          "storage-hero-sub tabular",
          copy.disk.availableOf(formatBytes(totalBytes, state.language)),
        ),
      );

      const barTrack = el("div", "disk-bar-track");
      barTrack.setAttribute("aria-hidden", "true");

      const usedPct = Math.max(0, Math.min(100, (usedBytes / totalBytes) * 100));
      const remaining = Math.max(0, 100 - usedPct);
      const rawPurgeablePct = Math.max(0, (purgeableBytes / totalBytes) * 100);
      const purgeablePct =
        purgeableBytes > 0 && remaining > 0
          ? Math.min(remaining, Math.max(1.5, rawPurgeablePct))
          : 0;

      const usedSeg = el("div", "disk-bar-used");
      usedSeg.style.width = `${usedPct.toFixed(2)}%`;
      barTrack.append(usedSeg);

      let purgeableSeg: HTMLElement | null = null;
      if (purgeablePct > 0) {
        purgeableSeg = el("div", "disk-bar-purgeable");
        purgeableSeg.style.width = `${purgeablePct.toFixed(2)}%`;
        barTrack.append(purgeableSeg);
      }

      const legend = el("div", "disk-legend-row tabular");
      const usedLeg = el("span", "disk-legend-item");
      usedLeg.append(
        el("span", "legend-dot is-used"),
        document.createTextNode(`${copy.disk.inUse} ${formatBytes(usedBytes, state.language)}`),
      );
      legend.append(usedLeg);

      let purgeLeg: HTMLElement | null = null;
      if (purgeableBytes > 0) {
        purgeLeg = el("span", "disk-legend-item");
        purgeLeg.append(
          el("span", "legend-dot is-purgeable"),
          document.createTextNode(
            `${copy.disk.purgeable} ${formatBytes(purgeableBytes, state.language)}`,
          ),
        );
        legend.append(purgeLeg);
      }

      const freeLeg = el("span", "disk-legend-item");
      freeLeg.append(
        el("span", "legend-dot is-free"),
        document.createTextNode(`${copy.disk.free} ${formatBytes(availableBytes, state.language)}`),
      );
      legend.append(freeLeg);

      // Subtle interactive coupling between APFS bar segments and legend readout
      usedSeg.addEventListener("pointerenter", () => usedLeg.classList.add("is-emphasized"));
      usedSeg.addEventListener("pointerleave", () => usedLeg.classList.remove("is-emphasized"));
      if (purgeableSeg && purgeLeg) {
        const legRef = purgeLeg;
        purgeableSeg.addEventListener("pointerenter", () => legRef.classList.add("is-emphasized"));
        purgeableSeg.addEventListener("pointerleave", () => legRef.classList.remove("is-emphasized"));
      }

      hero.append(head, metricRow, barTrack, legend);
    } else {
      head.append(el("span", "muted", copy.disk.readingVolume));
      hero.append(head);
    }

    return hero;
  }

  function createProfilePill(extraClass = ""): HTMLButtonElement {
    const copy = getCopy(state.language);
    const activeProfile: ScanProfile =
      state.settingsDraft?.scanProfile ?? state.aiConfig?.scanProfile ?? "full";
    const profileLabel =
      activeProfile === "full" ? copy.settings.profileFull : copy.settings.profileFast;
    const cls = `hero-profile-pill${activeProfile === "full" ? " is-full" : ""}${extraClass ? ` ${extraClass}` : ""}`;
    const profilePill = el("button", cls, profileLabel);
    profilePill.id = "summary-profile-pill";
    profilePill.dataset.focusId = "summary-profile-pill";
    profilePill.type = "button";
    profilePill.disabled = !state.aiConfig || isScanningAny() || isMutating();
    profilePill.title = copy.summary.profileBadgeHint(profileLabel);
    profilePill.setAttribute("aria-label", copy.summary.profileBadgeHint(profileLabel));
    profilePill.addEventListener("click", () => {
      if (!state.aiConfig) {
        return;
      }
      const currentProfile: ScanProfile =
        state.settingsDraft?.scanProfile ?? state.aiConfig.scanProfile ?? "full";
      const nextProfile: ScanProfile = currentProfile === "full" ? "fast" : "full";
      if (!state.settingsDraft) {
        state.settingsDraft = sanitizeAiConfigForSave(state.aiConfig);
      }
      state.settingsDraft.scanProfile = nextProfile;
      void deps.onSaveScanProfile(nextProfile, true);
    });
    return profilePill;
  }

  function buildSmartCleanupSection(): HTMLElement {
    const copy = getCopy(state.language);

    if (state.scanning) {
      const progressPill = el("div", "scan-progress-pill");
      progressPill.setAttribute("role", "status");
      progressPill.setAttribute("aria-live", "polite");

      const ringWrap = el("span", "scan-progress-spinner");
      ringWrap.append(createProgressRing(16));

      const phaseText = el(
        "span",
        "scan-progress-text",
        state.scanProgressText || copy.summary.startingScan,
      );
      phaseText.id = "scan-progress-desc";

      progressPill.append(ringWrap, phaseText);
      return progressPill;
    }

    if (!state.summary) {
      const actionRow = el("div", "hero-action-row");

      const scanBtn = el("button", "btn btn-primary hero-scan-btn");
      scanBtn.type = "button";
      scanBtn.disabled = isScanningAny() || isMutating();
      scanBtn.append(icon(ScanSearch, 15), document.createTextNode(copy.summary.scanDisk));
      scanBtn.addEventListener("click", () => {
        void deps.onRunScan();
      });

      actionRow.append(scanBtn, createProfilePill());
      return actionRow;
    }

    const strip = el("section", "inset-group cleanup-summary-strip");

    const topRow = el("div", "cleanup-strip-head");
    const metricGroup = el("div", "cleanup-strip-metrics");

    const totalEl = el("span", "cleanup-total tabular");
    const fromReclaim = lastReclaimableBytes ?? state.summary.totalBytes;
    animateByteValue(totalEl, fromReclaim, state.summary.totalBytes, (b) =>
      copy.summary.reclaimableLabel(formatBytes(b, state.language)),
    );
    lastReclaimableBytes = state.summary.totalBytes;
    metricGroup.append(totalEl);

    const metaParts: string[] = [];
    if (state.summary.safeBytes > 0) {
      metaParts.push(copy.summary.safeLabel(formatBytes(state.summary.safeBytes, state.language)));
    }
    metaParts.push(copy.summary.foldersAnalyzed(formatInt(state.summary.itemCount, state.language)));
    metricGroup.append(el("span", "cleanup-strip-sub tabular", metaParts.join(" · ")));

    if (state.aiRefiningCount > 0) {
      metricGroup.append(createAiRefiningPill());
    }

    topRow.append(metricGroup);

    const actionsRow = el("div", "cleanup-strip-actions");
    const safeTargets = collectSafeTargets();

    if (safeTargets.paths.length > 0) {
      const cleanSafeBtn = el("button", "btn btn-primary cleanup-primary-btn tabular");
      cleanSafeBtn.type = "button";
      cleanSafeBtn.disabled = isMutating() || isScanningAny();
      cleanSafeBtn.append(
        icon(Trash2, 14),
        document.createTextNode(copy.summary.cleanSafeCount(safeTargets.paths.length)),
      );
      cleanSafeBtn.addEventListener("click", () => {
        deps.onRequestCleanSafe();
      });
      actionsRow.append(cleanSafeBtn);
    } else {
      const rescanPrimaryBtn = el("button", "btn btn-primary cleanup-primary-btn");
      rescanPrimaryBtn.type = "button";
      rescanPrimaryBtn.disabled = isScanningAny() || isMutating();
      rescanPrimaryBtn.append(icon(ScanSearch, 14), document.createTextNode(copy.summary.rescan));
      rescanPrimaryBtn.addEventListener("click", () => {
        void deps.onRunScan();
      });
      actionsRow.append(rescanPrimaryBtn);
    }

    if (safeTargets.paths.length > 0) {
      const rescanIconBtn = el("button", "cleanup-icon-pill");
      rescanIconBtn.type = "button";
      rescanIconBtn.disabled = isScanningAny() || isMutating();
      rescanIconBtn.title = copy.summary.rescan;
      rescanIconBtn.setAttribute("aria-label", copy.summary.rescan);
      rescanIconBtn.append(icon(RefreshCw, 14));
      rescanIconBtn.addEventListener("click", () => {
        void deps.onRunScan();
      });
      actionsRow.append(rescanIconBtn);
    }

    actionsRow.append(createProfilePill("is-compact"));
    strip.append(topRow, actionsRow);
    return strip;
  }

  function buildCulpritsSection(): HTMLElement | null {
    if (!state.summary || state.summary.items.length === 0) {
      return null;
    }
    const copy = getCopy(state.language);
    const section = el("section", "settings-section");

    const head = el("div", "section-header-row");
    head.append(el("h2", "section-label", copy.summary.largestCulprits));
    const seeAllBtn = el("button", "section-link-btn", copy.summary.viewAll);
    seeAllBtn.type = "button";
    seeAllBtn.addEventListener("click", () => {
      deps.onViewAllItems();
    });
    head.append(seeAllBtn);

    const group = el("div", "inset-group villains-list");
    for (const item of state.summary.items.slice(0, 4)) {
      const row = el("button", "group-row is-interactive villain-row");
      row.type = "button";
      row.title = `${item.name} — ${copy.risk[item.risk]} (${item.path})`;

      const riskDot = el("span", `risk-dot risk-${item.risk}`);
      riskDot.setAttribute("aria-hidden", "true");

      const main = el("span", "group-row-main");
      main.append(
        el("span", "group-row-title", item.name),
        el("span", "group-row-sub", copy.risk[item.risk]),
      );

      const trailing = el("span", "group-row-trailing");
      trailing.append(
        el("span", "group-row-value tabular mono-val", formatBytes(item.sizeBytes, state.language)),
      );
      const chev = el("span", "row-chevron");
      chev.append(icon(ChevronRight, 13));
      trailing.append(chev);

      row.append(riskDot, main, trailing);
      row.addEventListener("click", () => {
        deps.onInspectItem(item);
      });
      group.append(row);
    }

    section.append(head, group);
    return section;
  }

  function render(): void {
    const activeEl = document.activeElement;
    const focusedId =
      activeEl instanceof HTMLElement && deps.panel.contains(activeEl)
        ? (activeEl.dataset.focusId ?? null)
        : null;
    const prevScroll = deps.panel.scrollTop;
    deps.panel.replaceChildren();

    if (state.fdaGranted === false && !state.fdaDismissed) {
      deps.panel.append(buildFdaBanner());
    }

    deps.panel.append(buildDiskHero(), buildSmartCleanupSection());

    if (state.summary && state.summary.items.length > 0) {
      const breakdownCard = createStorageBreakdownCard({
        summary: state.summary,
        language: state.language,
        onSelectCategory: (category) => {
          deps.onSelectCategory(category);
        },
        onOpenDiskMap: deps.onOpenDiskMap,
      });
      if (breakdownCard) {
        deps.panel.append(breakdownCard);
      }
    }

    const culprits = buildCulpritsSection();
    if (culprits) {
      deps.panel.append(culprits);
    }

    deps.panel.scrollTop = prevScroll;
    if (focusedId) {
      const target = deps.panel.querySelector<HTMLElement>(
        `[data-focus-id="${CSS.escape(focusedId)}"]`,
      );
      target?.focus({ preventScroll: true });
    }
  }

  function updateProgressText(text: string): void {
    if (state.activeTab === "resumo") {
      const descEl = document.getElementById("scan-progress-desc");
      if (descEl) {
        descEl.textContent = text;
      }
    }
  }

  return {
    render,
    updateProgressText,
  };
}
