import { useState } from "react";
import { Link } from "react-router-dom";
import { useQuery } from "@tanstack/react-query";
import {
  ArrowRight,
  Bot,
  Check,
  CheckCircle2,
  Circle,
  Copy,
  Cpu,
  MessageSquare,
  Plug,
  Sparkles,
  Wand2,
} from "lucide-react";
import {
  fetchMonitoringSnapshot,
  fetchRuntimeSettings,
  fetchUsageReport,
  listApiKeys,
  listModels,
  listProviders,
} from "@/lib/api";
import { useAuth } from "@/lib/auth-context";
import { fetchDesktopInfo } from "@/lib/desktop-api";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import {
  Card,
  CardContent,
  CardDescription,
  CardHeader,
  CardTitle,
} from "@/components/ui/card";

export function SimpleHomePage() {
  const { hasPermission } = useAuth();
  const [copiedUrl, setCopiedUrl] = useState(false);

  const { data: monitoring } = useQuery({
    queryKey: ["admin", "monitoring"],
    queryFn: fetchMonitoringSnapshot,
    refetchInterval: 15_000,
  });

  const { data: providers = [] } = useQuery({
    queryKey: ["admin", "providers"],
    queryFn: listProviders,
    enabled: hasPermission("providers:read"),
  });

  const { data: models = [] } = useQuery({
    queryKey: ["admin", "models"],
    queryFn: listModels,
    enabled: hasPermission("models:read"),
  });

  const { data: apiKeys = [] } = useQuery({
    queryKey: ["admin", "api-keys"],
    queryFn: () => listApiKeys(false),
    enabled: hasPermission("api_keys:read"),
  });

  const { data: usage } = useQuery({
    queryKey: ["admin", "usage", "summary-home"],
    queryFn: () => fetchUsageReport({ limit: 50 }),
    enabled: hasPermission("usage:read"),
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

  const activeProviders = providers.filter((p) => p.status === "active");
  const activeModels = models.filter((m) => m.status === "enabled");
  const activeKeys = apiKeys.filter((k) => k.active);

  const baseUrl =
    runtimeSettings?.public_base_url ||
    desktopInfo?.gateway_url ||
    (typeof window !== "undefined"
      ? window.location.origin
      : "http://127.0.0.1:8080");
  const v1Url = `${baseUrl.replace(/\/+$/, "")}/v1`;

  const copyGatewayUrl = async () => {
    try {
      await navigator.clipboard.writeText(v1Url);
      setCopiedUrl(true);
      setTimeout(() => setCopiedUrl(false), 1800);
    } catch {
      // ignore clipboard errors
    }
  };

  const totalCostUsd =
    usage?.summary.total_cost_by_currency.find((c) => c.currency === "USD")
      ?.amount ?? "0.00";

  const steps = [
    {
      num: 1,
      title: "Pasang Layanan AI",
      desc: "Tempel API Key OpenAI, Claude, Gemini, Groq, DeepSeek, atau pakai Ollama lokal gratis.",
      done: activeProviders.length > 0 && activeModels.length > 0,
      to: "/pasang-ai",
      btn: activeProviders.length > 0 ? "Kelola Layanan AI" : "Pasang AI Sekarang",
      icon: Bot,
    },
    {
      num: 2,
      title: "Coba Ngobrol di Chat AI",
      desc: "Tes langsung di dalam aplikasi untuk melihat balasan real-time, kecepatan, dan model aktif.",
      done: (usage?.summary.total_records ?? 0) > 0,
      to: "/playground",
      btn: "Buka Chat AI",
      icon: MessageSquare,
    },
    {
      num: 3,
      title: "Sambungkan ke Aplikasi Lain",
      desc: "Buat kunci dalam 1 klik untuk Cursor, VS Code, Open WebUI, Python, atau JavaScript.",
      done: activeKeys.length > 0,
      to: "/aplikasi",
      btn: "Hubungkan Aplikasi",
      icon: Plug,
    },
  ];

  const isReady = monitoring?.ready !== false;

  return (
    <div className="space-y-6">
      {/* Friendly Hero Status Banner */}
      <Card className="overflow-hidden border-primary/30 bg-gradient-to-br from-primary/10 via-card to-card">
        <CardContent className="p-6">
          <div className="flex flex-col justify-between gap-6 lg:flex-row lg:items-center">
            <div className="space-y-2">
              <div className="flex flex-wrap items-center gap-2">
                <span className="inline-flex items-center gap-1.5 rounded-full bg-emerald-500/15 px-2.5 py-1 text-xs font-semibold text-emerald-500 ring-1 ring-emerald-500/30">
                  <span
                    className={`h-2 w-2 rounded-full ${
                      isReady ? "animate-pulse bg-emerald-500" : "bg-amber-500"
                    }`}
                  />
                  {isReady ? "Aktif & Siap Dipakai" : "Menyiapkan Mesin..."}
                </span>
                {desktopInfo?.is_desktop && (
                  <Badge variant="outline" className="text-[11px]">
                    NEUROUTE Desktop v{desktopInfo.version}
                  </Badge>
                )}
              </div>

              <h1 className="text-2xl font-bold tracking-tight sm:text-3xl">
                Selamat Datang di{" "}
                {runtimeSettings?.gateway_display_name || "NEUROUTE"}
              </h1>
              <p className="max-w-xl text-sm text-muted-foreground">
                Satu pintu pintar untuk semua AI Anda. Pasang beberapa API key
                AI sekali saja, atur mode hemat atau cadangan otomatis, lalu
                pakai di Chat AI maupun aplikasi favorit Anda.
              </p>
            </div>

            {/* 1-Click Copy Gateway Endpoint Box */}
            <div className="w-full max-w-md rounded-xl border border-border/80 bg-background/80 p-4 shadow-sm backdrop-blur">
              <div className="text-xs font-semibold text-muted-foreground">
                Alamat Pintu AI Anda (Kompatibel OpenAI)
              </div>
              <div className="mt-2 flex items-center gap-2">
                <code className="flex-1 truncate rounded-md border border-border bg-muted/40 px-3 py-2 font-mono text-xs font-semibold">
                  {v1Url}
                </code>
                <Button
                  size="sm"
                  onClick={() => void copyGatewayUrl()}
                  className="shrink-0"
                >
                  {copiedUrl ? (
                    <>
                      <Check className="h-3.5 w-3.5" />
                      Tersalin
                    </>
                  ) : (
                    <>
                      <Copy className="h-3.5 w-3.5" />
                      Salin
                    </>
                  )}
                </Button>
              </div>
              <div className="mt-2.5 flex flex-wrap gap-2">
                <Button asChild size="sm" variant="secondary" className="text-xs">
                  <Link to="/pasang-ai">
                    <Sparkles className="h-3.5 w-3.5" />
                    Pasang AI Baru
                  </Link>
                </Button>
                <Button asChild size="sm" variant="outline" className="text-xs">
                  <Link to="/atur-pintar">
                    <Wand2 className="h-3.5 w-3.5" />
                    Atur Mode Pintar
                  </Link>
                </Button>
              </div>
            </div>
          </div>
        </CardContent>
      </Card>

      {/* 3 Simple Steps */}
      <div>
        <div className="mb-3 flex items-center justify-between">
          <h2 className="text-base font-semibold">
            3 Langkah Mudah Mulai Menggunakan NEUROUTE
          </h2>
          <span className="text-xs text-muted-foreground">
            {steps.filter((s) => s.done).length} dari 3 selesai
          </span>
        </div>

        <div className="grid gap-4 md:grid-cols-3">
          {steps.map((step) => {
            const Icon = step.icon;
            return (
              <Card
                key={step.num}
                className={
                  step.done
                    ? "border-emerald-500/30 bg-emerald-500/[0.03]"
                    : "hover:border-primary/40 transition-colors"
                }
              >
                <CardHeader className="pb-2">
                  <div className="flex items-center justify-between">
                    <div className="flex h-9 w-9 items-center justify-center rounded-lg bg-primary/15 text-primary">
                      <Icon className="h-4 w-4" />
                    </div>
                    {step.done ? (
                      <CheckCircle2 className="h-5 w-5 text-emerald-500" />
                    ) : (
                      <Circle className="h-5 w-5 text-muted-foreground/30" />
                    )}
                  </div>
                  <CardTitle className="pt-2 text-base">
                    {step.num}. {step.title}
                  </CardTitle>
                  <CardDescription className="text-xs leading-relaxed">
                    {step.desc}
                  </CardDescription>
                </CardHeader>
                <CardContent>
                  <Button
                    asChild
                    size="sm"
                    variant={step.done ? "outline" : "default"}
                    className="w-full justify-between"
                  >
                    <Link to={step.to}>
                      <span>{step.btn}</span>
                      <ArrowRight className="h-3.5 w-3.5" />
                    </Link>
                  </Button>
                </CardContent>
              </Card>
            );
          })}
        </div>
      </div>

      {/* Simple Everyday Summary Cards */}
      <div className="grid gap-4 sm:grid-cols-3">
        <Card>
          <CardHeader className="flex flex-row items-center justify-between pb-2">
            <CardDescription>Layanan AI Terpasang</CardDescription>
            <Bot className="h-4 w-4 text-primary" />
          </CardHeader>
          <CardContent>
            <div className="text-2xl font-bold">{activeProviders.length}</div>
            <p className="mt-1 text-xs text-muted-foreground">
              {activeProviders.length === 0
                ? "Belum ada AI terhubung"
                : activeProviders.map((p) => p.name).join(", ")}
            </p>
          </CardContent>
        </Card>

        <Card>
          <CardHeader className="flex flex-row items-center justify-between pb-2">
            <CardDescription>Model Siap Dipakai</CardDescription>
            <Cpu className="h-4 w-4 text-cyan-500" />
          </CardHeader>
          <CardContent>
            <div className="text-2xl font-bold">{activeModels.length}</div>
            <p className="mt-1 text-xs text-muted-foreground">
              Bisa langsung dipakai di Chat AI &amp; aplikasi luar
            </p>
          </CardContent>
        </Card>

        <Card>
          <CardHeader className="flex flex-row items-center justify-between pb-2">
            <CardDescription>Total Pemakaian &amp; Biaya</CardDescription>
            <Sparkles className="h-4 w-4 text-amber-500" />
          </CardHeader>
          <CardContent>
            <div className="flex items-baseline gap-2">
              <span className="text-2xl font-bold">
                {usage?.summary.total_records ?? 0}
              </span>
              <span className="text-xs text-muted-foreground">permintaan</span>
            </div>
            <p className="mt-1 text-xs text-muted-foreground">
              Estimasi tercatat: USD ${totalCostUsd} · Privasi penuh (chat tidak
              disimpan)
            </p>
          </CardContent>
        </Card>
      </div>
    </div>
  );
}
