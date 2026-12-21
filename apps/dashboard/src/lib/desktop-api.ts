import { z } from "zod";
import {
  ApiRequestError,
  apiRequest,
  getCsrfToken,
  setCsrfToken,
} from "./api";
import {
  LoginResponseSchema,
  type LoginResponse,
} from "./schemas";

const DesktopErrorEnvelopeSchema = z.object({
  error: z.object({
    code: z.string(),
    message: z.string(),
  }),
});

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

export const WorkspaceShortcutSchema = z.object({
  label: z.string(),
  path: z.string(),
});

export const AgentSkillDescriptorSchema = z.object({
  name: z.string(),
  label: z.string(),
  description: z.string(),
  requires_approval_by_default: z.boolean(),
});

export const DesktopAgentStatusSchema = z.object({
  available: z.boolean(),
  workspace_root: z.string(),
  approval_mode: z.enum(["ask", "auto-read-only", "auto-all"]),
  os: z.string(),
  shell: z.string(),
  shortcuts: z.array(WorkspaceShortcutSchema),
  skills: z.array(AgentSkillDescriptorSchema),
});
export type DesktopAgentStatus = z.infer<typeof DesktopAgentStatusSchema>;

export const StartDesktopAgentRunResponseSchema = z.object({
  run_id: z.string(),
  workspace_root: z.string(),
  approval_mode: z.string(),
});
export type StartDesktopAgentRunResponse = z.infer<
  typeof StartDesktopAgentRunResponseSchema
>;

export const LocalChatHistoryStoreSchema = z.object({
  version: z.number().int().optional(),
  save_history: z.boolean().default(true),
  active_thread_id: z.string().nullable().optional(),
  threads: z.array(z.unknown()).default([]),
});
export type LocalChatHistoryStore = z.infer<typeof LocalChatHistoryStoreSchema>;

export type AgentRiskLevel =
  | "read_only"
  | "sensitive_read"
  | "write_file"
  | "run_command";

export type DesktopAgentStreamEvent =
  | {
      type: "thinking";
      step: number;
      max_steps: number;
      universal_mode: boolean;
    }
  | {
      type: "protocol_switched";
      reason: string;
    }
  | {
      type: "turn_meta";
      request_id: string | null;
      provider: string | null;
      model: string | null;
      model_substituted: boolean;
      usage?: {
        prompt_tokens: number;
        completion_tokens: number;
        total_tokens: number;
      } | null;
    }
  | {
      type: "approval_required";
      approval_id: string;
      tool_name: string;
      target: string;
      summary: string;
      details?: string | null;
      risk: AgentRiskLevel;
    }
  | {
      type: "tool_started";
      step_id: string;
      tool_name: string;
      target: string;
      summary: string;
      details?: string | null;
      risk: AgentRiskLevel;
      auto_approved: boolean;
    }
  | {
      type: "tool_finished";
      step_id: string;
      tool_name: string;
      target: string;
      is_error: boolean;
      output_preview: string;
    }
  | {
      type: "completed";
      final_answer: string;
      steps_used: number;
      tool_calls_executed: number;
      tool_calls_denied: number;
      used_universal_protocol: boolean;
      latency_ms: number;
      request_id: string | null;
      provider: string | null;
      model: string | null;
      model_substituted: boolean;
      usage?: {
        prompt_tokens: number;
        completion_tokens: number;
        total_tokens: number;
      } | null;
    }
  | {
      type: "failed";
      code: string;
      message: string;
      request_id: string | null;
    }
  | {
      type: "cancelled";
      message: string;
    };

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

// ============================================================================
// Desktop Local AI Agent APIs (`/api/desktop/agent/*`)
// ============================================================================

export async function fetchDesktopAgentStatus(): Promise<DesktopAgentStatus | null> {
  try {
    return await apiRequest("/api/desktop/agent/status", DesktopAgentStatusSchema);
  } catch {
    return null;
  }
}

export async function updateDesktopAgentConfig(payload: {
  workspace_root?: string;
  approval_mode?: "ask" | "auto-read-only" | "auto-all";
}): Promise<DesktopAgentStatus> {
  return apiRequest("/api/desktop/agent/config", DesktopAgentStatusSchema, {
    method: "PATCH",
    body: payload,
  });
}

const PickWorkspaceResponseSchema = z.object({
  selected: z.boolean(),
  status: DesktopAgentStatusSchema,
});

export async function pickDesktopAgentWorkspace(): Promise<{
  selected: boolean;
  status: DesktopAgentStatus;
}> {
  return apiRequest(
    "/api/desktop/agent/pick-workspace",
    PickWorkspaceResponseSchema,
    {
      method: "POST",
      body: {},
    },
  );
}

export interface StartDesktopAgentRunPayload {
  model: string;
  prompt: string;
  history: Array<{ role: "user" | "assistant"; content: string }>;
  routing_policy?: string;
  allow_fallback?: boolean;
  temperature?: number;
  max_tokens?: number;
  system_prompt?: string;
  workspace_root?: string;
  approval_mode?: "ask" | "auto-read-only" | "auto-all";
  universal_fallback?: boolean;
}

export async function startDesktopAgentRun(
  payload: StartDesktopAgentRunPayload,
): Promise<StartDesktopAgentRunResponse> {
  return apiRequest(
    "/api/desktop/agent/runs",
    StartDesktopAgentRunResponseSchema,
    {
      method: "POST",
      body: payload,
    },
  );
}

export async function streamDesktopAgentEvents(
  runId: string,
  options: {
    signal?: AbortSignal;
    onEvent: (event: DesktopAgentStreamEvent) => void;
  },
): Promise<void> {
  const response = await fetch(
    `/api/desktop/agent/runs/${encodeURIComponent(runId)}/events`,
    {
      method: "GET",
      credentials: "include",
      headers: { Accept: "text/event-stream" },
      signal: options.signal,
    },
  );

  if (!response.ok) {
    let code = "HTTP_ERROR";
    let message = `Gagal terhubung ke stream agen lokal (HTTP ${response.status}).`;
    try {
      const json: unknown = await response.json();
      const parsed = DesktopErrorEnvelopeSchema.safeParse(json);
      if (parsed.success) {
        code = parsed.data.error.code;
        message = parsed.data.error.message;
      }
    } catch {
      // ignore non-json
    }
    throw new ApiRequestError({ status: response.status, code, message });
  }

  const reader = response.body?.getReader();
  if (!reader) {
    throw new Error("Stream SSE agen lokal tidak tersedia pada browser ini.");
  }

  const decoder = new TextDecoder();
  let buffer = "";

  while (true) {
    const { done, value } = await reader.read();
    if (done) break;
    buffer += decoder.decode(value, { stream: true });

    const lines = buffer.split(/\r?\n/);
    buffer = lines.pop() ?? "";

    for (const rawLine of lines) {
      const line = rawLine.trim();
      if (!line.startsWith("data:")) continue;
      const payload = line.slice(5).trim();
      if (!payload) continue;
      try {
        const parsed = JSON.parse(payload) as DesktopAgentStreamEvent;
        if (parsed && typeof parsed.type === "string") {
          options.onEvent(parsed);
        }
      } catch {
        // ignore heartbeat/comment frames
      }
    }
  }
}

export async function respondDesktopAgentApproval(
  runId: string,
  payload: {
    approval_id: string;
    decision: "approve" | "deny";
    reason?: string;
  },
): Promise<void> {
  await apiRequest(
    `/api/desktop/agent/runs/${encodeURIComponent(runId)}/approve`,
    z.object({ ok: z.boolean() }),
    {
      method: "POST",
      body: payload,
    },
  );
}

export async function cancelDesktopAgentRun(runId: string): Promise<void> {
  try {
    await apiRequest(
      `/api/desktop/agent/runs/${encodeURIComponent(runId)}/cancel`,
      z.object({ cancelled: z.boolean() }),
      {
        method: "POST",
        body: {},
      },
    );
  } catch {
    // Best-effort cancel
  }
}

// ============================================================================
// Desktop Local-Device Persistent Chat History (`/api/desktop/chats`)
// ============================================================================

export async function fetchDesktopChats(): Promise<LocalChatHistoryStore | null> {
  try {
    return await apiRequest("/api/desktop/chats", LocalChatHistoryStoreSchema);
  } catch {
    return null;
  }
}

export async function saveDesktopChats(
  store: LocalChatHistoryStore,
): Promise<void> {
  await apiRequest("/api/desktop/chats", LocalChatHistoryStoreSchema, {
    method: "PUT",
    body: store,
  });
}

export async function clearDesktopChats(): Promise<void> {
  await apiRequest(
    "/api/desktop/chats",
    z.object({ cleared: z.boolean() }),
    {
      method: "DELETE",
    },
  );
}
