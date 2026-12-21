import React, { useState } from "react";
import { Navigate, useNavigate } from "react-router-dom";
import { useQuery } from "@tanstack/react-query";
import {
  AlertCircle,
  ChevronDown,
  ChevronUp,
  Eye,
  EyeOff,
  Lock,
  Monitor,
  ShieldCheck,
  Sparkles,
} from "lucide-react";
import { useAuth } from "@/lib/auth-context";
import { ApiRequestError, fetchSetupStatus } from "@/lib/api";
import { fetchDesktopInfo } from "@/lib/desktop-api";
import { toFriendlyError } from "@/lib/friendly-errors";
import { FirstRunSetupFormSchema, LoginFormSchema } from "@/lib/schemas";
import { Alert, AlertDescription, AlertTitle } from "@/components/ui/alert";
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

export function LoginPage() {
  const { isAuthenticated, login, setupFirstAdmin, quickEnterDesktop } =
    useAuth();
  const navigate = useNavigate();

  const { data: setupStatus, isLoading: checkingSetup } = useQuery({
    queryKey: ["auth", "setup-status"],
    queryFn: fetchSetupStatus,
    retry: 2,
    staleTime: 0,
  });

  const { data: desktopInfo } = useQuery({
    queryKey: ["desktop", "info"],
    queryFn: fetchDesktopInfo,
    retry: false,
    staleTime: 30_000,
  });

  const [email, setEmail] = useState("");
  const [password, setPassword] = useState("");
  const [showPassword, setShowPassword] = useState(false);
  const [showOptional, setShowOptional] = useState(false);
  const [displayName, setDisplayName] = useState("");
  const [organizationName, setOrganizationName] = useState("My Workspace");
  const [gatewayDisplayName, setGatewayDisplayName] = useState("NEUROUTE");
  const [submitting, setSubmitting] = useState(false);
  const [errorMessage, setErrorMessage] = useState<string | null>(null);
  const [rateLimited, setRateLimited] = useState(false);

  if (isAuthenticated) {
    return <Navigate to="/" replace />;
  }

  const isSetupMode = setupStatus?.setup_required === true;
  const canQuickEnterDesktop =
    desktopInfo?.is_desktop === true &&
    desktopInfo.local_quick_mode_available === true;

  const handleDesktopQuickEnter = async () => {
    setErrorMessage(null);
    setRateLimited(false);
    setSubmitting(true);
    try {
      await quickEnterDesktop();
      navigate("/", { replace: true });
    } catch (err) {
      setErrorMessage(toFriendlyError(err).message);
    } finally {
      setSubmitting(false);
    }
  };

  const inferDisplayName = (rawEmail: string): string => {
    const prefix = rawEmail.split("@")[0]?.trim();
    if (!prefix) return "Admin";
    return prefix.charAt(0).toUpperCase() + prefix.slice(1);
  };

  const handleSubmit = async (event: React.FormEvent) => {
    event.preventDefault();
    setErrorMessage(null);
    setRateLimited(false);

    if (isSetupMode) {
      const resolvedDisplayName =
        displayName.trim() || inferDisplayName(email.trim());

      const parsed = FirstRunSetupFormSchema.safeParse({
        email,
        password,
        display_name: resolvedDisplayName,
        organization_name: organizationName.trim() || undefined,
        gateway_display_name: gatewayDisplayName.trim() || undefined,
      });
      if (!parsed.success) {
        setErrorMessage(
          parsed.error.issues[0]?.message ??
            "Periksa kembali email dan password (minimal 8 karakter).",
        );
        return;
      }

      setSubmitting(true);
      try {
        await setupFirstAdmin(parsed.data);
        navigate("/", { replace: true });
      } catch (err) {
        if (err instanceof ApiRequestError) {
          if (err.status === 429 || err.code === "RATE_LIMITED") {
            setRateLimited(true);
            setErrorMessage(
              "Terlalu banyak percobaan setup. Tunggu sebentar lalu coba lagi.",
            );
          } else {
            setErrorMessage(err.message);
          }
        } else {
          setErrorMessage("Tidak dapat menghubungi server NEUROUTE.");
        }
      } finally {
        setSubmitting(false);
      }
      return;
    }

    const parsed = LoginFormSchema.safeParse({ email, password });
    if (!parsed.success) {
      setErrorMessage(
        parsed.error.issues[0]?.message ?? "Periksa kembali email & password.",
      );
      return;
    }

    setSubmitting(true);
    try {
      await login(parsed.data.email, parsed.data.password);
      navigate("/", { replace: true });
    } catch (err) {
      if (err instanceof ApiRequestError) {
        if (err.status === 429 || err.code === "RATE_LIMITED") {
          setRateLimited(true);
          setErrorMessage(
            "Terlalu banyak percobaan login. Tunggu 1 menit sebelum mencoba lagi.",
          );
        } else {
          setErrorMessage(err.message);
        }
      } else {
        setErrorMessage("Tidak dapat menghubungi server NEUROUTE.");
      }
    } finally {
      setSubmitting(false);
    }
  };

  return (
    <div className="flex min-h-screen items-center justify-center p-4">
      <div className="w-full max-w-md space-y-6">
        <div className="flex flex-col items-center text-center">
          <div className="mb-3 flex h-12 w-12 items-center justify-center rounded-xl bg-primary/15 text-primary ring-1 ring-primary/30">
            <ShieldCheck className="h-6 w-6" />
          </div>
          <h1 className="text-2xl font-bold tracking-tight">NEUROUTE</h1>
          <p className="mt-1 text-sm text-muted-foreground">
            Intelligent AI Model Router &amp; Gateway — Control Plane
          </p>
        </div>

        {canQuickEnterDesktop && (
          <Card className="border-emerald-500/40 bg-gradient-to-br from-emerald-500/10 via-card to-card">
            <CardHeader className="pb-3">
              <CardTitle className="flex items-center gap-2 text-base">
                <Monitor className="h-4 w-4 text-emerald-500" />
                <span>NEUROUTE Desktop — Mode Pribadi</span>
              </CardTitle>
              <CardDescription className="text-xs">
                Langsung masuk ke aplikasi tanpa perlu mengetik login berulang di
                komputer pribadi Anda. Anda tetap bisa menyalakan kunci password
                kapan saja di Preferensi Desktop.
              </CardDescription>
            </CardHeader>
            <CardContent>
              <Button
                type="button"
                className="w-full"
                size="lg"
                disabled={submitting}
                onClick={() => void handleDesktopQuickEnter()}
              >
                <Sparkles className="h-4 w-4" />
                {submitting
                  ? "Menyiapkan ruang kerja lokal..."
                  : "Mulai Cepat (Masuk Langsung)"}
              </Button>
            </CardContent>
          </Card>
        )}

        <Card className={isSetupMode ? "border-primary/40" : undefined}>
          <CardHeader>
            <CardTitle className="flex items-center gap-2">
              {isSetupMode ? (
                <>
                  <Sparkles className="h-4 w-4 text-primary" />
                  <span>Buat Akun Admin Pertama</span>
                </>
              ) : (
                <span>Masuk ke NEUROUTE</span>
              )}
            </CardTitle>
            <CardDescription>
              {isSetupMode
                ? "Cukup masukkan email dan password Anda untuk langsung membuat akun System Administrator dan masuk ke aplikasi."
                : "Masuk dengan akun admin/tim Anda. Sesi dilindungi HttpOnly cookie, CSRF token, dan RBAC backend."}
            </CardDescription>
          </CardHeader>
          <CardContent>
            <form onSubmit={handleSubmit} className="space-y-4">
              {errorMessage && (
                <Alert variant={rateLimited ? "warning" : "destructive"}>
                  <AlertCircle className="h-4 w-4" />
                  <AlertTitle>
                    {rateLimited
                      ? "Terlalu Banyak Percobaan"
                      : isSetupMode
                        ? "Gagal Membuat Akun Admin"
                        : "Login Gagal"}
                  </AlertTitle>
                  <AlertDescription>{errorMessage}</AlertDescription>
                </Alert>
              )}

              <div className="space-y-1.5">
                <Label htmlFor="login-email">Email</Label>
                <Input
                  id="login-email"
                  type="email"
                  autoComplete="email"
                  autoFocus
                  placeholder="nama@email.com"
                  value={email}
                  onChange={(e) => setEmail(e.target.value)}
                  disabled={submitting || checkingSetup}
                  required
                />
              </div>

              <div className="space-y-1.5">
                <Label htmlFor="login-password">
                  {isSetupMode ? "Password (minimal 8 karakter)" : "Password"}
                </Label>
                <div className="relative">
                  <Input
                    id="login-password"
                    type={showPassword ? "text" : "password"}
                    autoComplete={isSetupMode ? "new-password" : "current-password"}
                    placeholder={
                      isSetupMode ? "Minimal 8 karakter..." : "••••••••••••"
                    }
                    className="pr-10"
                    value={password}
                    onChange={(e) => setPassword(e.target.value)}
                    disabled={submitting || checkingSetup}
                    required
                  />
                  <button
                    type="button"
                    aria-label={
                      showPassword ? "Sembunyikan password" : "Lihat password"
                    }
                    onClick={() => setShowPassword((prev) => !prev)}
                    className="absolute right-2.5 top-2.5 text-muted-foreground hover:text-foreground"
                  >
                    {showPassword ? (
                      <EyeOff className="h-4 w-4" />
                    ) : (
                      <Eye className="h-4 w-4" />
                    )}
                  </button>
                </div>
              </div>

              {isSetupMode && (
                <div className="rounded-md border border-border/70 bg-muted/20 p-2.5">
                  <button
                    type="button"
                    onClick={() => setShowOptional((prev) => !prev)}
                    className="flex w-full items-center justify-between text-xs font-medium text-muted-foreground hover:text-foreground"
                  >
                    <span>Kustomisasi Nama &amp; Workspace (Opsional)</span>
                    {showOptional ? (
                      <ChevronUp className="h-3.5 w-3.5" />
                    ) : (
                      <ChevronDown className="h-3.5 w-3.5" />
                    )}
                  </button>
                  {showOptional && (
                    <div className="mt-3 space-y-3">
                      <div className="space-y-1">
                        <Label htmlFor="setup-display-name" className="text-xs">
                          Nama Tampilan Admin
                        </Label>
                        <Input
                          id="setup-display-name"
                          value={displayName}
                          onChange={(e) => setDisplayName(e.target.value)}
                          placeholder="Otomatis dari email jika kosong"
                          disabled={submitting}
                        />
                      </div>
                      <div className="grid gap-3 sm:grid-cols-2">
                        <div className="space-y-1">
                          <Label htmlFor="setup-org-name" className="text-xs">
                            Nama Workspace
                          </Label>
                          <Input
                            id="setup-org-name"
                            value={organizationName}
                            onChange={(e) => setOrganizationName(e.target.value)}
                            placeholder="My Workspace"
                            disabled={submitting}
                          />
                        </div>
                        <div className="space-y-1">
                          <Label htmlFor="setup-gw-name" className="text-xs">
                            Nama Gateway
                          </Label>
                          <Input
                            id="setup-gw-name"
                            value={gatewayDisplayName}
                            onChange={(e) =>
                              setGatewayDisplayName(e.target.value)
                            }
                            placeholder="NEUROUTE"
                            disabled={submitting}
                          />
                        </div>
                      </div>
                    </div>
                  )}
                </div>
              )}

              <Button
                type="submit"
                className="w-full"
                disabled={submitting || checkingSetup}
              >
                {isSetupMode ? (
                  <Sparkles className="h-4 w-4" />
                ) : (
                  <Lock className="h-4 w-4" />
                )}
                {checkingSetup
                  ? "Memeriksa status aplikasi..."
                  : submitting
                    ? isSetupMode
                      ? "Membuat akun admin & masuk..."
                      : "Memverifikasi sesi..."
                    : isSetupMode
                      ? "Buat Akun Admin & Masuk"
                      : "Masuk"}
              </Button>
            </form>
          </CardContent>
        </Card>

        <p className="text-center text-xs text-muted-foreground">
          {isSetupMode
            ? "Setup awal ini hanya berjalan sekali dan otomatis terkunci setelah akun admin dibuat."
            : "Untuk menambah akun admin atau anggota tim baru, masuk lalu buka menu Team & Workspaces."}
        </p>
      </div>
    </div>
  );
}
