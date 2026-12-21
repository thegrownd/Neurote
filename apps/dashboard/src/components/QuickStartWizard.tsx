import { Link } from "react-router-dom";
import {
  ArrowRight,
  CheckCircle2,
  Circle,
  Cpu,
  KeyRound,
  MessageSquare,
  Server,
  Sparkles,
} from "lucide-react";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import {
  Card,
  CardContent,
  CardDescription,
  CardHeader,
  CardTitle,
} from "@/components/ui/card";

interface QuickStartWizardProps {
  providerCount: number;
  modelCount: number;
  apiKeyCount: number;
  requestCount: number;
}

export function QuickStartWizard({
  providerCount,
  modelCount,
  apiKeyCount,
  requestCount,
}: QuickStartWizardProps) {
  const steps = [
    {
      number: 1,
      title: "Tempel API Key Provider",
      description:
        "Pilih preset OpenAI, Anthropic, Gemini, Groq, DeepSeek, atau Ollama lokal — tinggal tempel API key & klik Simpan.",
      done: providerCount > 0,
      to: "/providers",
      cta: providerCount > 0 ? `${providerCount} Provider Aktif` : "Hubungkan Provider",
      icon: Server,
    },
    {
      number: 2,
      title: "Auto-Discover & Impor Model",
      description:
        "Tarik daftar model langsung dari provider atau pilih dari katalog preset lengkap dengan harga referensi.",
      done: modelCount > 0,
      to: "/models",
      cta: modelCount > 0 ? `${modelCount} Model Terdaftar` : "Impor Model",
      icon: Cpu,
    },
    {
      number: 3,
      title: "Buat Virtual API Key & Ambil Kode",
      description:
        "Terbitkan key aplikasi aman dan salin potongan kode .env / JS / Python / cURL siap tempel.",
      done: apiKeyCount > 0,
      to: "/api-keys",
      cta: apiKeyCount > 0 ? `${apiKeyCount} Key Aktif` : "Buat Virtual Key",
      icon: KeyRound,
    },
    {
      number: 4,
      title: "Uji Coba di Live Playground",
      description:
        "Kirim prompt langsung dari aplikasi untuk melihat streaming SSE, provider terpilih, latensi, dan token.",
      done: requestCount > 0,
      to: "/playground",
      cta: "Buka Playground",
      icon: MessageSquare,
    },
  ];

  const completedCount = steps.filter((s) => s.done).length;
  const allDone = completedCount === steps.length;

  return (
    <Card className="border-primary/30 bg-gradient-to-br from-primary/5 via-card to-card">
      <CardHeader className="pb-3">
        <div className="flex flex-wrap items-center justify-between gap-2">
          <div className="flex items-center gap-2">
            <Sparkles className="h-4 w-4 text-primary" />
            <CardTitle className="text-base">
              {allDone
                ? "NEUROUTE Siap Digunakan!"
                : "Panduan Cepat Plug-and-Play (4 Langkah)"}
            </CardTitle>
          </div>
          <Badge variant={allDone ? "success" : "info"}>
            {completedCount} / {steps.length} Selesai
          </Badge>
        </div>
        <CardDescription>
          Tidak perlu mengedit kode atau file konfigurasi secara manual — semua
          pengaturan provider, model, routing, dan kunci API dikelola langsung
          dari aplikasi ini.
        </CardDescription>
      </CardHeader>
      <CardContent>
        <div className="grid gap-3 md:grid-cols-2 lg:grid-cols-4">
          {steps.map((step) => {
            const Icon = step.icon;
            return (
              <div
                key={step.number}
                className="flex flex-col justify-between rounded-lg border border-border/70 bg-background/70 p-3.5"
              >
                <div className="space-y-2">
                  <div className="flex items-center justify-between">
                    <div className="flex items-center gap-1.5 text-xs font-semibold text-muted-foreground">
                      <Icon className="h-3.5 w-3.5 text-primary" />
                      <span>Langkah {step.number}</span>
                    </div>
                    {step.done ? (
                      <CheckCircle2 className="h-4 w-4 text-emerald-400" />
                    ) : (
                      <Circle className="h-4 w-4 text-muted-foreground/40" />
                    )}
                  </div>
                  <div className="text-sm font-semibold">{step.title}</div>
                  <p className="text-xs leading-relaxed text-muted-foreground">
                    {step.description}
                  </p>
                </div>

                <Button
                  asChild
                  size="sm"
                  variant={step.done ? "outline" : "default"}
                  className="mt-3 w-full justify-between text-xs"
                >
                  <Link to={step.to}>
                    <span>{step.cta}</span>
                    <ArrowRight className="h-3.5 w-3.5" />
                  </Link>
                </Button>
              </div>
            );
          })}
        </div>
      </CardContent>
    </Card>
  );
}
