import { useMemo, useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import {
  AlertCircle,
  ArrowDown,
  ArrowUp,
  CheckCircle2,
  Coins,
  Scale,
  Shield,
  Sparkles,
  Zap,
} from "lucide-react";
import {
  createRoutingPolicy,
  fetchRuntimeSettings,
  listProviders,
  listRoutingPolicies,
  updateRoutingPolicy,
  updateRuntimeSettings,
  type RoutingPolicyRulePayload,
} from "@/lib/api";
import { useAuth } from "@/lib/auth-context";
import { toFriendlyError } from "@/lib/friendly-errors";
import { useUiPreferences } from "@/lib/ui-preferences";
import type { RoutingStrategy } from "@/lib/schemas";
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

interface SmartModeCard {
  id: string;
  policyName: string;
  strategy: RoutingStrategy;
  title: string;
  subtitle: string;
  benefit: string;
  icon: typeof Coins;
}

const SMART_MODES: SmartModeCard[] = [
  {
    id: "hemat",
    policyName: "mode-pintar-hemat",
    strategy: "lowest_cost",
    title: "Paling Hemat",
    subtitle: "Otomatis memilih AI dengan biaya termurah.",
    benefit: "Cocok untuk pemakaian harian dan hemat saldo API.",
    icon: Coins,
  },
  {
    id: "cepat",
    policyName: "mode-pintar-cepat",
    strategy: "lowest_latency",
    title: "Paling Cepat",
    subtitle: "Mengirim ke layanan AI dengan respon tercepat.",
    benefit: "Ideal untuk coding assistant seperti Cursor & chat kilat.",
    icon: Zap,
  },
  {
    id: "cadangan",
    policyName: "mode-pintar-anti-gangguan",
    strategy: "priority",
    title: "Anti Gangguan (Auto-Cadangan)",
    subtitle: "Pakai AI utama pilihan Anda, otomatis pindah jika error/limit.",
    benefit: "Pekerjaan tidak berhenti saat satu penyedia AI sedang down.",
    icon: Shield,
  },
  {
    id: "rata",
    policyName: "mode-pintar-bagi-rata",
    strategy: "round_robin",
    title: "Bagi Beban Merata",
    subtitle: "Membagi antrean permintaan secara bergiliran ke semua AI aktif.",
    benefit: "Mengurangi risiko terkena limit per menit di satu penyedia.",
    icon: Scale,
  },
];

export function SimpleRoutingPage() {
  const { hasPermission } = useAuth();
  const { setUiMode } = useUiPreferences();
  const queryClient = useQueryClient();

  const canChange =
    hasPermission("routing_policies:write") && hasPermission("settings:write");

  const { data: providers = [] } = useQuery({
    queryKey: ["admin", "providers"],
    queryFn: listProviders,
  });

  const { data: policies = [] } = useQuery({
    queryKey: ["admin", "routing-policies"],
    queryFn: listRoutingPolicies,
  });

  const { data: settings } = useQuery({
    queryKey: ["admin", "settings"],
    queryFn: fetchRuntimeSettings,
  });

  const activeProviders = useMemo(
    () => providers.filter((p) => p.status === "active"),
    [providers],
  );

  const [priorityOrder, setPriorityOrder] = useState<string[] | null>(null);
  const [statusBanner, setStatusBanner] = useState<string | null>(null);
  const [errorMsg, setErrorMsg] = useState<string | null>(null);

  const effectiveOrder = useMemo(() => {
    const slugs = activeProviders.map((p) => p.slug);
    if (!priorityOrder) return slugs;
    const kept = priorityOrder.filter((s) => slugs.includes(s));
    for (const s of slugs) {
      if (!kept.includes(s)) kept.push(s);
    }
    return kept;
  }, [activeProviders, priorityOrder]);

  const activeDefaultPolicy = useMemo(
    () => policies.find((p) => p.id === settings?.default_routing_policy_id),
    [policies, settings],
  );

  const activateModeMutation = useMutation({
    mutationFn: async (mode: SmartModeCard) => {
      const rules: RoutingPolicyRulePayload[] =
        mode.strategy === "priority" && effectiveOrder.length > 0
          ? [
              {
                priority: 10,
                rule_type: "provider_priority",
                conditions: {},
                actions: { providers: effectiveOrder },
                enabled: true,
              },
            ]
          : [];

      const existing = policies.find(
        (p) => p.name.toLowerCase() === mode.policyName.toLowerCase(),
      );

      const savedPolicy = existing
        ? await updateRoutingPolicy(existing.id, {
            strategy: mode.strategy,
            fallback_enabled: true,
            status: "active",
            rules,
          })
        : await createRoutingPolicy({
            name: mode.policyName,
            strategy: mode.strategy,
            fallback_enabled: true,
            status: "active",
            rules,
          });

      await updateRuntimeSettings({
        default_routing_policy_id: savedPolicy.id,
      });

      return mode;
    },
    onSuccess: async (mode) => {
      setErrorMsg(null);
      setStatusBanner(
        `Mode "${mode.title}" sekarang aktif secara langsung untuk semua permintaan AI Anda!`,
      );
      await queryClient.invalidateQueries({
        queryKey: ["admin", "routing-policies"],
      });
      await queryClient.invalidateQueries({ queryKey: ["admin", "settings"] });
    },
    onError: (err) => {
      const f = toFriendlyError(err);
      setErrorMsg(f.message);
    },
  });

  const moveProvider = (idx: number, delta: -1 | 1) => {
    const target = idx + delta;
    if (target < 0 || target >= effectiveOrder.length) return;
    const next = [...effectiveOrder];
    const [item] = next.splice(idx, 1);
    if (item !== undefined) next.splice(target, 0, item);
    setPriorityOrder(next);
  };

  return (
    <div className="space-y-6">
      <div className="flex flex-wrap items-center justify-between gap-4">
        <div>
          <h1 className="text-2xl font-bold tracking-tight">Atur Pintar</h1>
          <p className="text-sm text-muted-foreground">
            Cukup klik satu cara kerja di bawah — NEUROUTE otomatis mengatur
            pemilihan AI terbaik dan cadangan tanpa perlu konfigurasi rumit.
          </p>
        </div>
        <Button
          variant="outline"
          size="sm"
          onClick={() => setUiMode("pro")}
        >
          <Sparkles className="h-3.5 w-3.5" />
          Buka Editor Pro
        </Button>
      </div>

      {statusBanner && (
        <Alert variant="success">
          <CheckCircle2 className="h-4 w-4" />
          <AlertTitle>Pengaturan Pintar Aktif</AlertTitle>
          <AlertDescription>{statusBanner}</AlertDescription>
        </Alert>
      )}

      {errorMsg && (
        <Alert variant="destructive">
          <AlertCircle className="h-4 w-4" />
          <AlertDescription>{errorMsg}</AlertDescription>
        </Alert>
      )}

      <div className="grid gap-4 md:grid-cols-2">
        {SMART_MODES.map((mode) => {
          const Icon = mode.icon;
          const isSelected = activeDefaultPolicy?.strategy === mode.strategy;
          return (
            <button
              key={mode.id}
              type="button"
              disabled={!canChange || activateModeMutation.isPending}
              onClick={() => activateModeMutation.mutate(mode)}
              className={`flex flex-col justify-between rounded-xl border p-5 text-left transition-all ${
                isSelected
                  ? "border-primary bg-primary/10 ring-1 ring-primary/40 shadow-sm"
                  : "border-border/80 bg-card hover:border-primary/50 hover:bg-accent/40"
              }`}
            >
              <div>
                <div className="flex items-center justify-between">
                  <div className="flex h-10 w-10 items-center justify-center rounded-lg bg-primary/15 text-primary">
                    <Icon className="h-5 w-5" />
                  </div>
                  {isSelected ? (
                    <Badge variant="success">Sedang Aktif</Badge>
                  ) : (
                    <Badge variant="outline">Klik untuk Aktifkan</Badge>
                  )}
                </div>
                <h2 className="mt-3 text-base font-bold">{mode.title}</h2>
                <p className="mt-1 text-sm text-muted-foreground">
                  {mode.subtitle}
                </p>
              </div>
              <p className="mt-3 border-t border-border/60 pt-2.5 text-xs text-muted-foreground">
                {mode.benefit}
              </p>
            </button>
          );
        })}
      </div>

      {/* Simple Provider Priority Order (for Anti-Gangguan mode) */}
      {effectiveOrder.length > 0 && (
        <Card>
          <CardHeader>
            <CardTitle className="text-base">
              Urutan AI Utama → Cadangan
            </CardTitle>
            <CardDescription>
              Geser ke atas untuk AI yang ingin diprioritaskan paling pertama
              saat memakai mode <strong>Anti Gangguan</strong>.
            </CardDescription>
          </CardHeader>
          <CardContent className="space-y-3">
            <div className="space-y-2">
              {effectiveOrder.map((slug, idx) => {
                const prov = activeProviders.find((p) => p.slug === slug);
                return (
                  <div
                    key={slug}
                    className="flex items-center justify-between rounded-lg border border-border/70 bg-muted/20 px-3.5 py-2.5"
                  >
                    <div className="flex items-center gap-3">
                      <Badge variant={idx === 0 ? "info" : "outline"}>
                        {idx === 0 ? "Utama #1" : `Cadangan #${idx + 1}`}
                      </Badge>
                      <span className="text-sm font-medium">
                        {prov?.name ?? slug}
                      </span>
                    </div>
                    <div className="flex items-center gap-1">
                      <Button
                        size="icon"
                        variant="ghost"
                        className="h-7 w-7"
                        disabled={idx === 0}
                        onClick={() => moveProvider(idx, -1)}
                      >
                        <ArrowUp className="h-3.5 w-3.5" />
                      </Button>
                      <Button
                        size="icon"
                        variant="ghost"
                        className="h-7 w-7"
                        disabled={idx === effectiveOrder.length - 1}
                        onClick={() => moveProvider(idx, 1)}
                      >
                        <ArrowDown className="h-3.5 w-3.5" />
                      </Button>
                    </div>
                  </div>
                );
              })}
            </div>

            {canChange && (
              <div className="flex justify-end">
                <Button
                  size="sm"
                  disabled={activateModeMutation.isPending}
                  onClick={() => activateModeMutation.mutate(SMART_MODES[2]!)}
                >
                  Simpan &amp; Aktifkan Urutan Cadangan
                </Button>
              </div>
            )}
          </CardContent>
        </Card>
      )}
    </div>
  );
}
