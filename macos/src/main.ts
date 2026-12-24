import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { createAppActions } from "./actions";
import {
  registerConfirmExecutor,
  showToast,
  syncAtmosphere,
  updateChrome,
  updateConfirmBar,
} from "./confirm-bar";
import { createDevPanel, type DevConfirmRequest } from "./dev/dev-panel";
import { el, mustEl } from "./dom";
import { getCopy } from "./i18n";
import {
  applyTheme,
  isMutating,
  isScanningAny,
  registerBusyHooks,
  state,
  subViewScrollTop,
  tabScrollTop,
  type TabId,
  type ToolsSubTab,
} from "./state";
import type { AiConfig, DiskHealth, UserRulesStatus } from "./types";
import { createUninstallerPanel, type UninstallerConfirmRequest } from "./uninstaller-panel";
import { createItemsView } from "./views/items-view";
import { createSettingsView } from "./views/settings-view";
import { createSummaryView } from "./views/summary-view";
import { createToolsView } from "./views/tools-view";

const panelResumo = mustEl<HTMLElement>("panel-resumo");
const panelItens = mustEl<HTMLElement>("panel-itens");
const panelTools = mustEl<HTMLElement>("panel-tools");
const panelAjustes = mustEl<HTMLElement>("panel-ajustes");
const openMapBtn = mustEl<HTMLButtonElement>("open-map");
const updateHeaderBtn = mustEl<HTMLButtonElement>("update-header-btn");
const rescanIconBtn = mustEl<HTMLButtonElement>("rescan-icon-btn");
const tabResumoBtn = mustEl<HTMLButtonElement>("tab-resumo");
const tabItensBtn = mustEl<HTMLButtonElement>("tab-itens");
const tabToolsBtn = mustEl<HTMLButtonElement>("tab-tools");
const tabAjustesBtn = mustEl<HTMLButtonElement>("tab-ajustes");
const confirmCancelBtn = mustEl<HTMLButtonElement>("confirm-cancel-btn");
const tabButtons = [tabResumoBtn, tabItensBtn, tabToolsBtn, tabAjustesBtn];

const devMountEl = el("div", "dev-subview-mount");
const uninstallerMountEl = el("div", "dev-subview-mount");

function isDevEnabled(): boolean {
  return Boolean(state.settingsDraft?.devToolsEnabled ?? state.aiConfig?.devToolsEnabled);
}

const actions = createAppActions({
  renderActiveTab: () => renderActiveTab(),
  renderSummary: () => summaryView.render(),
  renderItems: () => itemsView.render(),
  renderTools: () => toolsView.render(),
  updateScanProgress: (text) => summaryView.updateProgressText(text),
});

function openDiskMap(): void {
  void invoke("open_map").catch((error) => showToast(String(error), "error"));
}

const devPanel = createDevPanel({
  container: devMountEl,
  isVisible: () =>
    state.activeTab === "tools" && state.activeToolsSubTab === "dev" && isDevEnabled(),
  getLanguage: () => state.language,
  isGlobalBusy: () =>
    state.scanning || state.trashing || state.deletingSnapshots || uninstallerPanel.isBusy(),
  requestConfirm: (req: DevConfirmRequest) => {
    state.pendingConfirm = { kind: "dev", originTab: "tools", ...req };
    updateConfirmBar();
  },
  clearConfirm: () => {
    if (state.pendingConfirm?.kind === "dev" && !isMutating()) {
      state.pendingConfirm = null;
      updateConfirmBar();
    }
  },
  showToast,
  revealInFinder: actions.revealInFinder,
  onStateChange: () => {
    updateChrome();
    updateConfirmBar();
  },
  onCleaned: actions.handleExternalCleanup,
});

const uninstallerPanel = createUninstallerPanel({
  container: uninstallerMountEl,
  isVisible: () => state.activeTab === "tools" && state.activeToolsSubTab === "uninstaller",
  getLanguage: () => state.language,
  isGlobalBusy: () =>
    state.scanning || state.trashing || state.deletingSnapshots || devPanel.isBusy(),
  requestConfirm: (req: UninstallerConfirmRequest) => {
    state.pendingConfirm = { kind: "uninstaller", originTab: "tools", ...req };
    updateConfirmBar();
  },
  clearConfirm: (force = false) => {
    if (state.pendingConfirm?.kind === "uninstaller" && (force || !isMutating())) {
      state.pendingConfirm = null;
      updateConfirmBar();
    }
  },
  showToast,
  revealInFinder: actions.revealInFinder,
  onStateChange: () => {
    updateChrome();
    updateConfirmBar();
  },
  onUninstalled: actions.handleExternalCleanup,
});

registerBusyHooks({
  isDevBusy: () => devPanel.isBusy(),
  isDevScanning: () => devPanel.isScanning(),
  isUninstallerBusy: () => uninstallerPanel.isBusy(),
  isUninstallerLoading: () => uninstallerPanel.isLoading(),
});

const settingsView = createSettingsView({
  panel: panelAjustes,
  onRenderActiveTab: () => renderActiveTab(),
  onOpenDevInTools: () => openToolsSubTab("dev"),
  onDevModeChanged: (enabled) => {
    if (!enabled) {
      devPanel.deactivate();
    } else if (state.activeTab === "tools" && state.activeToolsSubTab === "dev") {
      devPanel.activate();
    }
  },
  onCheckUpdates: actions.checkUpdates,
  onInstallUpdate: actions.installUpdate,
});

const itemsView = createItemsView({
  panel: panelItens,
  onRunScan: actions.runScan,
  onRequestCleanSafe: actions.requestCleanSafeTargets,
  onRevealInFinder: actions.revealInFinder,
  onIgnorePath: actions.ignorePath,
});

const summaryView = createSummaryView({
  panel: panelResumo,
  onRunScan: actions.runScan,
  onRequestCleanSafe: actions.requestCleanSafeTargets,
  onSaveScanProfile: (profile, notify) => settingsView.saveScanProfilePreference(profile, notify),
  onSelectCategory: (category) => {
    state.riskFilter = "todos";
    state.categoryFilter = category;
    state.searchQuery = "";
    tabScrollTop.itens = 0;
    setActiveTab("itens");
  },
  onViewAllItems: () => {
    state.riskFilter = "todos";
    state.categoryFilter = null;
    state.searchQuery = "";
    tabScrollTop.itens = 0;
    setActiveTab("itens");
  },
  onInspectItem: (item) => {
    state.highlightedItemId = item.id;
    itemsView.scheduleScrollHighlighted();
    if (item.subitems.length > 0) {
      state.expandedItemIds.add(item.id);
    }
    state.riskFilter = "todos";
    state.categoryFilter = null;
    state.searchQuery = "";
    setActiveTab("itens", false);
  },
  onOpenDiskMap: openDiskMap,
});

const toolsView = createToolsView({
  panel: panelTools,
  uninstallerMountEl,
  uninstallerPanel,
  devMountEl,
  devPanel,
  onSelectSubTab: openToolsSubTab,
  onEnableDevTools: async () => {
    if (!state.aiConfig) {
      return;
    }
    if (state.settingsDraft) {
      state.settingsDraft.devToolsEnabled = true;
    }
    await settingsView.saveDevToolsEnabledPreference(true);
    openToolsSubTab("dev");
  },
  onRefreshSnapshots: (silent) => actions.refreshSnapshots(silent),
});

function getTabScrollContainer(tab: TabId): HTMLElement | null {
  if (tab === "resumo") {
    return panelResumo;
  }
  if (tab === "itens") {
    return panelItens.querySelector<HTMLElement>(".items-list");
  }
  if (tab === "tools") {
    if (state.activeToolsSubTab === "uninstaller") {
      return uninstallerMountEl.querySelector<HTMLElement>(".uninstaller-list");
    }
    if (state.activeToolsSubTab === "dev") {
      return devMountEl.querySelector<HTMLElement>(".dev-body");
    }
    return panelTools.querySelector<HTMLElement>(".tools-snapshots-wrap");
  }
  return panelAjustes;
}

function saveTabScroll(tab: TabId): void {
  const scroller = getTabScrollContainer(tab);
  if (!scroller) {
    return;
  }
  if (tab === "tools") {
    subViewScrollTop[state.activeToolsSubTab] = scroller.scrollTop;
  } else {
    tabScrollTop[tab] = scroller.scrollTop;
  }
}

function restoreTabScroll(tab: TabId): void {
  const scroller = getTabScrollContainer(tab);
  if (!scroller) {
    return;
  }
  if (tab === "tools") {
    scroller.scrollTop = subViewScrollTop[state.activeToolsSubTab];
  } else {
    scroller.scrollTop = tabScrollTop[tab];
  }
}

function renderActiveTab(skipToolsPanelRender = false): void {
  syncAtmosphere();
  updateChrome();
  updateConfirmBar();
  if (state.activeTab === "resumo") {
    summaryView.render();
  } else if (state.activeTab === "itens") {
    itemsView.render();
  } else if (state.activeTab === "tools") {
    toolsView.render(skipToolsPanelRender);
  } else {
    settingsView.render();
  }
}

function openToolsSubTab(subTab: ToolsSubTab): void {
  if (isMutating()) {
    return;
  }
  const switchingFromUninstaller =
    state.activeTab === "tools" &&
    state.activeToolsSubTab === "uninstaller" &&
    subTab !== "uninstaller";
  const switchingFromDev =
    state.activeTab === "tools" && state.activeToolsSubTab === "dev" && subTab !== "dev";

  saveTabScroll(state.activeTab);
  if (switchingFromUninstaller) {
    uninstallerPanel.deactivate();
  }
  if (switchingFromDev) {
    devPanel.deactivate();
  }
  if (
    state.pendingConfirm &&
    !isMutating() &&
    ((state.pendingConfirm.kind === "uninstaller" && subTab !== "uninstaller") ||
      (state.pendingConfirm.kind === "dev" && subTab !== "dev") ||
      (state.pendingConfirm.kind === "snapshot" && subTab !== "snapshots"))
  ) {
    state.pendingConfirm = null;
    updateConfirmBar();
  }

  state.activeToolsSubTab = subTab;
  if (state.activeTab !== "tools") {
    setActiveTab("tools");
    return;
  }

  toolsView.render(true);
  if (subTab === "uninstaller") {
    uninstallerPanel.activate();
  } else if (subTab === "dev" && isDevEnabled()) {
    devPanel.activate();
  }
  restoreTabScroll("tools");
}

function setActiveTab(tab: TabId, preserveScroll = true): void {
  saveTabScroll(state.activeTab);
  if (state.activeTab === "tools" && tab !== "tools") {
    if (state.activeToolsSubTab === "uninstaller") {
      uninstallerPanel.deactivate();
    } else if (state.activeToolsSubTab === "dev") {
      devPanel.deactivate();
    }
  }
  state.activeTab = tab;
  for (const btn of tabButtons) {
    const isMatch = btn.dataset.tab === tab;
    btn.classList.toggle("is-active", isMatch);
    btn.setAttribute("aria-selected", String(isMatch));
    btn.tabIndex = isMatch ? 0 : -1;
  }
  panelResumo.hidden = tab !== "resumo";
  panelItens.hidden = tab !== "itens";
  panelTools.hidden = tab !== "tools";
  panelAjustes.hidden = tab !== "ajustes";

  if (state.pendingConfirm && state.pendingConfirm.originTab !== tab && !isMutating()) {
    state.pendingConfirm = null;
  }

  const activatingUninstaller = tab === "tools" && state.activeToolsSubTab === "uninstaller";
  const activatingDev = tab === "tools" && state.activeToolsSubTab === "dev" && isDevEnabled();
  renderActiveTab(activatingUninstaller || activatingDev);
  if (activatingUninstaller) {
    uninstallerPanel.activate();
  } else if (activatingDev) {
    devPanel.activate();
  }
  if (preserveScroll) {
    restoreTabScroll(tab);
  }
}

function executePendingConfirm(): void {
  const pending = state.pendingConfirm;
  if (!pending) {
    return;
  }
  if (pending.kind === "trash") {
    void actions.executeTrash(pending.paths);
  } else if (pending.kind === "snapshot") {
    void actions.executeDeleteSnapshots(pending.dateTokens);
  } else {
    void (async () => {
      try {
        await pending.onConfirm();
      } finally {
        if (state.pendingConfirm === pending) {
          state.pendingConfirm = null;
        }
        updateChrome();
        updateConfirmBar();
      }
    })();
  }
}

function wireEvents(): void {
  registerConfirmExecutor(executePendingConfirm);
  openMapBtn.addEventListener("click", openDiskMap);

  for (const btn of tabButtons) {
    btn.addEventListener("click", () => {
      const target = btn.dataset.tab as TabId | undefined;
      if (target) {
        setActiveTab(target);
      }
    });
    btn.addEventListener("keydown", (event) => {
      let nextIdx: number | null = null;
      if (event.key === "ArrowRight" || event.key === "ArrowLeft") {
        const idx = tabButtons.indexOf(btn);
        nextIdx =
          (idx + (event.key === "ArrowRight" ? 1 : -1) + tabButtons.length) % tabButtons.length;
      } else if (event.key === "Home") {
        nextIdx = 0;
      } else if (event.key === "End") {
        nextIdx = tabButtons.length - 1;
      }
      if (nextIdx === null) {
        return;
      }
      event.preventDefault();
      const next = tabButtons[nextIdx];
      next.focus();
      const target = next.dataset.tab as TabId | undefined;
      if (target) {
        setActiveTab(target);
      }
    });
  }

  updateHeaderBtn.addEventListener("click", () => {
    if (state.installingUpdate || state.checkingUpdate) {
      return;
    }
    void (state.updateResult?.updateAvailable ? actions.installUpdate() : actions.checkUpdates());
  });

  rescanIconBtn.addEventListener("click", () => {
    void actions.runScan();
  });

  confirmCancelBtn.addEventListener("click", () => {
    state.pendingConfirm = null;
    updateConfirmBar();
  });

  window.addEventListener("focus", () => {
    if (state.fdaGranted === false && !state.fdaDismissed) {
      void actions.refreshFullDiskAccess();
    }
  });

  window.addEventListener("keydown", (event) => {
    if (event.key === "Escape") {
      if (state.pendingConfirm !== null) {
        event.preventDefault();
        if (!isMutating()) {
          state.pendingConfirm = null;
          updateConfirmBar();
        }
        return;
      }
      if (state.activeTab === "itens" && itemsView.handleSearchEscape()) {
        event.preventDefault();
        return;
      }
      if (
        state.activeTab === "tools" &&
        state.activeToolsSubTab === "uninstaller" &&
        uninstallerPanel.handleSearchEscape()
      ) {
        event.preventDefault();
      }
      return;
    }

    const mod = event.metaKey || event.ctrlKey;
    if (mod && !event.altKey && !event.shiftKey) {
      const key = event.key.toLowerCase();
      if (key === "r") {
        event.preventDefault();
        if (!isScanningAny() && !isMutating()) {
          void actions.runScan();
        }
      } else if (key === "m") {
        event.preventDefault();
        openDiskMap();
      } else if (key === "u") {
        event.preventDefault();
        openToolsSubTab("uninstaller");
      } else if (key === "f") {
        event.preventDefault();
        if (state.activeTab === "tools" && state.activeToolsSubTab === "uninstaller") {
          uninstallerPanel.focusSearch();
        } else {
          setActiveTab("itens");
          itemsView.focusSearch();
        }
      } else if (key === "1") {
        event.preventDefault();
        setActiveTab("resumo");
      } else if (key === "2") {
        event.preventDefault();
        setActiveTab("itens");
      } else if (key === "3") {
        event.preventDefault();
        setActiveTab("tools");
      } else if (key === "4") {
        event.preventDefault();
        setActiveTab("ajustes");
      }
    }
  });

  void listen<string>("tray-action", (event) => {
    const action = event.payload;
    if (action === "developer") {
      if (isMutating()) return;
      openToolsSubTab("dev");
      if (!isDevEnabled()) {
        showToast(getCopy(state.language).tools.devEnableDesc);
      }
    } else if (action === "cleanup") {
      if (!isMutating()) {
        setActiveTab(state.summary ? "itens" : "resumo");
      }
    } else if (action === "scan") {
      if (isMutating()) return;
      if (state.activeTab !== "resumo") {
        setActiveTab("resumo");
      }
      void actions.runScan();
    } else if (action === "uninstaller") {
      openToolsSubTab("uninstaller");
    } else if (action === "settings") {
      setActiveTab("ajustes");
    }
  }).catch(() => {
    // Non-fatal in non-Tauri browser preview.
  });
}

async function init(): Promise<void> {
  applyTheme(state.theme);
  wireEvents();
  state.loadingSnapshots = true;
  renderActiveTab();

  const [versionResult, diskResult, configResult, autostartResult, rulesResult] =
    await Promise.allSettled([
      invoke<string>("get_app_version"),
      invoke<DiskHealth>("get_disk_health"),
      invoke<AiConfig>("get_ai_config"),
      invoke<boolean>("get_autostart_enabled"),
      invoke<UserRulesStatus>("get_user_rules_status"),
    ]);

  if (versionResult.status === "fulfilled") {
    state.appVersion = versionResult.value;
  }
  if (diskResult.status === "fulfilled") {
    state.diskHealth = diskResult.value;
  }
  if (configResult.status === "fulfilled") {
    state.aiConfig = configResult.value;
    state.language = configResult.value.language;
  }
  if (autostartResult.status === "fulfilled") {
    state.autostartEnabled = autostartResult.value;
  }
  if (rulesResult.status === "fulfilled") {
    state.userRulesStatus = rulesResult.value;
  }

  renderActiveTab();

  window.requestAnimationFrame(() => {
    void actions.refreshSnapshots(true, true);
    void actions.refreshFullDiskAccess();
  });
}

void init();
