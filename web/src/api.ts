import { useCallback, useEffect, useRef, useState } from "react";

export class ApiError extends Error {
  code: string;
  details?: unknown;
  constructor(code: string, message: string, details?: unknown) {
    super(message);
    this.code = code;
    this.details = details;
  }
}

async function request<T>(method: string, path: string, body?: unknown): Promise<T> {
  const res = await fetch(path, {
    method,
    headers: method === "GET" ? {} : { "Content-Type": "application/json", "X-Otoro": "1" },
    body: body === undefined ? undefined : JSON.stringify(body),
  });
  const data = await res.json().catch(() => null);
  if (!res.ok) {
    const err = data?.error ?? { code: "http", message: res.statusText };
    throw new ApiError(err.code, err.message, err.details);
  }
  return data as T;
}

export const api = {
  get: <T,>(path: string) => request<T>("GET", path),
  post: <T,>(path: string, body: unknown = {}) => request<T>("POST", path, body),
  patch: <T,>(path: string, body: unknown = {}) => request<T>("PATCH", path, body),
  del: <T,>(path: string) => request<T>("DELETE", path),
};

// ── Live updates from the server ────────────────────────────────────────

type Listener = (event: string, data: any) => void;
const listeners = new Set<Listener>();
let source: EventSource | null = null;
let version = 0;
const versionListeners = new Set<(v: number) => void>();

function ensureSource() {
  if (source) return;
  source = new EventSource("/api/events");
  const dispatch = (name: string) => (e: MessageEvent) => {
    const data = JSON.parse(e.data);
    if (name === "changed" || name === "hello") {
      version = data.version;
      for (const l of versionListeners) l(version);
    }
    for (const l of listeners) l(name, data);
  };
  for (const name of ["hello", "changed", "progress", "analysis"]) source.addEventListener(name, dispatch(name) as EventListener);
  source.onerror = () => {
    // EventSource reconnects by itself; nothing to do.
  };
}

export function useServerEvents(listener: Listener) {
  const ref = useRef(listener);
  ref.current = listener;
  useEffect(() => {
    ensureSource();
    const l: Listener = (e, d) => ref.current(e, d);
    listeners.add(l);
    return () => void listeners.delete(l);
  }, []);
}

export function useDataVersion(): number {
  const [v, setV] = useState(version);
  useEffect(() => {
    ensureSource();
    versionListeners.add(setV);
    return () => void versionListeners.delete(setV);
  }, []);
  return v;
}

/** Fetch JSON and refetch whenever the workspace data changes. */
export function useApi<T>(path: string | null, deps: unknown[] = []) {
  const v = useDataVersion();
  const [data, setData] = useState<T | null>(null);
  const [error, setError] = useState<ApiError | null>(null);
  const [loading, setLoading] = useState(false);
  const [tick, setTick] = useState(0);
  useEffect(() => {
    if (!path) return;
    let cancelled = false;
    setLoading(true);
    api
      .get<T>(path)
      .then((d) => {
        if (!cancelled) {
          setData(d);
          setError(null);
        }
      })
      .catch((e) => !cancelled && setError(e))
      .finally(() => !cancelled && setLoading(false));
    return () => {
      cancelled = true;
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [path, v, tick, ...deps]);
  const reload = useCallback(() => setTick((t) => t + 1), []);
  return { data, error, loading, reload };
}
