import React, { useEffect, useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import {
  AlertCircle,
  Check,
  CheckCircle2,
  Copy,
  Download,
  FileJson,
  Lock,
  Save,
  SlidersHorizontal,
  Upload,
} from "lucide-react";
import {
  ApiRequestError,
  exportConfigBundle,
  fetchRuntimeSettings,
  importConfigBundle,
  listRoutingPolicies,
  updateRuntimeSettings,
} from "@/lib/api";
import { useAuth } from "@/lib/auth-context";
import type { ImportConfigReport } from "@/lib/schemas";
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
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import { Skeleton } from "@/components/ui/skeleton";
import { Textarea } from "@/components/ui/textarea";

interface SettingsDraft {
  gateway_display_name: string;
  public_base_url: string;
  default_routing_policy_id: string;
  default_api_key_rpm: string;
  login_rate_limit_rpm: string;
  retry_max_attempts: string;
  retry_initial_backoff_ms: string;
  retry_max_backoff_ms: string;
  cb_failure_threshold: string;
  cb_open_duration_secs: string;
  cb_half_open_max_probes: string;
  provider_max_concurrency: string;
}

export function SettingsPage() {
  const { hasPermission } = useAuth();
  const queryClient = useQueryClient();
  const canWrite = hasPermission("settings:write");

  const { data: settings, isLoading, error } = useQuery({
    queryKey: ["admin", "settings"],
    queryFn: fetchRuntimeSettings,
  });

  const { data: policies = [] } = useQuery({
    queryKey: ["admin", "routing-policies"],
    queryFn: listRoutingPolicies,
    enabled: hasPermission("routing_policies:read"),
  });

  const [draft, setDraft] = useState<SettingsDraft | null>(null);
  const [saveMessage, setSaveMessage] = useState<string | null>(null);
  const [saveError, setSaveError] = useState<string | null>(null);

  // Portable Config Bundle state
  const [bundleJson, setBundleJson] = useState("");
  const [bundleError, setBundleError] = useState<string | null>(null);
  const [importReport, setImportReport] = useState<ImportConfigReport | null>(
    null,
  );
  const [copiedBundle, setCopiedBundle] = useState(false);

  useEffect(() => {
    if (settings) {
      setDraft({
        gateway_display_name: settings.gateway_display_name,
        public_base_url: settings.public_base_url ?? "",
        default_routing_policy_id: settings.default_routing_policy_id ?? "",
        default_api_key_rpm: String(settings.default_api_key_rpm),
        login_rate_limit_rpm: String(settings.login_rate_limit_rpm),
        retry_max_attempts: String(settings.retry_max_attempts),
        retry_initial_backoff_ms: String(settings.retry_initial_backoff_ms),
        retry_max_backoff_ms: String(settings.retry_max_backoff_ms),
        cb_failure_threshold: String(settings.cb_failure_threshold),
        cb_open_duration_secs: String(settings.cb_open_duration_secs),
        cb_half_open_max_probes: String(settings.cb_half_open_max_probes),
        provider_max_concurrency:
          settings.provider_max_concurrency !== null
            ? String(settings.provider_max_concurrency)
            : "",
      });
    }
  }, [settings]);

  const saveMutation = useMutation({
    mutationFn: async () => {
      if (!draft) throw new Error("Settings not loaded.");
      return updateRuntimeSettings({
        gateway_display_name: draft.gateway_display_name.trim(),
        public_base_url: draft.public_base_url.trim() || null,
        default_routing_policy_id: draft.default_routing_policy_id || null,
        default_api_key_rpm: Number(draft.default_api_key_rpm),
        login_rate_limit_rpm: Number(draft.login_rate_limit_rpm),
        retry_max_attempts: Number(draft.retry_max_attempts),
        retry_initial_backoff_ms: Number(draft.retry_initial_backoff_ms),
        retry_max_backoff_ms: Number(draft.retry_max_backoff_ms),
        cb_failure_threshold: Number(draft.cb_failure_threshold),
        cb_open_duration_secs: Number(draft.cb_open_duration_secs),
        cb_half_open_max_probes: Number(draft.cb_half_open_max_probes),
        provider_max_concurrency: draft.provider_max_concurrency.trim()
          ? Number(draft.provider_max_concurrency)
          : null,
      });
    },
    onSuccess: async () => {
      setSaveError(null);
      setSaveMessage(
        "Pengaturan berhasil disimpan dan langsung aktif secara live (hot-reload tanpa restart).",
      );
      await queryClient.invalidateQueries({ queryKey: ["admin", "settings"] });
    },
    onError: (err) => {
      setSaveMessage(null);
      setSaveError(
        err instanceof ApiRequestError
          ? err.message
          : "Gagal menyimpan pengaturan runtime.",
      );
    },
  });

  const exportMutation = useMutation({
    mutationFn: exportConfigBundle,
    onSuccess: (bundle) => {
      setBundleError(null);
      const pretty = JSON.stringify(bundle, null, 2);
      setBundleJson(pretty);
    },
    onError: (err) => {
      setBundleError(
        err instanceof ApiRequestError
          ? err.message
          : "Gagal mengekspor konfigurasi.",
      );
    },
  });

  const importMutation = useMutation({
    mutationFn: async ({ dryRun }: { dryRun: boolean }) => {
      let parsed: unknown;
      try {
        parsed = JSON.parse(bundleJson);
      } catch {
        throw new Error("JSON konfigurasi tidak valid. Periksa sintaks JSON.");
      }
      return importConfigBundle(parsed, dryRun);
    },
    onSuccess: async (report) => {
      setBundleError(null);
      setImportReport(report);
      if (!report.dry_run) {
        await queryClient.invalidateQueries({ queryKey: ["admin"] });
      }
    },
    onError: (err) => {
      setBundleError(
        err instanceof ApiRequestError || err instanceof Error
          ? err.message
          : "Gagal mengimpor konfigurasi.",
      );
    },
  });

  const handleDownloadJson = () => {
    if (!bundleJson.trim()) return;
    const blob = new Blob([bundleJson], { type: "application/json" });
    const url = URL.createObjectURL(blob);
    const a = document.createElement("a");
    a.href = url;
    a.download = "neuroute-config-bundle.json";
    document.body.appendChild(a);
    a.click();
    a.remove();
    URL.revokeObjectURL(url);
  };

  const handleCopyBundle = async () => {
    if (!bundleJson.trim()) return;
    try {
      await navigator.clipboard.writeText(bundleJson);
      setCopiedBundle(true);
      setTimeout(() => setCopiedBundle(false), 1800);
    } catch {
      // ignore
    }
  };

  const handleFileUpload = (e: React.ChangeEvent<HTMLInputElement>) => {
    const file = e.target.files?.[0];
    if (!file) return;
    const reader = new FileReader();
    reader.onload = () => {
      if (typeof reader.result === "string") {
        setBundleJson(reader.result);
        setBundleError(null);
        setImportReport(null);
      }
    };
    reader.readAsText(file);
  };

  const handleSave = (event: React.FormEvent) => {
    event.preventDefault();
    setSaveMessage(null);
    setSaveError(null);
    saveMutation.mutate();
  };

  if (isLoading || !draft) {
    return <Skeleton className="h-96 w-full" />;
  }

  if (error) {
    return (
      <Alert variant="destructive">
        <AlertCircle className="h-4 w-4" />
        <AlertTitle>Gagal memuat runtime settings</AlertTitle>
        <AlertDescription>
          {error instanceof Error ? error.message : "Unknown error."}
        </AlertDescription>
      </Alert>
    );
  }

  return (
    <div className="space-y-6">
      <div className="flex flex-wrap items-center justify-between gap-4">
        <div>
          <h1 className="text-2xl font-bold tracking-tight">
            Soft-Coded Runtime Settings
          </h1>
          <p className="text-sm text-muted-foreground">
            Ubah default routing, rate limit, retry, circuit breaker, dan
            concurrency langsung dari aplikasi — aktif seketika tanpa mengedit{" "}
            <code className="font-mono text-xs">.env</code> atau restart server.
          </p>
        </div>
        <Badge variant="success">Live Hot-Reload Aktif</Badge>
      </div>

      {!canWrite && (
        <Alert>
          <Lock className="h-4 w-4" />
          <AlertTitle>Mode Baca Saja</AlertTitle>
          <AlertDescription>
            Hanya <strong>System Administrator</strong> yang dapat mengubah
            pengaturan runtime dan ekspor/impor konfigurasi.
          </AlertDescription>
        </Alert>
      )}

      {saveMessage && (
        <Alert variant="success">
          <CheckCircle2 className="h-4 w-4" />
          <AlertTitle>Tersimpan &amp; Aktif</AlertTitle>
          <AlertDescription>{saveMessage}</AlertDescription>
        </Alert>
      )}

      {saveError && (
        <Alert variant="destructive">
          <AlertCircle className="h-4 w-4" />
          <AlertTitle>Gagal Menyimpan</AlertTitle>
          <AlertDescription>{saveError}</AlertDescription>
        </Alert>
      )}

      <form onSubmit={handleSave} className="space-y-6">
        <Card>
          <CardHeader>
            <CardTitle className="flex items-center gap-2 text-base">
              <SlidersHorizontal className="h-4 w-4 text-primary" />
              Identitas Gateway &amp; Default Routing
            </CardTitle>
          </CardHeader>
          <CardContent className="grid gap-4 sm:grid-cols-3">
            <div className="space-y-1.5">
              <Label htmlFor="set-name">Nama Gateway</Label>
              <Input
                id="set-name"
                value={draft.gateway_display_name}
                onChange={(e) =>
                  setDraft({ ...draft, gateway_display_name: e.target.value })
                }
                disabled={!canWrite}
                required
              />
            </div>

            <div className="space-y-1.5">
              <Label htmlFor="set-url">
                Public Base URL (untuk Kode Integrasi)
              </Label>
              <Input
                id="set-url"
                value={draft.public_base_url}
                onChange={(e) =>
                  setDraft({ ...draft, public_base_url: e.target.value })
                }
                placeholder="http://127.0.0.1:8080"
                disabled={!canWrite}
              />
            </div>

            <div className="space-y-1.5">
              <Label htmlFor="set-default-pol">Default Routing Policy</Label>
              <select
                id="set-default-pol"
                className="h-9 w-full rounded-md border border-input bg-background px-2.5 text-xs"
                value={draft.default_routing_policy_id}
                onChange={(e) =>
                  setDraft({
                    ...draft,
                    default_routing_policy_id: e.target.value,
                  })
                }
                disabled={!canWrite}
              >
                <option value="">Tidak ada (Direct match)</option>
                {policies
                  .filter((p) => p.status === "active")
                  .map((p) => (
                    <option key={p.id} value={p.id}>
                      {p.name} ({p.strategy})
                    </option>
                  ))}
              </select>
            </div>
          </CardContent>
        </Card>

        <div className="grid gap-6 lg:grid-cols-2">
          <Card>
            <CardHeader>
              <CardTitle className="text-base">
                Rate Limiting &amp; Concurrency
              </CardTitle>
              <CardDescription>
                Diterapkan langsung ke token-bucket dan load balancer.
              </CardDescription>
            </CardHeader>
            <CardContent className="grid gap-4 sm:grid-cols-3">
              <div className="space-y-1.5">
                <Label htmlFor="set-api-rpm">Default API Key RPM</Label>
                <Input
                  id="set-api-rpm"
                  type="number"
                  min={1}
                  max={100000}
                  value={draft.default_api_key_rpm}
                  onChange={(e) =>
                    setDraft({ ...draft, default_api_key_rpm: e.target.value })
                  }
                  disabled={!canWrite}
                />
              </div>
              <div className="space-y-1.5">
                <Label htmlFor="set-login-rpm">Login Rate Limit RPM</Label>
                <Input
                  id="set-login-rpm"
                  type="number"
                  min={1}
                  max={10000}
                  value={draft.login_rate_limit_rpm}
                  onChange={(e) =>
                    setDraft({ ...draft, login_rate_limit_rpm: e.target.value })
                  }
                  disabled={!canWrite}
                />
              </div>
              <div className="space-y-1.5">
                <Label htmlFor="set-conc">Max Concurrency / Provider</Label>
                <Input
                  id="set-conc"
                  type="number"
                  min={1}
                  max={100000}
                  placeholder="Unlimited"
                  value={draft.provider_max_concurrency}
                  onChange={(e) =>
                    setDraft({
                      ...draft,
                      provider_max_concurrency: e.target.value,
                    })
                  }
                  disabled={!canWrite}
                />
              </div>
            </CardContent>
          </Card>

          <Card>
            <CardHeader>
              <CardTitle className="text-base">
                Safe Retry &amp; Circuit Breaker
              </CardTitle>
              <CardDescription>
                Batas retry aman &amp; perlindungan provider bermasalah.
              </CardDescription>
            </CardHeader>
            <CardContent className="grid gap-3 sm:grid-cols-3">
              <div className="space-y-1">
                <Label htmlFor="set-retry-max" className="text-xs">
                  Max Attempts (1-10)
                </Label>
                <Input
                  id="set-retry-max"
                  type="number"
                  min={1}
                  max={10}
                  value={draft.retry_max_attempts}
                  onChange={(e) =>
                    setDraft({ ...draft, retry_max_attempts: e.target.value })
                  }
                  disabled={!canWrite}
                />
              </div>
              <div className="space-y-1">
                <Label htmlFor="set-retry-init" className="text-xs">
                  Initial Backoff (ms)
                </Label>
                <Input
                  id="set-retry-init"
                  type="number"
                  min={10}
                  max={60000}
                  value={draft.retry_initial_backoff_ms}
                  onChange={(e) =>
                    setDraft({
                      ...draft,
                      retry_initial_backoff_ms: e.target.value,
                    })
                  }
                  disabled={!canWrite}
                />
              </div>
              <div className="space-y-1">
                <Label htmlFor="set-retry-cap" className="text-xs">
                  Max Backoff (ms)
                </Label>
                <Input
                  id="set-retry-cap"
                  type="number"
                  min={10}
                  max={120000}
                  value={draft.retry_max_backoff_ms}
                  onChange={(e) =>
                    setDraft({ ...draft, retry_max_backoff_ms: e.target.value })
                  }
                  disabled={!canWrite}
                />
              </div>
              <div className="space-y-1">
                <Label htmlFor="set-cb-thresh" className="text-xs">
                  CB Failure Threshold
                </Label>
                <Input
                  id="set-cb-thresh"
                  type="number"
                  min={1}
                  max={1000}
                  value={draft.cb_failure_threshold}
                  onChange={(e) =>
                    setDraft({ ...draft, cb_failure_threshold: e.target.value })
                  }
                  disabled={!canWrite}
                />
              </div>
              <div className="space-y-1">
                <Label htmlFor="set-cb-open" className="text-xs">
                  CB Open Cooldown (s)
                </Label>
                <Input
                  id="set-cb-open"
                  type="number"
                  min={1}
                  max={3600}
                  value={draft.cb_open_duration_secs}
                  onChange={(e) =>
                    setDraft({
                      ...draft,
                      cb_open_duration_secs: e.target.value,
                    })
                  }
                  disabled={!canWrite}
                />
              </div>
              <div className="space-y-1">
                <Label htmlFor="set-cb-probes" className="text-xs">
                  Half-Open Max Probes
                </Label>
                <Input
                  id="set-cb-probes"
                  type="number"
                  min={1}
                  max={100}
                  value={draft.cb_half_open_max_probes}
                  onChange={(e) =>
                    setDraft({
                      ...draft,
                      cb_half_open_max_probes: e.target.value,
                    })
                  }
                  disabled={!canWrite}
                />
              </div>
            </CardContent>
          </Card>
        </div>

        {canWrite && (
          <div className="flex items-center justify-between">
            <span className="text-xs text-muted-foreground">
              Invarian keamanan inti (Master Key, SSRF produksi, anti-logging
              prompt) tetap dikunci di level server.
            </span>
            <Button type="submit" disabled={saveMutation.isPending}>
              <Save className="h-4 w-4" />
              {saveMutation.isPending
                ? "Menyimpan & Hot-Reload..."
                : "Simpan & Terapkan Live"}
            </Button>
          </div>
        )}
      </form>

      {/* Portable Secret-Free Configuration Bundle Export / Import */}
      {canWrite && (
        <Card className="border-primary/25">
          <CardHeader>
            <CardTitle className="flex items-center gap-2 text-base">
              <FileJson className="h-4 w-4 text-primary" />
              Ekspor &amp; Impor Konfigurasi Portabel (Bebas Rahasia)
            </CardTitle>
            <CardDescription>
              Salin atau tempel seluruh konfigurasi Providers (tanpa API key!),
              Models &amp; Pricing, Routing Policies, dan Runtime Settings untuk
              kloning cepat antar lingkungan.
            </CardDescription>
          </CardHeader>
          <CardContent className="space-y-4">
            <div className="flex flex-wrap items-center gap-2">
              <Button
                type="button"
                variant="outline"
                size="sm"
                onClick={() => exportMutation.mutate()}
                disabled={exportMutation.isPending}
              >
                <Download className="h-4 w-4" />
                {exportMutation.isPending
                  ? "Mengekspor..."
                  : "Generate Bundle Saat Ini"}
              </Button>
              <Button
                type="button"
                variant="outline"
                size="sm"
                onClick={handleDownloadJson}
                disabled={!bundleJson.trim()}
              >
                <Download className="h-4 w-4" />
                Unduh .json
              </Button>
              <Button
                type="button"
                variant="outline"
                size="sm"
                onClick={() => void handleCopyBundle()}
                disabled={!bundleJson.trim()}
              >
                {copiedBundle ? (
                  <Check className="h-4 w-4 text-emerald-400" />
                ) : (
                  <Copy className="h-4 w-4" />
                )}
                {copiedBundle ? "Tersalin" : "Salin JSON"}
              </Button>
              <label className="inline-flex cursor-pointer items-center gap-1.5 rounded-md border border-input bg-background px-3 py-1.5 text-xs font-medium hover:bg-accent">
                <Upload className="h-3.5 w-3.5" />
                <span>Unggah File .json</span>
                <input
                  type="file"
                  accept="application/json,.json"
                  className="hidden"
                  onChange={handleFileUpload}
                />
              </label>
            </div>

            <Textarea
              rows={8}
              className="font-mono text-xs"
              value={bundleJson}
              onChange={(e) => {
                setBundleJson(e.target.value);
                setImportReport(null);
              }}
              placeholder='Tempel JSON bundle konfigurasi (schema_version: "neuroute.config.v1") atau klik "Generate Bundle Saat Ini"...'
            />

            {bundleError && (
              <Alert variant="destructive">
                <AlertCircle className="h-4 w-4" />
                <AlertDescription>{bundleError}</AlertDescription>
              </Alert>
            )}

            {importReport && (
              <Alert variant={importReport.dry_run ? "default" : "success"}>
                <CheckCircle2 className="h-4 w-4" />
                <AlertTitle>
                  {importReport.dry_run
                    ? "Hasil Simulasi (Dry Run — Belum Ada Perubahan)"
                    : "Impor Konfigurasi Berhasil"}
                </AlertTitle>
                <AlertDescription className="space-y-1 text-xs">
                  <div>
                    Providers: +{importReport.providers_created} baru,{" "}
                    {importReport.providers_skipped} dilewati · Models: +
                    {importReport.models_created} baru,{" "}
                    {importReport.models_skipped} dilewati · Policies: +
                    {importReport.policies_created} baru,{" "}
                    {importReport.policies_skipped} dilewati · Settings:{" "}
                    {importReport.settings_updated ? "Diperbarui" : "Tetap"}
                  </div>
                  {importReport.warnings.length > 0 && (
                    <ul className="list-disc pl-4 text-amber-300">
                      {importReport.warnings.map((w, i) => (
                        <li key={i}>{w}</li>
                      ))}
                    </ul>
                  )}
                </AlertDescription>
              </Alert>
            )}

            <div className="flex flex-wrap justify-end gap-2">
              <Button
                type="button"
                variant="outline"
                disabled={!bundleJson.trim() || importMutation.isPending}
                onClick={() => importMutation.mutate({ dryRun: true })}
              >
                Simulasi (Dry Run)
              </Button>
              <Button
                type="button"
                disabled={!bundleJson.trim() || importMutation.isPending}
                onClick={() => importMutation.mutate({ dryRun: false })}
              >
                <Upload className="h-4 w-4" />
                Terapkan Impor Konfigurasi
              </Button>
            </div>
          </CardContent>
        </Card>
      )}
    </div>
  );
}
