import { z } from "zod";
import { apiRequest, getCsrfToken, setCsrfToken } from "./api";
import { LoginResponseSchema, type LoginResponse } from "./schemas";

export const DesktopInfoSchema = z.object({
  is_desktop: z.boolean(),
  version: z.string(),
  gateway_url: z.string(),
  data_dir: z.string(),
  db_mode: z.enum(["embedded", "external"]),
  external_database_configured: z.boolean(),
  minimize_to_tray: z.boolean(),
  autostart: z.boolean(),
  password_lock_enabled: z.boolean(),
  local_quick_mode_available: z.boolean(),
});
export type DesktopInfo = z.infer<typeof DesktopInfoSchema>;

/**
 * Probes whether the UI is currently running inside the native NEUROUTE Desktop shell.
 * Returns `null` cleanly when running in standard browser/Docker/server mode.
 */
export async function fetchDesktopInfo(): Promise<DesktopInfo | null> {
  try {
    const resp = await fetch("/api/desktop/info", {
      method: "GET",
      credentials: "include",
      headers: { Accept: "application/json" },
    });
    if (!resp.ok) return null;
    const raw: unknown = await resp.json();
    const parsed = DesktopInfoSchema.safeParse(raw);
    return parsed.success ? parsed.data : null;
  } catch {
    return null;
  }
}

/**
 * 1-click personal local entry available strictly inside NEUROUTE Desktop on 127.0.0.1
 * when the user has not enabled password lock.
 */
export async function desktopQuickEnter(): Promise<LoginResponse> {
  const res = await apiRequest("/api/desktop/quick-enter", LoginResponseSchema, {
    method: "POST",
    body: {},
  });
  setCsrfToken(res.csrf_token);
  return res;
}

export interface UpdateDesktopPreferencesPayload {
  minimize_to_tray?: boolean;
  autostart?: boolean;
  password_lock_enabled?: boolean;
  db_mode?: "embedded" | "external";
  external_database_url?: string | null;
}

export async function updateDesktopPreferences(
  payload: UpdateDesktopPreferencesPayload,
): Promise<DesktopInfo> {
  return apiRequest("/api/desktop/preferences", DesktopInfoSchema, {
    method: "PATCH",
    body: payload,
  });
}

export async function openDesktopDataFolder(): Promise<void> {
  const headers: Record<string, string> = { Accept: "application/json" };
  const csrf = getCsrfToken();
  if (csrf) headers["X-CSRF-Token"] = csrf;
  await fetch("/api/desktop/open-data-folder", {
    method: "POST",
    credentials: "include",
    headers,
  });
}
