/* Vanilla TS microinteractions following microinteraction-polish patterns
   with full prefers-reduced-motion compliance and zero external deps. */

const REDUCED_MOTION_QUERY = "(prefers-reduced-motion: reduce)";

function prefersReducedMotion(): boolean {
  try {
    return window.matchMedia(REDUCED_MOTION_QUERY).matches;
  } catch {
    return false;
  }
}

const activeCounters = new WeakMap<HTMLElement, number>();

export function animateByteValue(
  el: HTMLElement,
  fromBytes: number,
  toBytes: number,
  formatFn: (bytes: number) => string,
  durationMs = 360,
): void {
  const prevRaf = activeCounters.get(el);
  if (prevRaf !== undefined) {
    window.cancelAnimationFrame(prevRaf);
    activeCounters.delete(el);
  }

  const safeFrom = Number.isFinite(fromBytes) ? Math.max(0, fromBytes) : 0;
  const safeTo = Number.isFinite(toBytes) ? Math.max(0, toBytes) : 0;

  if (
    prefersReducedMotion() ||
    durationMs <= 0 ||
    Math.abs(safeTo - safeFrom) < 1024
  ) {
    el.textContent = formatFn(safeTo);
    return;
  }

  const start = window.performance.now();
  const delta = safeTo - safeFrom;

  const tick = (now: number): void => {
    const t = Math.min(1, (now - start) / durationMs);
    // Exponential ease-out matching --ease-out feel
    const eased = t === 1 ? 1 : 1 - Math.pow(1 - t, 3);
    el.textContent = formatFn(safeFrom + delta * eased);
    if (t < 1) {
      const raf = window.requestAnimationFrame(tick);
      activeCounters.set(el, raf);
    } else {
      activeCounters.delete(el);
    }
  };

  const raf = window.requestAnimationFrame(tick);
  activeCounters.set(el, raf);
}

export interface HoldToConfirmOptions {
  durationMs?: number;
  isHoldRequired: () => boolean;
  isEnabled: () => boolean;
  onTrigger: () => void;
}

export interface HoldToConfirmHandle {
  reset: () => void;
}

export function attachHoldToConfirm(
  button: HTMLButtonElement,
  options: HoldToConfirmOptions,
): HoldToConfirmHandle {
  const durationMs = options.durationMs ?? 1200;
  let holdTimer: number | undefined;
  let holdRaf: number | undefined;
  let holdStart = 0;
  let holding = false;
  let triggered = false;
  let activePointerId: number | null = null;

  function setProgress(ratio: number): void {
    const clamped = Math.max(0, Math.min(1, ratio));
    button.style.setProperty("--hold-pct", clamped.toFixed(3));
    if (options.isHoldRequired()) {
      button.setAttribute("aria-valuenow", String(Math.round(clamped * 100)));
    }
  }

  function clearTimers(): void {
    if (holdTimer !== undefined) {
      window.clearTimeout(holdTimer);
      holdTimer = undefined;
    }
    if (holdRaf !== undefined) {
      window.cancelAnimationFrame(holdRaf);
      holdRaf = undefined;
    }
  }

  function reset(): void {
    clearTimers();
    holding = false;
    triggered = false;
    activePointerId = null;
    button.classList.remove("is-holding");
    setProgress(0);
  }

  function complete(): void {
    if (!holding || triggered) {
      return;
    }
    clearTimers();
    holding = false;
    triggered = true;
    button.classList.remove("is-holding");
    setProgress(1);
    options.onTrigger();
  }

  function startHold(): void {
    if (holding || !options.isEnabled() || !options.isHoldRequired()) {
      return;
    }
    reset();
    holding = true;
    triggered = false;
    holdStart = window.performance.now();
    button.classList.add("is-holding");

    if (prefersReducedMotion()) {
      setProgress(1);
      holdTimer = window.setTimeout(complete, durationMs);
      return;
    }

    const step = (now: number): void => {
      if (!holding) {
        return;
      }
      const ratio = (now - holdStart) / durationMs;
      setProgress(ratio);
      if (ratio >= 1) {
        complete();
        return;
      }
      holdRaf = window.requestAnimationFrame(step);
    };
    holdRaf = window.requestAnimationFrame(step);
  }

  function cancelHold(): void {
    if (!holding) {
      return;
    }
    reset();
  }

  button.addEventListener("pointerdown", (event) => {
    if (!options.isHoldRequired() || !options.isEnabled() || event.button !== 0) {
      return;
    }
    activePointerId = event.pointerId;
    try {
      button.setPointerCapture(event.pointerId);
    } catch {
      // Ignore synthetic events without capture support.
    }
    startHold();
  });

  const endPointer = (event: PointerEvent): void => {
    if (activePointerId !== null && event.pointerId !== activePointerId) {
      return;
    }
    if (holding) {
      cancelHold();
    }
    activePointerId = null;
  };

  button.addEventListener("pointerup", endPointer);
  button.addEventListener("pointercancel", endPointer);
  button.addEventListener("pointerleave", (event) => {
    if (activePointerId === null && holding && event.pointerType === "mouse") {
      cancelHold();
    }
  });

  button.addEventListener("keydown", (event) => {
    if (!options.isHoldRequired() || !options.isEnabled()) {
      return;
    }
    if (event.key === " " || event.key === "Enter") {
      event.preventDefault();
      if (!event.repeat) {
        startHold();
      }
    }
  });

  button.addEventListener("keyup", (event) => {
    if (event.key === " " || event.key === "Enter") {
      if (holding) {
        cancelHold();
      }
    }
  });

  button.addEventListener("blur", () => {
    if (holding) {
      cancelHold();
    }
  });

  button.addEventListener("click", (event) => {
    if (!options.isEnabled()) {
      return;
    }
    if (options.isHoldRequired()) {
      // Prevent accidental single click on irreversible actions.
      event.preventDefault();
      return;
    }
    options.onTrigger();
  });

  return { reset };
}

export function createProgressRing(size = 15): SVGSVGElement {
  const ns = "http://www.w3.org/2000/svg";
  const svg = document.createElementNS(ns, "svg");
  svg.setAttribute("width", String(size));
  svg.setAttribute("height", String(size));
  svg.setAttribute("viewBox", "0 0 24 24");
  svg.setAttribute("fill", "none");
  svg.setAttribute("aria-hidden", "true");
  svg.classList.add("progress-ring");

  const track = document.createElementNS(ns, "circle");
  track.setAttribute("cx", "12");
  track.setAttribute("cy", "12");
  track.setAttribute("r", "9");
  track.setAttribute("stroke", "currentColor");
  track.setAttribute("stroke-opacity", "0.22");
  track.setAttribute("stroke-width", "2.5");

  const arc = document.createElementNS(ns, "circle");
  arc.setAttribute("cx", "12");
  arc.setAttribute("cy", "12");
  arc.setAttribute("r", "9");
  arc.setAttribute("stroke", "currentColor");
  arc.setAttribute("stroke-width", "2.5");
  arc.setAttribute("stroke-linecap", "round");
  arc.setAttribute("stroke-dasharray", "28 57");
  arc.classList.add("progress-ring-arc");

  svg.append(track, arc);
  return svg;
}
