import type { CapabilityState, ProviderType, RoutingStrategy } from "./schemas";

export interface ProviderPreset {
  id: string;
  label: string;
  badge: string;
  description: string;
  name: string;
  slug: string;
  provider_type: ProviderType;
  base_url: string;
  auth_type: "bearer" | "api_key_header" | "none";
  timeout_ms: number;
  requires_api_key: boolean;
  api_key_placeholder: string;
  docs_hint: string;
}

export const PROVIDER_PRESETS: ProviderPreset[] = [
  {
    id: "openai",
    label: "OpenAI",
    badge: "Official",
    description: "GPT-4o, GPT-4.1, o3-mini & OpenAI Chat API.",
    name: "OpenAI",
    slug: "openai",
    provider_type: "openai",
    base_url: "https://api.openai.com/v1",
    auth_type: "bearer",
    timeout_ms: 45_000,
    requires_api_key: true,
    api_key_placeholder: "sk-proj-...",
    docs_hint: "Dapatkan key di platform.openai.com/api-keys",
  },
  {
    id: "anthropic",
    label: "Anthropic",
    badge: "Official",
    description: "Claude Sonnet & Haiku via Messages API.",
    name: "Anthropic",
    slug: "anthropic",
    provider_type: "anthropic",
    base_url: "https://api.anthropic.com",
    auth_type: "api_key_header",
    timeout_ms: 60_000,
    requires_api_key: true,
    api_key_placeholder: "sk-ant-...",
    docs_hint: "Dapatkan key di console.anthropic.com",
  },
  {
    id: "gemini",
    label: "Google Gemini",
    badge: "Official",
    description: "Gemini 3.5 Flash & Flash Latest (x-goog-api-key header).",
    name: "Google Gemini",
    slug: "gemini",
    provider_type: "gemini",
    base_url: "https://generativelanguage.googleapis.com",
    auth_type: "api_key_header",
    timeout_ms: 45_000,
    requires_api_key: true,
    api_key_placeholder: "AIzaSy... atau AQ....",
    docs_hint: "Dapatkan key di aistudio.google.com/api-keys (mendukung format AIza... & AQ....)",
  },
  {
    id: "groq",
    label: "Groq Cloud",
    badge: "Ultra Fast",
    description: "Llama 3.3 & Mixtral berlatensi sangat rendah.",
    name: "Groq",
    slug: "groq",
    provider_type: "openai_compatible",
    base_url: "https://api.groq.com/openai/v1",
    auth_type: "bearer",
    timeout_ms: 30_000,
    requires_api_key: true,
    api_key_placeholder: "gsk_...",
    docs_hint: "Dapatkan key di console.groq.com/keys",
  },
  {
    id: "deepseek",
    label: "DeepSeek",
    badge: "Low Cost",
    description: "DeepSeek Chat & Reasoner (OpenAI-compatible).",
    name: "DeepSeek",
    slug: "deepseek",
    provider_type: "openai_compatible",
    base_url: "https://api.deepseek.com/v1",
    auth_type: "bearer",
    timeout_ms: 60_000,
    requires_api_key: true,
    api_key_placeholder: "sk-...",
    docs_hint: "Dapatkan key di platform.deepseek.com",
  },
  {
    id: "mistral",
    label: "Mistral AI",
    badge: "EU Cloud",
    description: "Mistral Large & Small via OpenAI-compatible API.",
    name: "Mistral AI",
    slug: "mistral",
    provider_type: "openai_compatible",
    base_url: "https://api.mistral.ai/v1",
    auth_type: "bearer",
    timeout_ms: 45_000,
    requires_api_key: true,
    api_key_placeholder: "mistral-...",
    docs_hint: "Dapatkan key di console.mistral.ai",
  },
  {
    id: "openrouter",
    label: "OpenRouter",
    badge: "Aggregator",
    description: "Akses ratusan model lewat 1 key OpenRouter.",
    name: "OpenRouter",
    slug: "openrouter",
    provider_type: "openai_compatible",
    base_url: "https://openrouter.ai/api/v1",
    auth_type: "bearer",
    timeout_ms: 60_000,
    requires_api_key: true,
    api_key_placeholder: "sk-or-v1-...",
    docs_hint: "Dapatkan key di openrouter.ai/keys",
  },
  {
    id: "ollama",
    label: "Ollama (Lokal)",
    badge: "Local / Free",
    description: "Jalankan Llama/Qwen lokal tanpa API key (butuh mode dev/private SSRF).",
    name: "Ollama Local",
    slug: "ollama-local",
    provider_type: "openai_compatible",
    base_url: "http://127.0.0.1:11434/v1",
    auth_type: "none",
    timeout_ms: 120_000,
    requires_api_key: false,
    api_key_placeholder: "Tidak diperlukan untuk Ollama lokal",
    docs_hint: "Pastikan Ollama aktif di port 11434",
  },
  {
    id: "custom",
    label: "Custom OpenAI-Compatible",
    badge: "Flexible",
    description: "vLLM, LM Studio, Together, Fireworks, atau gateway internal.",
    name: "Custom Provider",
    slug: "custom-openai",
    provider_type: "openai_compatible",
    base_url: "https://api.example.com/v1",
    auth_type: "bearer",
    timeout_ms: 45_000,
    requires_api_key: true,
    api_key_placeholder: "Tempel API key atau pilih Auth = None",
    docs_hint: "Isi Base URL kompatibel /v1/chat/completions",
  },
];

export interface ModelPreset {
  provider_hint: string;
  provider_type: ProviderType;
  model_identifier: string;
  display_name: string;
  context_window: number;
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
  input_price_per_million?: string;
  output_price_per_million?: string;
  pricing_source: string;
}

const STANDARD_CHAT_CAPS = {
  text_input: "supported" as CapabilityState,
  text_output: "supported" as CapabilityState,
  image_input: "unknown" as CapabilityState,
  audio_input: "unknown" as CapabilityState,
  audio_output: "unknown" as CapabilityState,
  streaming: "supported" as CapabilityState,
  tool_calling: "supported" as CapabilityState,
  structured_output: "supported" as CapabilityState,
};

const MULTIMODAL_CHAT_CAPS = {
  ...STANDARD_CHAT_CAPS,
  image_input: "supported" as CapabilityState,
};

export const MODEL_PRESET_CATALOG: ModelPreset[] = [
  // OpenAI
  {
    provider_hint: "openai",
    provider_type: "openai",
    model_identifier: "gpt-4o-mini",
    display_name: "GPT-4o Mini",
    context_window: 128_000,
    capabilities: MULTIMODAL_CHAT_CAPS,
    input_price_per_million: "0.15",
    output_price_per_million: "0.60",
    pricing_source: "preset-reference",
  },
  {
    provider_hint: "openai",
    provider_type: "openai",
    model_identifier: "gpt-4o",
    display_name: "GPT-4o",
    context_window: 128_000,
    capabilities: MULTIMODAL_CHAT_CAPS,
    input_price_per_million: "2.50",
    output_price_per_million: "10.00",
    pricing_source: "preset-reference",
  },
  {
    provider_hint: "openai",
    provider_type: "openai",
    model_identifier: "gpt-4.1-mini",
    display_name: "GPT-4.1 Mini",
    context_window: 1_047_576,
    capabilities: MULTIMODAL_CHAT_CAPS,
    input_price_per_million: "0.40",
    output_price_per_million: "1.60",
    pricing_source: "preset-reference",
  },
  {
    provider_hint: "openai",
    provider_type: "openai",
    model_identifier: "gpt-4.1",
    display_name: "GPT-4.1",
    context_window: 1_047_576,
    capabilities: MULTIMODAL_CHAT_CAPS,
    input_price_per_million: "2.00",
    output_price_per_million: "8.00",
    pricing_source: "preset-reference",
  },
  // Anthropic
  {
    provider_hint: "anthropic",
    provider_type: "anthropic",
    model_identifier: "claude-sonnet-4-20250514",
    display_name: "Claude Sonnet 4",
    context_window: 200_000,
    capabilities: MULTIMODAL_CHAT_CAPS,
    input_price_per_million: "3.00",
    output_price_per_million: "15.00",
    pricing_source: "preset-reference",
  },
  {
    provider_hint: "anthropic",
    provider_type: "anthropic",
    model_identifier: "claude-3-5-haiku-20241022",
    display_name: "Claude 3.5 Haiku",
    context_window: 200_000,
    capabilities: STANDARD_CHAT_CAPS,
    input_price_per_million: "0.80",
    output_price_per_million: "4.00",
    pricing_source: "preset-reference",
  },
  // Google Gemini (evergreen & current active models first; legacy 2.5 kept last for lookup)
  {
    provider_hint: "gemini",
    provider_type: "gemini",
    model_identifier: "gemini-3.5-flash-lite",
    display_name: "Gemini 3.5 Flash-Lite",
    context_window: 1_048_576,
    capabilities: MULTIMODAL_CHAT_CAPS,
    input_price_per_million: "0.10",
    output_price_per_million: "0.40",
    pricing_source: "preset-reference",
  },
  {
    provider_hint: "gemini",
    provider_type: "gemini",
    model_identifier: "gemini-flash-latest",
    display_name: "Gemini Flash Latest",
    context_window: 1_048_576,
    capabilities: MULTIMODAL_CHAT_CAPS,
    input_price_per_million: "0.15",
    output_price_per_million: "0.60",
    pricing_source: "preset-reference",
  },
  {
    provider_hint: "gemini",
    provider_type: "gemini",
    model_identifier: "gemini-3.5-flash",
    display_name: "Gemini 3.5 Flash",
    context_window: 1_048_576,
    capabilities: MULTIMODAL_CHAT_CAPS,
    input_price_per_million: "0.15",
    output_price_per_million: "0.60",
    pricing_source: "preset-reference",
  },
  {
    provider_hint: "gemini",
    provider_type: "gemini",
    model_identifier: "gemini-flash-lite-latest",
    display_name: "Gemini Flash-Lite Latest",
    context_window: 1_048_576,
    capabilities: MULTIMODAL_CHAT_CAPS,
    input_price_per_million: "0.10",
    output_price_per_million: "0.40",
    pricing_source: "preset-reference",
  },
  {
    provider_hint: "gemini",
    provider_type: "gemini",
    model_identifier: "gemini-pro-latest",
    display_name: "Gemini Pro Latest",
    context_window: 1_048_576,
    capabilities: MULTIMODAL_CHAT_CAPS,
    input_price_per_million: "1.25",
    output_price_per_million: "10.00",
    pricing_source: "preset-reference",
  },
  {
    provider_hint: "gemini",
    provider_type: "gemini",
    model_identifier: "gemini-2.5-flash",
    display_name: "Gemini 2.5 Flash (Legacy)",
    context_window: 1_048_576,
    capabilities: MULTIMODAL_CHAT_CAPS,
    input_price_per_million: "0.15",
    output_price_per_million: "0.60",
    pricing_source: "preset-reference",
  },
  {
    provider_hint: "gemini",
    provider_type: "gemini",
    model_identifier: "gemini-2.5-pro",
    display_name: "Gemini 2.5 Pro (Legacy)",
    context_window: 1_048_576,
    capabilities: MULTIMODAL_CHAT_CAPS,
    input_price_per_million: "1.25",
    output_price_per_million: "10.00",
    pricing_source: "preset-reference",
  },
  // Groq / DeepSeek / Mistral / Ollama
  {
    provider_hint: "groq",
    provider_type: "openai_compatible",
    model_identifier: "llama-3.3-70b-versatile",
    display_name: "Llama 3.3 70B Versatile",
    context_window: 131_072,
    capabilities: STANDARD_CHAT_CAPS,
    input_price_per_million: "0.59",
    output_price_per_million: "0.79",
    pricing_source: "preset-reference",
  },
  {
    provider_hint: "deepseek",
    provider_type: "openai_compatible",
    model_identifier: "deepseek-chat",
    display_name: "DeepSeek Chat",
    context_window: 64_000,
    capabilities: STANDARD_CHAT_CAPS,
    input_price_per_million: "0.27",
    output_price_per_million: "1.10",
    pricing_source: "preset-reference",
  },
  {
    provider_hint: "deepseek",
    provider_type: "openai_compatible",
    model_identifier: "deepseek-reasoner",
    display_name: "DeepSeek Reasoner",
    context_window: 64_000,
    capabilities: {
      ...STANDARD_CHAT_CAPS,
      tool_calling: "unknown",
    },
    input_price_per_million: "0.55",
    output_price_per_million: "2.19",
    pricing_source: "preset-reference",
  },
  {
    provider_hint: "mistral",
    provider_type: "openai_compatible",
    model_identifier: "mistral-small-latest",
    display_name: "Mistral Small Latest",
    context_window: 32_768,
    capabilities: STANDARD_CHAT_CAPS,
    input_price_per_million: "0.10",
    output_price_per_million: "0.30",
    pricing_source: "preset-reference",
  },
  {
    provider_hint: "ollama",
    provider_type: "openai_compatible",
    model_identifier: "llama3.2",
    display_name: "Llama 3.2 (Local)",
    context_window: 128_000,
    capabilities: STANDARD_CHAT_CAPS,
    input_price_per_million: "0",
    output_price_per_million: "0",
    pricing_source: "local-free",
  },
];

export function lookupModelPreset(modelIdentifier: string): ModelPreset | undefined {
  const normalized = modelIdentifier.trim().toLowerCase();
  return MODEL_PRESET_CATALOG.find(
    (preset) => preset.model_identifier.toLowerCase() === normalized,
  );
}

export function defaultUnknownCapabilities() {
  return {
    text_input: "unknown" as CapabilityState,
    text_output: "unknown" as CapabilityState,
    image_input: "unknown" as CapabilityState,
    audio_input: "unknown" as CapabilityState,
    audio_output: "unknown" as CapabilityState,
    streaming: "unknown" as CapabilityState,
    tool_calling: "unknown" as CapabilityState,
    structured_output: "unknown" as CapabilityState,
  };
}

export interface RoutingPolicyTemplate {
  id: string;
  label: string;
  description: string;
  default_name: string;
  strategy: RoutingStrategy;
  fallback_enabled: boolean;
}

export const ROUTING_POLICY_TEMPLATES: RoutingPolicyTemplate[] = [
  {
    id: "lowest-cost",
    label: "Hemat Biaya",
    description: "Otomatis memilih model & provider termurah berdasarkan pricing aktif.",
    default_name: "hemat-biaya-utama",
    strategy: "lowest_cost",
    fallback_enabled: true,
  },
  {
    id: "lowest-latency",
    label: "Respon Tercepat",
    description: "Mengutamakan provider dengan latensi rata-rata (EWMA) terendah.",
    default_name: "respon-tercepat",
    strategy: "lowest_latency",
    fallback_enabled: true,
  },
  {
    id: "priority-failover",
    label: "Utama + Cadangan",
    description: "Kirim ke provider utama terlebih dahulu, pindah ke cadangan bila gangguan.",
    default_name: "utama-dan-cadangan",
    strategy: "priority",
    fallback_enabled: true,
  },
  {
    id: "weighted-split",
    label: "Bagi Beban (Weighted)",
    description: "Distribusikan traffic sesuai bobot persentase (mis. 70% / 30%).",
    default_name: "bagi-beban-traffic",
    strategy: "weighted",
    fallback_enabled: true,
  },
  {
    id: "availability-first",
    label: "Prioritas Stabilitas",
    description: "Pilih provider paling sehat dengan circuit breaker tertutup & beban ringan.",
    default_name: "stabilitas-tinggi",
    strategy: "availability_first",
    fallback_enabled: true,
  },
];

export interface IntegrationSnippetParams {
  baseUrl: string;
  apiKey: string;
  model: string;
  policyName?: string;
}

export interface IntegrationSnippetsResult {
  v1BaseUrl: string;
  env: string;
  javascript: string;
  python: string;
  curl: string;
}

export function buildIntegrationSnippets(
  params: IntegrationSnippetParams,
): IntegrationSnippetsResult {
  const cleanedBase = (params.baseUrl || "http://127.0.0.1:8080").replace(/\/+$/, "");
  const v1BaseUrl = cleanedBase.endsWith("/v1") ? cleanedBase : `${cleanedBase}/v1`;
  const apiKey = params.apiKey || "nrk_YOUR_VIRTUAL_API_KEY";
  const model = params.model || "gpt-4o-mini";
  const policyHeaderJs = params.policyName
    ? `\n  defaultHeaders: { "X-Neuroute-Policy": "${params.policyName}" },`
    : "";
  const policyHeaderPy = params.policyName
    ? `,\n    default_headers={"X-Neuroute-Policy": "${params.policyName}"}`
    : "";
  const policyHeaderCurl = params.policyName
    ? ` \\\n  -H "X-Neuroute-Policy: ${params.policyName}"`
    : "";

  return {
    v1BaseUrl,
    env: `# Tempel di file .env aplikasi Anda (kompatibel penuh OpenAI SDK)\nOPENAI_BASE_URL=${v1BaseUrl}\nOPENAI_API_KEY=${apiKey}\nOPENAI_MODEL=${model}`,
    javascript: `import OpenAI from "openai";\n\nconst client = new OpenAI({\n  baseURL: "${v1BaseUrl}",\n  apiKey: "${apiKey}",${policyHeaderJs}\n});\n\nconst res = await client.chat.completions.create({\n  model: "${model}",\n  messages: [{ role: "user", content: "Halo dari aplikasi saya via NEUROUTE!" }],\n});\n\nconsole.log(res.choices[0].message.content);`,
    python: `from openai import OpenAI\n\nclient = OpenAI(\n    base_url="${v1BaseUrl}",\n    api_key="${apiKey}"${policyHeaderPy}\n)\n\nresp = client.chat.completions.create(\n    model="${model}",\n    messages=[{"role": "user", "content": "Halo dari Python via NEUROUTE!"}],\n)\n\nprint(resp.choices[0].message.content)`,
    curl: `curl -X POST "${v1BaseUrl}/chat/completions" \\\n  -H "Authorization: Bearer ${apiKey}" \\\n  -H "Content-Type: application/json"${policyHeaderCurl} \\\n  -d '{\n    "model": "${model}",\n    "messages": [{"role": "user", "content": "Halo NEUROUTE!"}]\n  }'`,
  };
}
