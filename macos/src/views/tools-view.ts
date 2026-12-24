import { History, PackageX, RefreshCw, Terminal, Trash2 } from "lucide";
import { updateConfirmBar } from "../confirm-bar";
import type { DevPanelController } from "../dev/dev-panel";
import { createEmptyState, el, icon } from "../dom";
import {
  formatInt,
  formatSnapshotAge,
  formatSnapshotTimestamp,
  getCopy,
} from "../i18n";
import { isMutating, isScanningAny, state, type ToolsSubTab } from "../state";
import type { UninstallerPanelController } from "../uninstaller-panel";

export interface ToolsViewDeps {
  panel: HTMLElement;
  uninstallerMountEl: HTMLElement;
  uninstallerPanel: UninstallerPanelController;
  devMountEl: HTMLElement;
  devPanel: DevPanelController;
  onSelectSubTab: (subTab: ToolsSubTab) => void;
  onEnableDevTools: () => Promise<void>;
  onRefreshSnapshots: (silent: boolean) => Promise<void>;
}

export interface ToolsViewController {
  render: (skipActivePanelRender?: boolean) => void;
  syncSubNav: () => void;
}

const SUBTAB_ORDER: ToolsSubTab[] = ["uninstaller", "dev", "snapshots"];

export function createToolsView(deps: ToolsViewDeps): ToolsViewController {
  let subNav: HTMLElement | null = null;
  let subButtons: HTMLButtonElement[] = [];
  let bodyHost: HTMLElement | null = null;

  function ensureShell(): { nav: HTMLElement; host: HTMLElement } {
    if (subNav && bodyHost) {
      return { nav: subNav, host: bodyHost };
    }

    const nav = el("div", "segmented-control tools-subnav");
    nav.setAttribute("role", "tablist");
    nav.style.setProperty("--segment-count", "3");
    nav.append(el("span", "segment-thumb"));

    const defs: Array<{ id: ToolsSubTab; iconNode: typeof PackageX }> = [
      { id: "uninstaller", iconNode: PackageX },
      { id: "dev", iconNode: Terminal },
      { id: "snapshots", iconNode: History },
    ];

    subButtons = defs.map((def, idx) => {
      const btn = el("button", "segment-btn tools-sub-btn");
      btn.id = `tools-tab-${def.id}`;
      btn.type = "button";
      btn.role = "tab";
      btn.dataset.subtab = def.id;
      btn.setAttribute("aria-selected", String(idx === 0));
      btn.tabIndex = idx === 0 ? 0 : -1;
      const label = el("span", "tools-sub-label");
      btn.append(icon(def.iconNode, 12), label);
      btn.addEventListener("click", () => {
        if (isMutating()) {
          return;
        }
        deps.onSelectSubTab(def.id);
      });
      btn.addEventListener("keydown", (event) => {
        let nextIdx: number | null = null;
        if (event.key === "ArrowRight" || event.key === "ArrowLeft") {
          nextIdx =
            (idx + (event.key === "ArrowRight" ? 1 : -1) + subButtons.length) %
            subButtons.length;
        } else if (event.key === "Home") {
          nextIdx = 0;
        } else if (event.key === "End") {
          nextIdx = subButtons.length - 1;
        }
        if (nextIdx === null) {
          return;
        }
        event.preventDefault();
        subButtons[nextIdx].focus();
        if (!isMutating()) {
          deps.onSelectSubTab(SUBTAB_ORDER[nextIdx]);
        }
      });
      nav.append(btn);
      return btn;
    });

    const host = el("div", "tools-body-host");
    subNav = nav;
    bodyHost = host;
    return { nav, host };
  }

  function syncSubNav(): void {
    const { nav } = ensureShell();
    const copy = getCopy(state.language);
    const activeIdx = Math.max(0, SUBTAB_ORDER.indexOf(state.activeToolsSubTab));
    nav.style.setProperty("--active-idx", String(activeIdx));
    nav.setAttribute("aria-label", copy.tabs.tools);

    const labels: Record<ToolsSubTab, string> = {
      uninstaller: copy.tools.apps,
      dev: copy.tools.dev,
      snapshots: copy.tools.snapshots,
    };

    subButtons.forEach((btn, idx) => {
      const id = SUBTAB_ORDER[idx];
      const active = id === state.activeToolsSubTab;
      btn.classList.toggle("is-active", active);
      btn.setAttribute("aria-selected", String(active));
      btn.tabIndex = active ? 0 : -1;
      const labelEl = btn.querySelector<HTMLElement>(".tools-sub-label");
      if (labelEl) {
        labelEl.textContent = labels[id];
      }
    });
  }

  function renderSnapshotsPanel(host: HTMLElement): void {
    const copy = getCopy(state.language);
    const wrap = el("div", "tools-snapshots-wrap");

    const topBar = el("div", "surface-row tools-snap-header");
    let subText: string;
    if (!state.snapshotsLoaded && state.loadingSnapshots) {
      subText = copy.snapshots.loading;
    } else if (!state.snapshotsSupported) {
      subText = state.snapshotsNote ?? copy.snapshots.unsupported;
    } else if (state.snapshots.length === 0) {
      subText = copy.snapshots.empty;
    } else {
      subText = copy.snapshots.summaryLine(state.snapshots.length);
    }

    const titleWrap = el("div", "group-row-main");
    titleWrap.append(
      el("h2", "section-heading", copy.snapshots.title),
      el("p", "group-row-sub", subText),
    );

    const controls = el("div", "dev-inline-actions");
    if (state.snapshotsLoaded && state.snapshotsSupported && state.snapshots.length > 0) {
      controls.append(
        el(
          "span",
          "snapshot-count-pill has-items tabular",
          formatInt(state.snapshots.length, state.language),
        ),
      );
    }
    const refreshBtn = el("button", "btn btn-secondary btn-icon-xs");
    refreshBtn.id = "tools-snap-refresh-btn";
    refreshBtn.type = "button";
    refreshBtn.disabled = state.loadingSnapshots || state.deletingSnapshots;
    refreshBtn.classList.toggle("is-spinning", state.loadingSnapshots);
    refreshBtn.setAttribute("aria-label", copy.snapshots.refreshAria);
    refreshBtn.title = copy.snapshots.refreshAria;
    refreshBtn.append(icon(RefreshCw, 12));
    refreshBtn.addEventListener("click", () => {
      void deps.onRefreshSnapshots(false);
    });
    controls.append(refreshBtn);
    topBar.append(titleWrap, controls);
    wrap.append(topBar);

    if (!state.snapshotsSupported || state.snapshots.length === 0) {
      wrap.append(
        createEmptyState(
          History,
          !state.snapshotsSupported ? copy.snapshots.unsupported : copy.snapshots.empty,
          copy.snapshots.hint,
          undefined,
          state.snapshotsSupported ? "ok" : "warn",
        ),
      );
      host.replaceChildren(wrap);
      return;
    }

    wrap.append(el("p", "muted tools-snap-hint", copy.snapshots.hint));

    const list = el("div", "inset-group snapshots-list-panel");
    for (const snap of state.snapshots) {
      const row = el("div", "group-row snapshot-item-row");
      const info = el("div", "snapshot-info");
      const formattedDate = formatSnapshotTimestamp(snap.timestampIso, state.language);
      const age = formatSnapshotAge(snap.timestampIso, state.language);

      const dateEl = el("span", "snapshot-date tabular", formattedDate);
      dateEl.title = snap.id;
      info.append(dateEl);
      if (age) {
        info.append(el("span", "snapshot-meta", `${age} · ${snap.volume}`));
      }

      const delBtn = el("button", "btn btn-ghost btn-xs");
      delBtn.type = "button";
      delBtn.disabled = isMutating() || isScanningAny();
      delBtn.append(icon(Trash2, 12), document.createTextNode(copy.snapshots.remove));
      delBtn.addEventListener("click", () => {
        state.pendingConfirm = {
          kind: "snapshot",
          originTab: "tools",
          isPermanent: true,
          dateTokens: [snap.dateToken],
          getLabel: () =>
            getCopy(state.language).snapshots.confirmSingle(
              formatSnapshotTimestamp(snap.timestampIso, state.language),
            ),
        };
        updateConfirmBar();
      });

      row.append(info, delBtn);
      list.append(row);
    }
    wrap.append(list);

    if (state.snapshots.length > 1) {
      const footerRow = el("div", "snapshot-footer");
      const clearAllBtn = el("button", "btn btn-secondary btn-xs");
      clearAllBtn.type = "button";
      clearAllBtn.disabled = isMutating() || isScanningAny();
      clearAllBtn.append(icon(Trash2, 12), document.createTextNode(copy.snapshots.clearAll));
      clearAllBtn.addEventListener("click", () => {
        const tokens = state.snapshots.map((snap) => snap.dateToken);
        state.pendingConfirm = {
          kind: "snapshot",
          originTab: "tools",
          isPermanent: true,
          dateTokens: tokens,
          getLabel: () => getCopy(state.language).snapshots.confirmAll(tokens.length),
        };
        updateConfirmBar();
      });
      footerRow.append(clearAllBtn);
      wrap.append(footerRow);
    }

    host.replaceChildren(wrap);
  }

  function render(skipActivePanelRender = false): void {
    const copy = getCopy(state.language);
    const { nav, host } = ensureShell();
    if (nav.parentElement !== deps.panel || host.parentElement !== deps.panel) {
      deps.panel.replaceChildren(nav, host);
    }
    syncSubNav();

    if (state.activeToolsSubTab === "uninstaller") {
      if (deps.uninstallerMountEl.parentElement !== host) {
        host.replaceChildren(deps.uninstallerMountEl);
      }
      if (!skipActivePanelRender) {
        deps.uninstallerPanel.render();
      }
      return;
    }

    if (state.activeToolsSubTab === "dev") {
      const devEnabled =
        state.settingsDraft?.devToolsEnabled ?? state.aiConfig?.devToolsEnabled ?? false;
      if (!devEnabled) {
        const enableBtn = el("button", "btn btn-primary", copy.tools.devEnableAction);
        enableBtn.type = "button";
        enableBtn.disabled = !state.aiConfig || isMutating();
        enableBtn.addEventListener("click", () => {
          void deps.onEnableDevTools();
        });
        host.replaceChildren(
          createEmptyState(
            Terminal,
            copy.tools.devEnableTitle,
            copy.tools.devEnableDesc,
            enableBtn,
            "accent",
          ),
        );
        return;
      }
      if (deps.devMountEl.parentElement !== host) {
        host.replaceChildren(deps.devMountEl);
      }
      if (!skipActivePanelRender) {
        deps.devPanel.render();
      }
      return;
    }

    renderSnapshotsPanel(host);
  }

  return {
    render,
    syncSubNav,
  };
}
