import { z } from "zod";
import {
  ApiKeySchema,
  AuditLogSchema,
  BatchRegisterModelsResultSchema,
  ConnectionTestSchema,
  CreatedApiKeySchema,
  ImportConfigReportSchema,
  LoginResponseSchema,
  MeSchema,
  ModelDiscoveryResponseSchema,
  ModelSchema,
  MonitoringSchema,
  OrganizationMemberSchema,
  OrganizationSchema,
  ProjectSchema,
  ProviderSchema,
  RequestLogSchema,
  RoutingPolicySchema,
  RuntimeSettingsSchema,
  SetupStatusSchema,
  UsageReportSchema,
  UserSchema,
  type ApiKeyView,
  type AuditLogView,
  type BatchRegisterModelsResult,
  type CapabilityState,
  type ConnectionTestResponse,
  type CreatedApiKeyResponse,
  type ImportConfigReport,
  type LoginResponse,
  type MeResponse,
  type ModelDiscoveryResponse,
  type ModelView,
  type MonitoringResponse,
  type OrganizationMemberView,
  type OrganizationView,
  type ProjectView,
  type ProviderType,
  type ProviderView,
  type RequestLogView,
  type Role,
  type RoutingPolicyView,
  type RoutingStrategy,
  type RuntimeSettingsView,
  type SetupStatusResponse,
  type UsageReport,
  type UserView,
} from "./schemas";

const ErrorEnvelopeSchema = z.object({
  error: z.object({
    code: z.string(),
    message: z.string(),
    request_id: z.string().optional(),
  }),
});

export class ApiRequestError extends Error {
  public readonly status: number;
  public readonly code: string;
  public readonly requestId?: string;
  public readonly retryAfterSecs?: number;

  constructor(params: {
    status: number;
    code: string;
    message: string;
    requestId?: string;
    retryAfterSecs?: number;
  }) {
    super(params.message);
    this.name = "ApiRequestError";
    this.status = params.status;
    this.code = params.code;
    this.requestId = params.requestId;
    this.retryAfterSecs = params.retryAfterSecs;
  }
}

// Non-secret CSRF token kept strictly in JS memory (NEVER persisted in localStorage/sessionStorage).
let inMemoryCsrfToken: string | null = null;

export function setCsrfToken(token: string | null): void {
  inMemoryCsrfToken = token && token.trim().length > 0 ? token.trim() : null;
}

export function getCsrfToken(): string | null {
  return inMemoryCsrfToken;
}

function isMutatingMethod(method: string): boolean {
  const upper = method.toUpperCase();
  return upper !== "GET" && upper !== "HEAD" && upper !== "OPTIONS";
}

export interface RequestOptions {
  method?: string;
  body?: unknown;
  fetchImpl?: typeof fetch;
}

export async function apiRequest<T>(
  path: string,
  schema: z.ZodType<T>,
  options: RequestOptions = {},
): Promise<T> {
  const method = (options.method ?? "GET").toUpperCase();
  const fetchFn = options.fetchImpl ?? globalThis.fetch;
  const headers: Record<string, string> = {
    Accept: "application/json",
  };

  if (options.body !== undefined) {
    headers["Content-Type"] = "application/json";
  }
  if (isMutatingMethod(method) && inMemoryCsrfToken) {
    headers["X-CSRF-Token"] = inMemoryCsrfToken;
  }

  const response = await fetchFn(path, {
    method,
    credentials: "include",
    headers,
    body: options.body !== undefined ? JSON.stringify(options.body) : undefined,
  });

  if (!response.ok) {
    const retryAfterHeader = response.headers.get("retry-after");
    const retryAfterSecs = retryAfterHeader
      ? Number.parseInt(retryAfterHeader, 10)
      : undefined;

    let code = "HTTP_ERROR";
    let message = `Request failed with status ${response.status}.`;
    let requestId: string | undefined;

    try {
      const json: unknown = await response.json();
      const parsed = ErrorEnvelopeSchema.safeParse(json);
      if (parsed.success) {
        code = parsed.data.error.code;
        message = parsed.data.error.message;
        requestId = parsed.data.error.request_id;
      }
    } catch {
      // Non-JSON error body fallback
    }

    throw new ApiRequestError({
      status: response.status,
      code,
      message,
      requestId,
      retryAfterSecs: Number.isFinite(retryAfterSecs)
        ? retryAfterSecs
        : undefined,
    });
  }

  const payload: unknown = await response.json();
  return schema.parse(payload);
}

const listOf = <T>(itemSchema: z.ZodType<T>) =>
  z.object({ data: z.array(itemSchema) });

// ============================================================================
// Auth Endpoints (HttpOnly Cookie + CSRF)
// ============================================================================

export async function fetchMe(): Promise<MeResponse> {
  const me = await apiRequest("/api/auth/me", MeSchema);
  if (me.csrf_token) {
    setCsrfToken(me.csrf_token);
  }
  return me;
}

export async function loginWithPassword(
  email: string,
  password: string,
): Promise<LoginResponse> {
  const res = await apiRequest("/api/auth/login", LoginResponseSchema, {
    method: "POST",
    body: { email, password },
  });
  setCsrfToken(res.csrf_token);
  return res;
}

export async function logoutSession(): Promise<void> {
  await apiRequest("/api/auth/logout", z.object({ logged_out: z.boolean() }), {
    method: "POST",
  });
  setCsrfToken(null);
}

export async function fetchSetupStatus(): Promise<SetupStatusResponse> {
  return apiRequest("/api/auth/setup-status", SetupStatusSchema);
}

export interface FirstRunSetupPayload {
  email: string;
  password: string;
  display_name: string;
  organization_name?: string;
  gateway_display_name?: string;
}

export async function completeFirstRunSetup(
  payload: FirstRunSetupPayload,
): Promise<LoginResponse> {
  const res = await apiRequest("/api/auth/setup", LoginResponseSchema, {
    method: "POST",
    body: payload,
  });
  setCsrfToken(res.csrf_token);
  return res;
}

// ============================================================================
// Providers
// ============================================================================

export async function listProviders(): Promise<ProviderView[]> {
  const res = await apiRequest("/api/admin/providers", listOf(ProviderSchema));
  return res.data;
}

export interface CreateProviderPayload {
  name: string;
  slug: string;
  provider_type: ProviderType;
  base_url?: string;
  auth_type?: "bearer" | "api_key_header" | "none";
  timeout_ms: number;
  status: "active" | "disabled";
  api_key?: string;
}

export async function createProvider(
  payload: CreateProviderPayload,
): Promise<ProviderView> {
  return apiRequest("/api/admin/providers", ProviderSchema, {
    method: "POST",
    body: payload,
  });
}

export interface UpdateProviderPayload {
  name?: string;
  base_url?: string;
  timeout_ms?: number;
  status?: "active" | "disabled";
  api_key?: string;
}

export async function updateProvider(
  id: string,
  payload: UpdateProviderPayload,
): Promise<ProviderView> {
  return apiRequest(`/api/admin/providers/${encodeURIComponent(id)}`, ProviderSchema, {
    method: "PATCH",
    body: payload,
  });
}

export async function deleteProvider(
  id: string,
  disableOnly = false,
): Promise<{ id: string; outcome: string }> {
  const qs = disableOnly ? "?disable_only=true" : "";
  return apiRequest(
    `/api/admin/providers/${encodeURIComponent(id)}${qs}`,
    z.object({ id: z.string(), outcome: z.string() }),
    { method: "DELETE" },
  );
}

export async function testProviderConnection(
  id: string,
): Promise<ConnectionTestResponse> {
  return apiRequest(
    `/api/admin/providers/${encodeURIComponent(id)}/test`,
    ConnectionTestSchema,
    { method: "POST" },
  );
}

export async function discoverProviderModels(
  id: string,
): Promise<ModelDiscoveryResponse> {
  return apiRequest(
    `/api/admin/providers/${encodeURIComponent(id)}/discover-models`,
    ModelDiscoveryResponseSchema,
    { method: "POST" },
  );
}

export async function batchRegisterModels(
  models: RegisterModelPayload[],
  skipExisting = true,
): Promise<BatchRegisterModelsResult> {
  return apiRequest("/api/admin/models/batch", BatchRegisterModelsResultSchema, {
    method: "POST",
    body: { models, skip_existing: skipExisting },
  });
}

// ============================================================================
// Models & Immutable Historical Pricing
// ============================================================================

export async function listModels(): Promise<ModelView[]> {
  const res = await apiRequest("/api/admin/models", listOf(ModelSchema));
  return res.data;
}

export interface RegisterModelPayload {
  provider_id: string;
  model_identifier: string;
  display_name: string;
  context_window?: number;
  status: "enabled" | "disabled";
  capabilities: {
    text_input: CapabilityState;
    text_output: CapabilityState;
    image_input: CapabilityState;
    audio_input: CapabilityState;
    audio_output: CapabilityState;
    streaming: CapabilityState;
    tool_calling: CapabilityState;
    structured_output: CapabilityState;
  };
  pricing?: {
    currency: string;
    input_price_per_million?: string;
    output_price_per_million?: string;
    source?: string;
  };
}

export async function registerModel(
  payload: RegisterModelPayload,
): Promise<ModelView> {
  return apiRequest("/api/admin/models", ModelSchema, {
    method: "POST",
    body: payload,
  });
}

export interface UpdateModelPayload {
  display_name?: string;
  context_window?: number;
  status?: "enabled" | "disabled";
  capabilities?: RegisterModelPayload["capabilities"];
  pricing?: RegisterModelPayload["pricing"];
}

export async function updateModel(
  id: string,
  payload: UpdateModelPayload,
): Promise<ModelView> {
  return apiRequest(`/api/admin/models/${encodeURIComponent(id)}`, ModelSchema, {
    method: "PATCH",
    body: payload,
  });
}

// ============================================================================
// Routing Policies
// ============================================================================

export async function listRoutingPolicies(): Promise<RoutingPolicyView[]> {
  const res = await apiRequest(
    "/api/admin/routing-policies",
    listOf(RoutingPolicySchema),
  );
  return res.data;
}

export interface RoutingPolicyRulePayload {
  priority: number;
  rule_type: string;
  conditions: Record<string, unknown>;
  actions: Record<string, unknown>;
  enabled: boolean;
}

export interface CreateRoutingPolicyPayload {
  project_id?: string;
  name: string;
  strategy: RoutingStrategy;
  fallback_enabled: boolean;
  status: "active" | "disabled";
  rules: RoutingPolicyRulePayload[];
}

export async function createRoutingPolicy(
  payload: CreateRoutingPolicyPayload,
): Promise<RoutingPolicyView> {
  return apiRequest("/api/admin/routing-policies", RoutingPolicySchema, {
    method: "POST",
    body: payload,
  });
}

export interface UpdateRoutingPolicyPayload {
  name?: string;
  strategy?: RoutingStrategy;
  fallback_enabled?: boolean;
  status?: "active" | "disabled";
  rules?: RoutingPolicyRulePayload[];
}

export async function updateRoutingPolicy(
  id: string,
  payload: UpdateRoutingPolicyPayload,
): Promise<RoutingPolicyView> {
  return apiRequest(
    `/api/admin/routing-policies/${encodeURIComponent(id)}`,
    RoutingPolicySchema,
    {
      method: "PATCH",
      body: payload,
    },
  );
}

// ============================================================================
// Virtual API Keys & Projects
// ============================================================================

export async function listProjects(): Promise<ProjectView[]> {
  const res = await apiRequest("/api/admin/projects", listOf(ProjectSchema));
  return res.data;
}

export async function listApiKeys(includeRevoked = true): Promise<ApiKeyView[]> {
  const qs = includeRevoked ? "?include_revoked=true" : "";
  const res = await apiRequest(`/api/admin/api-keys${qs}`, listOf(ApiKeySchema));
  return res.data;
}

export interface CreateApiKeyPayload {
  project_id?: string;
  name: string;
  scopes: string[];
  expires_at?: string;
}

export async function createApiKey(
  payload: CreateApiKeyPayload,
): Promise<CreatedApiKeyResponse> {
  return apiRequest("/api/admin/api-keys", CreatedApiKeySchema, {
    method: "POST",
    body: payload,
  });
}

export async function revokeApiKey(id: string): Promise<ApiKeyView> {
  return apiRequest(
    `/api/admin/api-keys/${encodeURIComponent(id)}`,
    ApiKeySchema,
    { method: "DELETE" },
  );
}

// ============================================================================
// Usage Analytics, Request Logs, Audit Logs, & Monitoring
// ============================================================================

export interface UsageQueryParams {
  provider_id?: string;
  model_id?: string;
  from?: string;
  to?: string;
  limit?: number;
}

function buildUsageQueryString(params: UsageQueryParams, csv = false): string {
  const sp = new URLSearchParams();
  if (params.provider_id) sp.set("provider_id", params.provider_id);
  if (params.model_id) sp.set("model_id", params.model_id);
  if (params.from) sp.set("from", params.from);
  if (params.to) sp.set("to", params.to);
  if (params.limit) sp.set("limit", String(params.limit));
  if (csv) sp.set("format", "csv");
  const str = sp.toString();
  return str ? `?${str}` : "";
}

export async function fetchUsageReport(
  params: UsageQueryParams = {},
): Promise<UsageReport> {
  return apiRequest(
    `/api/admin/usage${buildUsageQueryString(params, false)}`,
    UsageReportSchema,
  );
}

export async function downloadUsageCsv(
  params: UsageQueryParams = {},
): Promise<void> {
  const url = `/api/admin/usage${buildUsageQueryString(params, true)}`;
  const resp = await fetch(url, { credentials: "include" });
  if (!resp.ok) {
    throw new ApiRequestError({
      status: resp.status,
      code: "EXPORT_FAILED",
      message: `Failed to export CSV (status ${resp.status}).`,
    });
  }
  const blob = await resp.blob();
  const objectUrl = URL.createObjectURL(blob);
  const anchor = document.createElement("a");
  anchor.href = objectUrl;
  anchor.download = "neuroute-usage.csv";
  document.body.appendChild(anchor);
  anchor.click();
  anchor.remove();
  URL.revokeObjectURL(objectUrl);
}

export async function listRequestLogs(params: {
  status?: string;
  request_id?: string;
  limit?: number;
} = {}): Promise<RequestLogView[]> {
  const sp = new URLSearchParams();
  if (params.status) sp.set("status", params.status);
  if (params.request_id) sp.set("request_id", params.request_id);
  if (params.limit) sp.set("limit", String(params.limit));
  const qs = sp.toString() ? `?${sp.toString()}` : "";
  const res = await apiRequest(`/api/admin/requests${qs}`, listOf(RequestLogSchema));
  return res.data;
}

export async function listAuditLogs(params: {
  action?: string;
  resource_type?: string;
  limit?: number;
} = {}): Promise<AuditLogView[]> {
  const sp = new URLSearchParams();
  if (params.action) sp.set("action", params.action);
  if (params.resource_type) sp.set("resource_type", params.resource_type);
  if (params.limit) sp.set("limit", String(params.limit));
  const qs = sp.toString() ? `?${sp.toString()}` : "";
  const res = await apiRequest(`/api/admin/audit-logs${qs}`, listOf(AuditLogSchema));
  return res.data;
}

export async function fetchMonitoringSnapshot(): Promise<MonitoringResponse> {
  return apiRequest("/api/admin/monitoring?limit=30", MonitoringSchema);
}

// ============================================================================
// Runtime Settings, Portable Config Bundle, Team/RBAC, & Live Playground (v1.1.0)
// ============================================================================

export async function fetchRuntimeSettings(): Promise<RuntimeSettingsView> {
  return apiRequest("/api/admin/settings", RuntimeSettingsSchema);
}

export interface UpdateRuntimeSettingsPayload {
  gateway_display_name?: string;
  public_base_url?: string | null;
  default_routing_policy_id?: string | null;
  default_api_key_rpm?: number;
  login_rate_limit_rpm?: number;
  retry_max_attempts?: number;
  retry_initial_backoff_ms?: number;
  retry_max_backoff_ms?: number;
  cb_failure_threshold?: number;
  cb_open_duration_secs?: number;
  cb_half_open_max_probes?: number;
  provider_max_concurrency?: number | null;
}

export async function updateRuntimeSettings(
  payload: UpdateRuntimeSettingsPayload,
): Promise<RuntimeSettingsView> {
  return apiRequest("/api/admin/settings", RuntimeSettingsSchema, {
    method: "PATCH",
    body: payload,
  });
}

export async function exportConfigBundle(): Promise<Record<string, unknown>> {
  return apiRequest(
    "/api/admin/config/export",
    z.record(z.string(), z.unknown()),
  );
}

export async function importConfigBundle(
  bundle: unknown,
  dryRun: boolean,
): Promise<ImportConfigReport> {
  return apiRequest("/api/admin/config/import", ImportConfigReportSchema, {
    method: "POST",
    body: { dry_run: dryRun, bundle },
  });
}

export async function listOrganizations(): Promise<OrganizationView[]> {
  const res = await apiRequest(
    "/api/admin/organizations",
    listOf(OrganizationSchema),
  );
  return res.data;
}

export async function createOrganization(payload: {
  name: string;
  slug: string;
}): Promise<OrganizationView> {
  return apiRequest("/api/admin/organizations", OrganizationSchema, {
    method: "POST",
    body: payload,
  });
}

export async function createProject(payload: {
  organization_id: string;
  name: string;
  slug: string;
}): Promise<ProjectView> {
  return apiRequest("/api/admin/projects", ProjectSchema, {
    method: "POST",
    body: payload,
  });
}

export async function listUsers(): Promise<UserView[]> {
  const res = await apiRequest("/api/admin/users", listOf(UserSchema));
  return res.data;
}

export async function createUser(payload: {
  email: string;
  password: string;
  display_name: string;
  is_system_admin?: boolean;
  organization_id?: string;
  role?: Role;
}): Promise<UserView> {
  return apiRequest("/api/admin/users", UserSchema, {
    method: "POST",
    body: payload,
  });
}

export async function upsertOrganizationMember(
  organizationId: string,
  payload: { user_id: string; role: Role },
): Promise<OrganizationMemberView> {
  return apiRequest(
    `/api/admin/organizations/${encodeURIComponent(organizationId)}/members`,
    OrganizationMemberSchema,
    {
      method: "POST",
      body: payload,
    },
  );
}

export interface PlaygroundChatRequest {
  model: string;
  messages: Array<{ role: "system" | "user" | "assistant"; content: string }>;
  temperature?: number;
  max_tokens?: number;
  stream: boolean;
  routing_policy?: string;
  allow_fallback?: boolean;
}

export interface PlaygroundResponseMeta {
  requestId: string | null;
  providerSlug: string | null;
  actualModel: string | null;
  modelSubstituted: boolean;
  latencyMs: number;
  usage?: {
    prompt_tokens: number;
    completion_tokens: number;
    total_tokens: number;
  };
}

export async function executePlaygroundChat(
  payload: PlaygroundChatRequest,
  options: {
    signal?: AbortSignal;
    onDelta?: (deltaText: string) => void;
    onHeaders?: (meta: Omit<PlaygroundResponseMeta, "latencyMs" | "usage">) => void;
  } = {},
): Promise<{ content: string; meta: PlaygroundResponseMeta }> {
  const started = performance.now();
  const headers: Record<string, string> = {
    "Content-Type": "application/json",
    Accept: payload.stream ? "text/event-stream" : "application/json",
  };
  if (inMemoryCsrfToken) {
    headers["X-CSRF-Token"] = inMemoryCsrfToken;
  }

  const response = await fetch("/api/admin/playground/chat", {
    method: "POST",
    credentials: "include",
    headers,
    body: JSON.stringify(payload),
    signal: options.signal,
  });

  const baseMeta = {
    requestId: response.headers.get("x-request-id"),
    providerSlug: response.headers.get("x-neuroute-provider"),
    actualModel: response.headers.get("x-neuroute-model"),
    modelSubstituted:
      response.headers.get("x-neuroute-model-substituted") === "true",
  };

  if (!response.ok) {
    let code = "HTTP_ERROR";
    let message = `Playground request failed (HTTP ${response.status}).`;
    try {
      const json: unknown = await response.json();
      const parsed = ErrorEnvelopeSchema.safeParse(json);
      if (parsed.success) {
        code = parsed.data.error.code;
        message = parsed.data.error.message;
      }
    } catch {
      // ignore non-json
    }
    throw new ApiRequestError({
      status: response.status,
      code,
      message,
      requestId: baseMeta.requestId ?? undefined,
    });
  }

  options.onHeaders?.(baseMeta);

  if (!payload.stream) {
    const json = (await response.json()) as {
      choices?: Array<{ message?: { content?: string | null } }>;
      usage?: {
        prompt_tokens: number;
        completion_tokens: number;
        total_tokens: number;
      };
    };
    const content = json.choices?.[0]?.message?.content ?? "";
    return {
      content,
      meta: {
        ...baseMeta,
        latencyMs: Math.round(performance.now() - started),
        usage: json.usage,
      },
    };
  }

  const reader = response.body?.getReader();
  if (!reader) {
    throw new Error("Streaming response body is unavailable in this browser.");
  }

  const decoder = new TextDecoder();
  let buffer = "";
  let accumulated = "";
  let usage: PlaygroundResponseMeta["usage"];

  while (true) {
    const { done, value } = await reader.read();
    if (done) break;
    buffer += decoder.decode(value, { stream: true });

    const lines = buffer.split(/\r?\n/);
    buffer = lines.pop() ?? "";

    for (const rawLine of lines) {
      const line = rawLine.trim();
      if (!line.startsWith("data:")) continue;
      const dataStr = line.slice(5).trim();
      if (!dataStr || dataStr === "[DONE]") continue;
      try {
        const parsed = JSON.parse(dataStr) as {
          choices?: Array<{ delta?: { content?: string | null } }>;
          usage?: {
            prompt_tokens: number;
            completion_tokens: number;
            total_tokens: number;
          };
          error?: { code?: string; message?: string };
        };
        if (parsed.error?.message) {
          throw new ApiRequestError({
            status: 502,
            code: parsed.error.code ?? "UPSTREAM_ERROR",
            message: parsed.error.message,
            requestId: baseMeta.requestId ?? undefined,
          });
        }
        const delta = parsed.choices?.[0]?.delta?.content;
        if (delta) {
          accumulated += delta;
          options.onDelta?.(delta);
        }
        if (parsed.usage) {
          usage = parsed.usage;
        }
      } catch (err) {
        if (err instanceof ApiRequestError) throw err;
      }
    }
  }

  return {
    content: accumulated,
    meta: {
      ...baseMeta,
      latencyMs: Math.round(performance.now() - started),
      usage,
    },
  };
}
