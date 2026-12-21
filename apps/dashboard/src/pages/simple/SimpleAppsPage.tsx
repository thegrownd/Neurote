import { useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import {
  AlertCircle,
  Ban,
  Check,
  Code2,
  Copy,
  KeyRound,
  Laptop,
  Plug,
  Sparkles,
  Terminal,
} from "lucide-react";
import {
  createApiKey,
  fetchRuntimeSettings,
  listApiKeys,
  listModels,
  listRoutingPolicies,
  revokeApiKey,
} from "@/lib/api";
import { useAuth } from "@/lib/auth-context";
import { fetchDesktopInfo } from "@/lib/desktop-api";
import { toFriendlyError } from "@/lib/friendly-errors";
import { IntegrationSnippets } from "@/components/IntegrationSnippets";
import type { CreatedApiKeyResponse } from "@/lib/schemas";
import { Alert, AlertDescription, AlertTitle } from "@/components/ui/alert";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import {
  Card,
  CardContent,
  CardDescription,
  CardHeader,
  CardTitle,
} from "@/components/ui/card";

interface AppGuide {
  id: string;
  name: string;
  badge: string;
  desc: string;
  steps: string[];
  icon: typeof Laptop;
}

const APP_GUIDES: AppGuide[] = [
  {
    id: "cursor",
    name: "Cursor IDE",
    badge: "Coding",
    desc: "Pakai semua AI (Claude, Gemini, GPT, DeepSeek) lewat 1 pintu di Cursor.",
    steps: [
      "Buka Cursor Settings → Models → OpenAI API Key.",
      "Aktifkan 'Override OpenAI Base URL' lalu tempel Alamat Base URL di bawah.",
      "Tempel Virtual API Key yang dibuat di sini, lalu pilih model favorit Anda.",
    ],
    icon: Laptop,
  },
  {
    id: "vscode",
    name: "VS Code (Cline / Continue)",
    badge: "Extension",
    desc: "Sambungkan ekstensi coding AI VS Code ke NEUROUTE dalam 30 detik.",
    steps: [
      "Buka pengaturan Cline atau Continue → pilih API Provider 'OpenAI Compatible'.",
      "Tempel Alamat Base URL dan API Key dari bawah.",
      "Ketik nama model yang aktif di NEUROUTE, lalu simpan.",
    ],
    icon: Code2,
  },
  {
    id: "openwebui",
    name: "Open WebUI / Chatbox",
    badge: "Chat App",
    desc: "Hubungkan aplikasi chat lokal atau tim langsung ke NEUROUTE.",
    steps: [
      "Buka menu Connections / OpenAI API di aplikasi chat Anda.",
      "Tempel Alamat Base URL dan Virtual API Key di bawah.",
      "Semua model aktif di NEUROUTE otomatis muncul di daftar model!",
    ],
    icon: Plug,
  },
  {
    id: "code",
    name: "Python / JS / Aplikasi Sendiri",
    badge: "Developer",
    desc: "Gunakan SDK OpenAI standar — cukup ganti 2 baris (.env / baseURL).",
    steps: [
      "Buat kunci aplikasi dengan tombol 1-klik di bawah.",
      "Pilih tab .env, JS/TS, Python, atau cURL.",
      "Tempel ke proyek Anda dan langsung jalankan!",
    ],
    icon: Terminal,
  },
];

export function SimpleAppsPage() {
  const { hasPermission } = useAuth();
  const queryClient = useQueryClient();
  const canWrite = hasPermission("api_keys:write");

  const { data: keys = [] } = useQuery({
    queryKey: ["admin", "api-keys"],
    queryFn: () => listApiKeys(false),
    enabled: hasPermission("api_keys:read"),
  });

  const { data: models = [] } = useQuery({
    queryKey: ["admin", "models"],
    queryFn: listModels,
    enabled: hasPermission("models:read"),
  });

  const { data: policies = [] } = useQuery({
    queryKey: ["admin", "routing-policies"],
    queryFn: listRoutingPolicies,
    enabled: hasPermission("routing_policies:read"),
  });

  const { data: runtimeSettings } = useQuery({
    queryKey: ["admin", "settings"],
    queryFn: fetchRuntimeSettings,
    enabled: hasPermission("settings:read"),
  });

  const { data: desktopInfo } = useQuery({
    queryKey: ["desktop", "info"],
    queryFn: fetchDesktopInfo,
    staleTime: 60_000,
  });

  const [selectedApp, setSelectedApp] = useState<AppGuide>(APP_GUIDES[0]!);
  const [createdKey, setCreatedKey] = useState<CreatedApiKeyResponse | null>(
    null,
  );
  const [copiedId, setCopiedId] = useState<string | null>(null);
  const [errorMsg, setErrorMsg] = useState<string | null>(null);

  const baseUrl =
    runtimeSettings?.public_base_url ||
    desktopInfo?.gateway_url ||
    (typeof window !== "undefined"
      ? window.location.origin
      : "http://127.0.0.1:8080");
  const v1BaseUrl = `${baseUrl.replace(/\/+$/, "")}/v1`;
  const defaultModel =
    models.find((m) => m.status === "enabled")?.model_identifier ??
    "gpt-4o-mini";

  const issueForAppMutation = useMutation({
    mutationFn: (appName: string) =>
      createApiKey({
        name: `Kunci ${appName}`,
        scopes: ["chat:completions", "models:read"],
      }),
    onSuccess: async (res) => {
      setErrorMsg(null);
      setCreatedKey(res);
      await queryClient.invalidateQueries({ queryKey: ["admin", "api-keys"] });
    },
    onError: (err) => {
      setErrorMsg(toFriendlyError(err).message);
    },
  });

  const revokeMutation = useMutation({
    mutationFn: (id: string) => revokeApiKey(id),
    onSuccess: async () => {
      await queryClient.invalidateQueries({ queryKey: ["admin", "api-keys"] });
    },
  });

  const copyText = async (id: string, text: string) => {
    try {
      await navigator.clipboard.writeText(text);
      setCopiedId(id);
      setTimeout(() => setCopiedId((p) => (p === id ? null : p)), 1800);
    } catch {
      // ignore
    }
  };

  const activeKeys = keys.filter((k) => k.active);

  return (
    <div className="space-y-6">
      <div>
        <h1 className="text-2xl font-bold tracking-tight">
          Hubungkan ke Aplikasi Lain
        </h1>
        <p className="text-sm text-muted-foreground">
          Pilih aplikasi yang ingin dihubungkan, buat kunci dalam 1 klik, lalu
          tempel Base URL &amp; API Key — langsung jalan!
        </p>
      </div>

      {errorMsg && (
        <Alert variant="destructive">
          <AlertCircle className="h-4 w-4" />
          <AlertDescription>{errorMsg}</AlertDescription>
        </Alert>
      )}

      {/* App Picker Cards */}
      <div className="grid gap-3 sm:grid-cols-2 lg:grid-cols-4">
        {APP_GUIDES.map((app) => {
          const Icon = app.icon;
          const active = selectedApp.id === app.id;
          return (
            <button
              key={app.id}
              type="button"
              onClick={() => setSelectedApp(app)}
              className={`flex flex-col justify-between rounded-xl border p-4 text-left transition-all ${
                active
                  ? "border-primary bg-primary/10 ring-1 ring-primary/35"
                  : "border-border/80 bg-card hover:border-primary/50"
              }`}
            >
              <div>
                <div className="flex items-center justify-between">
                  <Icon className="h-5 w-5 text-primary" />
                  <Badge variant="outline" className="text-[10px]">
                    {app.badge}
                  </Badge>
                </div>
                <div className="mt-2.5 text-sm font-bold">{app.name}</div>
                <p className="mt-1 text-xs text-muted-foreground">{app.desc}</p>
              </div>
            </button>
          );
        })}
      </div>

      {/* Guided Copy-Paste Panel for Selected App */}
      <Card className="border-primary/25">
        <CardHeader>
          <div className="flex flex-wrap items-center justify-between gap-3">
            <div>
              <CardTitle className="text-base">
                Cara Hubungkan {selectedApp.name}
              </CardTitle>
              <CardDescription>
                Ikuti 3 langkah singkat berikut lalu salin nilainya.
              </CardDescription>
            </div>
            {canWrite && (
              <Button
                onClick={() => issueForAppMutation.mutate(selectedApp.name)}
                disabled={issueForAppMutation.isPending}
              >
                <Sparkles className="h-4 w-4" />
                {issueForAppMutation.isPending
                  ? "Membuat Kunci..."
                  : `Buat Kunci Otomatis untuk ${selectedApp.name}`}
              </Button>
            )}
          </div>
        </CardHeader>
        <CardContent className="space-y-4">
          <ol className="list-decimal space-y-1.5 pl-5 text-xs text-muted-foreground">
            {selectedApp.steps.map((s, i) => (
              <li key={i}>{s}</li>
            ))}
          </ol>

          {createdKey && (
            <Alert variant="success">
              <KeyRound className="h-4 w-4" />
              <AlertTitle>Kunci Baru Siap Ditempel (Tampil Sekali Saja)</AlertTitle>
              <AlertDescription className="text-xs">
                Kunci <strong>{createdKey.name}</strong> sudah otomatis terisi
                di kotak salin di bawah. Simpan di tempat aman sekarang!
              </AlertDescription>
            </Alert>
          )}

          {/* 3 Big Copy Boxes */}
          <div className="grid gap-3 md:grid-cols-3">
            {[
              { id: "url", label: "1. Alamat Base URL", value: v1BaseUrl },
              {
                id: "key",
                label: "2. Virtual API Key",
                value:
                  createdKey?.key ??
                  "Klik 'Buat Kunci Otomatis' di atas terlebih dahulu",
              },
              { id: "model", label: "3. Nama Model", value: defaultModel },
            ].map((item) => (
              <div
                key={item.id}
                className="flex flex-col justify-between rounded-lg border border-border/80 bg-muted/20 p-3"
              >
                <div className="text-[11px] font-semibold text-muted-foreground">
                  {item.label}
                </div>
                <div className="mt-1.5 flex items-center gap-2">
                  <code className="flex-1 truncate font-mono text-xs font-medium">
                    {item.value}
                  </code>
                  <Button
                    size="sm"
                    variant="outline"
                    className="h-7 shrink-0 px-2 text-xs"
                    disabled={item.id === "key" && !createdKey}
                    onClick={() => void copyText(item.id, item.value)}
                  >
                    {copiedId === item.id ? (
                      <Check className="h-3.5 w-3.5 text-emerald-500" />
                    ) : (
                      <Copy className="h-3.5 w-3.5" />
                    )}
                  </Button>
                </div>
              </div>
            ))}
          </div>

          <IntegrationSnippets
            baseUrl={baseUrl}
            apiKey={createdKey?.key}
            models={models}
            policies={policies}
            defaultModel={defaultModel}
          />
        </CardContent>
      </Card>

      {/* Active App Keys List */}
      {activeKeys.length > 0 && (
        <Card>
          <CardHeader className="pb-3">
            <CardTitle className="text-base">
              Kunci Aplikasi Aktif ({activeKeys.length})
            </CardTitle>
          </CardHeader>
          <CardContent className="space-y-2">
            {activeKeys.map((k) => (
              <div
                key={k.id}
                className="flex items-center justify-between rounded-lg border border-border/70 px-3.5 py-2.5 text-xs"
              >
                <div>
                  <span className="font-semibold">{k.name}</span>
                  <span className="ml-2 font-mono text-muted-foreground">
                    {k.key_prefix}…
                  </span>
                </div>
                {canWrite && (
                  <Button
                    size="sm"
                    variant="ghost"
                    className="h-7 text-xs text-destructive hover:text-destructive"
                    onClick={() => revokeMutation.mutate(k.id)}
                  >
                    <Ban className="h-3.5 w-3.5" />
                    Cabut Akses
                  </Button>
                )}
              </div>
            ))}
          </CardContent>
        </Card>
      )}
    </div>
  );
}
