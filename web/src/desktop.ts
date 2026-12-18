/**
 * Optional bridge to the native Rust desktop shell (tao + wry).
 * In regular browser mode every helper degrades cleanly to a no-op.
 */

export interface OtoroDesktopBridge {
  platform: "macos" | "windows" | "linux";
  pickDirectory(title?: string): Promise<string | null>;
  saveDownload(urlPath: string, suggestedName: string): Promise<boolean>;
  openWorkspace(mode: "open" | "create" | "demo", path?: string): Promise<void>;
  startDrag(): void;
  toggleZoom(): void;
}

declare global {
  interface Window {
    __OTORO_DESKTOP__?: OtoroDesktopBridge;
  }
}

export function desktopBridge(): OtoroDesktopBridge | null {
  return typeof window !== "undefined" ? (window.__OTORO_DESKTOP__ ?? null) : null;
}

export function isDesktop(): boolean {
  return desktopBridge() !== null;
}

export function isMacDesktop(): boolean {
  return desktopBridge()?.platform === "macos";
}

export async function pickDirectory(title?: string): Promise<string | null> {
  const b = desktopBridge();
  return b ? b.pickDirectory(title) : null;
}

export async function saveDownload(urlPath: string, suggestedName: string): Promise<boolean> {
  const b = desktopBridge();
  return b ? b.saveDownload(urlPath, suggestedName) : false;
}

export async function openWorkspace(mode: "open" | "create" | "demo", path?: string): Promise<void> {
  const b = desktopBridge();
  if (b) await b.openWorkspace(mode, path);
}

export function startWindowDrag(): void {
  desktopBridge()?.startDrag();
}

export function toggleWindowZoom(): void {
  desktopBridge()?.toggleZoom();
}
