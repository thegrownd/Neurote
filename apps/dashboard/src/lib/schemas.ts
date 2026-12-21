import { z } from "zod";

export const CapabilityStateSchema = z.enum([
  "supported",
  "unsupported",
  "unknown",
]);
export type CapabilityState = z.infer<typeof CapabilityStateSchema>;

export const RoleSchema = z.enum([
  "system_admin",
  "org_admin",
  "developer",
  "viewer",
  "anonymous_api_client",
]);
export type Role = z.infer<typeof RoleSchema>;

export const ProviderTypeSchema = z.enum([
  "openai",
  "anthropic",
  "gemini",
  "openai_compatible",
]);
export type ProviderType = z.infer<typeof ProviderTypeSchema>;

export const RoutingStrategySchema = z.enum([
  "direct",
  "priority",
  "lowest_cost",
  "lowest_latency",
  "weighted",
  "round_robin",
  "availability_first",
  "capability_match",
]);
export type RoutingStrategy = z.infer<typeof RoutingStrategySchema>;

export const CostStatusSchema = z.enum([
  "provider_reported",
  "calculated_from_provider_usage",
  "estimated",
  "unavailable",
]);
export type CostStatus = z.infer<typeof CostStatusSchema>;

export const UsageStatusSchema = z.enum(["complete", "partial", "missing"]);
export type UsageStatus = z.infer<typeof UsageStatusSchema>;

export const MeSchema = z.object({
  scheme: z.string(),
  role: RoleSchema,
  actor_user_id: z.string().nullable(),
  actor_email: z.string().nullable(),
  organization_id: z.string().nullable(),
  csrf_token: z.string().nullable().optional(),
  permissions: z.array(z.string()),
});
export type MeResponse = z.infer<typeof MeSchema>;

// Note: Intentionally omits `session_token` from parsed output — browser dashboard uses HttpOnly cookie only.
export const LoginResponseSchema = z.object({
  session_id: z.string(),
  csrf_token: z.string(),
  expires_at: z.string(),
  role: RoleSchema,
  active_organization_id: z.string().nullable(),
  user: z.object({
    id: z.string(),
    email: z.string(),
    display_name: z.string(),
    status: z.string(),
    is_system_admin: z.boolean(),
  }),
});
export type LoginResponse = z.infer<typeof LoginResponseSchema>;

export const SetupStatusSchema = z.object({
  setup_required: z.boolean(),
});
export type SetupStatusResponse = z.infer<typeof SetupStatusSchema>;

export const FirstRunSetupFormSchema = z.object({
  email: z.string().trim().email("Masukkan alamat email admin yang valid."),
  password: z.string().min(8, "Password minimal 8 karakter."),
  display_name: z.string().trim().min(1, "Nama tampilan wajib diisi.").max(150),
  organization_name: z.string().trim().max(150).optional(),
  gateway_display_name: z.string().trim().max(120).optional(),
});

export const ProviderSchema = z.object({
  id: z.string(),
  name: z.string(),
  slug: z.string(),
  provider_type: ProviderTypeSchema,
  base_url: z.string(),
  auth_type: z.string(),
  timeout_ms: z.number(),
  status: z.enum(["active", "disabled"]),
  has_credential: z.boolean(),
  credential_key_version: z.string().nullable(),
  credential_rotated_at: z.string().nullable(),
  created_at: z.string(),
  updated_at: z.string(),
});
export type ProviderView = z.infer<typeof ProviderSchema>;

export const ConnectionTestSchema = z.object({
  request_id: z.string(),
  provider_id: z.string(),
  success: z.boolean(),
  status: z.string(),
  latency_ms: z.number(),
  error_code: z.string().nullable(),
  message: z.string(),
  checked_at: z.string(),
});
export type ConnectionTestResponse = z.infer<typeof ConnectionTestSchema>;

export const DiscoveredModelSchema = z.object({
  model_identifier: z.string(),
  display_name: z.string(),
  context_window: z.number().nullable().optional(),
  owned_by: z.string().nullable().optional(),
  already_registered: z.boolean(),
});
export type DiscoveredModelView = z.infer<typeof DiscoveredModelSchema>;

export const ModelDiscoveryResponseSchema = z.object({
  provider_id: z.string(),
  provider_type: ProviderTypeSchema,
  discovered_at: z.string(),
  models: z.array(DiscoveredModelSchema),
});
export type ModelDiscoveryResponse = z.infer<typeof ModelDiscoveryResponseSchema>;

export const BatchRegisterModelsResultSchema = z.object({
  created: z.array(z.unknown()),
  skipped: z.array(
    z.object({
      provider_id: z.string(),
      model_identifier: z.string(),
      reason: z.string(),
    }),
  ),
  failed: z.array(
    z.object({
      provider_id: z.string(),
      model_identifier: z.string(),
      error: z.string(),
    }),
  ),
});
export type BatchRegisterModelsResult = z.infer<
  typeof BatchRegisterModelsResultSchema
>;

export const ModelCapabilitiesSchema = z.object({
  text_input: CapabilityStateSchema,
  text_output: CapabilityStateSchema,
  image_input: CapabilityStateSchema,
  audio_input: CapabilityStateSchema,
  audio_output: CapabilityStateSchema,
  streaming: CapabilityStateSchema,
  tool_calling: CapabilityStateSchema,
  structured_output: CapabilityStateSchema,
});
export type ModelCapabilities = z.infer<typeof ModelCapabilitiesSchema>;

export const ActivePricingSchema = z.object({
  currency: z.string(),
  input_price_per_million: z.string().nullable(),
  output_price_per_million: z.string().nullable(),
  effective_from: z.string(),
  source: z.string().nullable(),
});
export type ActivePricing = z.infer<typeof ActivePricingSchema>;

export const ModelSchema = z.object({
  id: z.string(),
  provider_id: z.string(),
  provider_slug: z.string(),
  provider_type: ProviderTypeSchema,
  model_identifier: z.string(),
  display_name: z.string(),
  context_window: z.number().nullable(),
  capabilities: ModelCapabilitiesSchema,
  status: z.enum(["enabled", "disabled"]),
  active_pricing: ActivePricingSchema.nullable().optional(),
  created_at: z.string(),
  updated_at: z.string(),
});
export type ModelView = z.infer<typeof ModelSchema>;

export const RoutingPolicyRuleSchema = z.object({
  id: z.string(),
  policy_id: z.string(),
  priority: z.number(),
  rule_type: z.string(),
  conditions: z.record(z.string(), z.unknown()),
  actions: z.record(z.string(), z.unknown()),
  enabled: z.boolean(),
});

export const RoutingPolicySchema = z.object({
  id: z.string(),
  organization_id: z.string(),
  project_id: z.string(),
  name: z.string(),
  strategy: RoutingStrategySchema,
  fallback_enabled: z.boolean(),
  status: z.enum(["active", "disabled"]),
  version: z.number(),
  rules: z.array(RoutingPolicyRuleSchema),
  created_at: z.string(),
  updated_at: z.string(),
});
export type RoutingPolicyView = z.infer<typeof RoutingPolicySchema>;

export const ApiKeySchema = z.object({
  id: z.string(),
  project_id: z.string(),
  organization_id: z.string(),
  name: z.string(),
  key_prefix: z.string(),
  scopes: z.array(z.string()),
  expires_at: z.string().nullable(),
  revoked_at: z.string().nullable(),
  last_used_at: z.string().nullable(),
  created_at: z.string(),
  active: z.boolean(),
});
export type ApiKeyView = z.infer<typeof ApiKeySchema>;

export const CreatedApiKeySchema = ApiKeySchema.extend({
  key: z.string(),
});
export type CreatedApiKeyResponse = z.infer<typeof CreatedApiKeySchema>;

export const ProjectSchema = z.object({
  id: z.string(),
  organization_id: z.string(),
  name: z.string(),
  slug: z.string(),
  status: z.string(),
  created_at: z.string(),
  updated_at: z.string(),
});
export type ProjectView = z.infer<typeof ProjectSchema>;

export const OrganizationSchema = z.object({
  id: z.string(),
  name: z.string(),
  slug: z.string(),
  status: z.string(),
  created_at: z.string(),
  updated_at: z.string(),
});
export type OrganizationView = z.infer<typeof OrganizationSchema>;

export const UserSchema = z.object({
  id: z.string(),
  email: z.string(),
  display_name: z.string(),
  status: z.string(),
  is_system_admin: z.boolean(),
  created_at: z.string(),
  updated_at: z.string(),
});
export type UserView = z.infer<typeof UserSchema>;

export const OrganizationMemberSchema = z.object({
  id: z.string(),
  organization_id: z.string(),
  user_id: z.string(),
  role: RoleSchema,
  created_at: z.string(),
});
export type OrganizationMemberView = z.infer<typeof OrganizationMemberSchema>;

export const RuntimeSettingsSchema = z.object({
  gateway_display_name: z.string(),
  public_base_url: z.string().nullable(),
  default_routing_policy_id: z.string().nullable(),
  default_api_key_rpm: z.number(),
  login_rate_limit_rpm: z.number(),
  retry_max_attempts: z.number(),
  retry_initial_backoff_ms: z.number(),
  retry_max_backoff_ms: z.number(),
  cb_failure_threshold: z.number(),
  cb_open_duration_secs: z.number(),
  cb_half_open_max_probes: z.number(),
  provider_max_concurrency: z.number().nullable(),
  updated_by_user_id: z.string().nullable(),
  updated_at: z.string(),
});
export type RuntimeSettingsView = z.infer<typeof RuntimeSettingsSchema>;

export const ImportConfigReportSchema = z.object({
  dry_run: z.boolean(),
  providers_created: z.number(),
  providers_skipped: z.number(),
  models_created: z.number(),
  models_skipped: z.number(),
  policies_created: z.number(),
  policies_skipped: z.number(),
  settings_updated: z.boolean(),
  warnings: z.array(z.string()),
});
export type ImportConfigReport = z.infer<typeof ImportConfigReportSchema>;

export const UsageRecordSchema = z.object({
  id: z.string(),
  request_record_id: z.string(),
  request_id: z.string(),
  organization_id: z.string(),
  project_id: z.string(),
  api_key_id: z.string().nullable(),
  provider_id: z.string(),
  provider_slug: z.string(),
  model_id: z.string(),
  model_identifier: z.string(),
  input_tokens: z.number().nullable(),
  output_tokens: z.number().nullable(),
  total_tokens: z.number().nullable(),
  cost_amount: z.string().nullable(),
  currency: z.string().nullable(),
  cost_status: CostStatusSchema,
  usage_status: UsageStatusSchema,
  recorded_at: z.string(),
});
export type UsageRecordView = z.infer<typeof UsageRecordSchema>;

export const UsageReportSchema = z.object({
  summary: z.object({
    total_records: z.number(),
    total_input_tokens: z.number(),
    total_output_tokens: z.number(),
    total_tokens: z.number(),
    complete_usage_records: z.number(),
    partial_usage_records: z.number(),
    missing_usage_records: z.number(),
    calculated_cost_records: z.number(),
    provider_reported_cost_records: z.number(),
    estimated_cost_records: z.number(),
    unavailable_cost_records: z.number(),
    total_cost_by_currency: z.array(
      z.object({ currency: z.string(), amount: z.string() }),
    ),
  }),
  data: z.array(UsageRecordSchema),
});
export type UsageReport = z.infer<typeof UsageReportSchema>;

export const RequestLogSchema = z.object({
  id: z.string(),
  request_id: z.string(),
  organization_id: z.string(),
  project_id: z.string(),
  api_key_id: z.string().nullable(),
  requested_model: z.string().nullable(),
  provider_id: z.string().nullable(),
  provider_slug: z.string().nullable(),
  selected_model_id: z.string().nullable(),
  model_identifier: z.string().nullable(),
  status: z.string(),
  error_code: z.string().nullable(),
  duration_ms: z.number().nullable(),
  input_tokens: z.number().nullable(),
  output_tokens: z.number().nullable(),
  total_tokens: z.number().nullable(),
  cost_amount: z.string().nullable(),
  currency: z.string().nullable(),
  cost_status: CostStatusSchema.nullable(),
  usage_status: UsageStatusSchema.nullable(),
  started_at: z.string(),
  completed_at: z.string().nullable(),
});
export type RequestLogView = z.infer<typeof RequestLogSchema>;

export const AuditLogSchema = z.object({
  id: z.string(),
  actor_user_id: z.string().nullable(),
  organization_id: z.string().nullable(),
  action: z.string(),
  resource_type: z.string(),
  resource_id: z.string().nullable(),
  metadata: z.record(z.string(), z.unknown()),
  ip_address: z.string().nullable(),
  created_at: z.string(),
});
export type AuditLogView = z.infer<typeof AuditLogSchema>;

export const MonitoringSchema = z.object({
  service_version: z.string(),
  ready: z.boolean(),
  database: z.object({
    status: z.string(),
    latency_ms: z.number().nullable().optional(),
    error: z.string().nullable().optional(),
  }),
  provider_health: z.array(
    z.object({
      provider_id: z.string(),
      name: z.string(),
      slug: z.string(),
      provider_type: z.string(),
      provider_status: z.string(),
      health_status: z.string(),
      latency_ms: z.number().nullable(),
      error_code: z.string().nullable(),
      checked_at: z.string().nullable(),
    }),
  ),
  recent_routing_decisions: z.array(
    z.object({
      id: z.string(),
      request_id: z.string(),
      project_id: z.string().nullable(),
      policy_name: z.string().nullable(),
      strategy: z.string(),
      requested_model: z.string(),
      selected_provider_slug: z.string().nullable(),
      selected_model_identifier: z.string().nullable(),
      model_substituted: z.boolean(),
      outcome: z.string(),
      error_code: z.string().nullable(),
      decided_at: z.string(),
    }),
  ),
  recent_failovers: z.array(
    z.object({
      id: z.string(),
      request_id: z.string(),
      attempt_number: z.number(),
      from_provider_slug: z.string().nullable(),
      to_provider_slug: z.string().nullable(),
      failure_class: z.string(),
      action: z.string(),
      reason: z.string(),
      backoff_ms: z.number().nullable(),
      occurred_at: z.string(),
    }),
  ),
});
export type MonitoringResponse = z.infer<typeof MonitoringSchema>;

// ============================================================================
// Form Validation Schemas (Zod)
// ============================================================================

export const LoginFormSchema = z.object({
  email: z.string().trim().email("Enter a valid email address."),
  password: z.string().min(1, "Password is required."),
});

export const CreateProviderFormSchema = z.object({
  name: z.string().trim().min(1, "Name is required.").max(100),
  slug: z
    .string()
    .trim()
    .min(1, "Slug is required.")
    .max(100)
    .regex(
      /^[a-z0-9_-]+$/,
      "Slug may only contain lowercase letters, digits, '-' or '_'.",
    ),
  provider_type: ProviderTypeSchema,
  auth_type: z.enum(["bearer", "api_key_header", "none"]).optional(),
  base_url: z
    .string()
    .trim()
    .optional()
    .refine(
      (val) => !val || /^https?:\/\/.+/.test(val),
      "Base URL must start with https:// (or http:// in dev if allowed).",
    ),
  timeout_ms: z.coerce
    .number()
    .int()
    .min(100, "Timeout must be at least 100 ms.")
    .max(600_000, "Timeout must not exceed 600,000 ms."),
  status: z.enum(["active", "disabled"]),
  api_key: z.string().optional(),
});

const decimalStringOptional = z
  .string()
  .trim()
  .optional()
  .refine(
    (v) => !v || /^\d+(\.\d{1,8})?$/.test(v),
    "Must be a non-negative decimal (up to 8 decimal places).",
  );

export const RegisterModelFormSchema = z.object({
  provider_id: z.string().uuid("Select a valid provider."),
  model_identifier: z.string().trim().min(1, "Model identifier is required.").max(200),
  display_name: z.string().trim().min(1, "Display name is required.").max(200),
  context_window: z
    .string()
    .trim()
    .optional()
    .refine((v) => !v || (/^\d+$/.test(v) && Number(v) > 0), "Must be a positive integer."),
  status: z.enum(["enabled", "disabled"]),
  streaming: CapabilityStateSchema,
  tool_calling: CapabilityStateSchema,
  structured_output: CapabilityStateSchema,
  image_input: CapabilityStateSchema,
  currency: z
    .string()
    .trim()
    .toUpperCase()
    .regex(/^[A-Z]{3}$/, "Currency must be a 3-letter ISO-4217 code (e.g. USD)."),
  input_price_per_million: decimalStringOptional,
  output_price_per_million: decimalStringOptional,
  pricing_source: z.string().trim().max(120).optional(),
});

export const RoutingPolicyFormSchema = z.object({
  project_id: z.string().uuid().optional().or(z.literal("")),
  name: z.string().trim().min(1, "Policy name is required.").max(150),
  strategy: RoutingStrategySchema,
  fallback_enabled: z.boolean(),
  status: z.enum(["active", "disabled"]),
  rules_json: z
    .string()
    .trim()
    .refine((raw) => {
      if (!raw) return true;
      try {
        const parsed: unknown = JSON.parse(raw);
        return Array.isArray(parsed);
      } catch {
        return false;
      }
    }, "Rules must be a valid JSON array."),
});

export const CreateApiKeyFormSchema = z.object({
  project_id: z.string().uuid().optional().or(z.literal("")),
  name: z.string().trim().min(1, "Key name is required.").max(150),
  scope_chat: z.boolean(),
  scope_models: z.boolean(),
  allowed_models_csv: z.string().trim().optional(),
  rpm_limit: z
    .string()
    .trim()
    .optional()
    .refine(
      (v) => !v || (/^\d+$/.test(v) && Number(v) >= 1),
      "RPM limit must be a positive integer.",
    ),
  expires_at_local: z.string().trim().optional(),
});
