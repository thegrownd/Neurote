import React, { useState } from "react";
import { NavLink, Outlet } from "react-router-dom";
import { useQuery } from "@tanstack/react-query";
import {
  Activity,
  BarChart3,
  Bot,
  Cpu,
  GitBranch,
  Home,
  KeyRound,
  LogOut,
  Menu,
  MessageSquare,
  Monitor,
  Moon,
  Plug,
  ScrollText,
  Server,
  ShieldCheck,
  SlidersHorizontal,
  Sparkles,
  Sun,
  Users,
  Wand2,
  X,
} from "lucide-react";
import { fetchRuntimeSettings } from "@/lib/api";
import { useAuth } from "@/lib/auth-context";
import { useChatSession } from "@/lib/chat-context";
import { fetchDesktopInfo } from "@/lib/desktop-api";
import { useUiPreferences } from "@/lib/ui-preferences";
import { DesktopSettingsDialog } from "@/components/DesktopSettingsDialog";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { cn } from "@/lib/utils";

interface NavItem {
  to: string;
  label: string;
  icon: React.ComponentType<{ className?: string }>;
  requiredPermission?: string;
}

const SIMPLE_NAV_ITEMS: NavItem[] = [
  { to: "/", label: "Beranda", icon: Home },
  {
    to: "/playground",
    label: "Chat AI",
    icon: MessageSquare,
    requiredPermission: "playground:use",
  },
  {
    to: "/pasang-ai",
    label: "Pasang AI",
    icon: Bot,
    requiredPermission: "providers:read",
  },
  {
    to: "/atur-pintar",
    label: "Atur Pintar",
    icon: Wand2,
    requiredPermission: "routing_policies:read",
  },
  {
    to: "/aplikasi",
    label: "Hubungkan Aplikasi",
    icon: Plug,
    requiredPermission: "api_keys:read",
  },
];

const PRO_NAV_ITEMS: NavItem[] = [
  { to: "/", label: "Monitoring", icon: Activity },
  {
    to: "/playground",
    label: "Live Playground",
    icon: MessageSquare,
    requiredPermission: "playground:use",
  },
  {
    to: "/providers",
    label: "Providers",
    icon: Server,
    requiredPermission: "providers:read",
  },
  {
    to: "/models",
    label: "Models & Pricing",
    icon: Cpu,
    requiredPermission: "models:read",
  },
  {
    to: "/routing-policies",
    label: "Routing Policies",
    icon: GitBranch,
    requiredPermission: "routing_policies:read",
  },
  {
    to: "/api-keys",
    label: "Virtual API Keys",
    icon: KeyRound,
    requiredPermission: "api_keys:read",
  },
  {
    to: "/usage",
    label: "Usage & Cost",
    icon: BarChart3,
    requiredPermission: "usage:read",
  },
  { to: "/logs", label: "Request & Audit Logs", icon: ScrollText },
  {
    to: "/team",
    label: "Team & Workspaces",
    icon: Users,
    requiredPermission: "organizations:read",
  },
  {
    to: "/settings",
    label: "Runtime Settings",
    icon: SlidersHorizontal,
    requiredPermission: "settings:read",
  },
];

const ROLE_LABELS: Record<string, string> = {
  system_admin: "Admin",
  org_admin: "Org Admin",
  developer: "Developer",
  viewer: "Viewer",
  anonymous_api_client: "Anonymous",
};

export function AppShell() {
  const { principal, hasPermission, logout } = useAuth();
  const { isSending: chatIsSending, pendingApproval: chatPendingApproval } =
    useChatSession();
  const { uiMode, toggleUiMode, theme, toggleTheme } = useUiPreferences();
  const [mobileOpen, setMobileOpen] = useState(false);
  const [desktopModalOpen, setDesktopModalOpen] = useState(false);

  const { data: runtimeSettings } = useQuery({
    queryKey: ["admin", "settings"],
    queryFn: fetchRuntimeSettings,
    enabled: hasPermission("settings:read"),
    staleTime: 30_000,
  });

  const { data: desktopInfo } = useQuery({
    queryKey: ["desktop", "info"],
    queryFn: fetchDesktopInfo,
    staleTime: 60_000,
  });

  const brandName = runtimeSettings?.gateway_display_name || "NEUROUTE";
  const sourceItems = uiMode === "simple" ? SIMPLE_NAV_ITEMS : PRO_NAV_ITEMS;
  const visibleItems = sourceItems.filter(
    (item) => !item.requiredPermission || hasPermission(item.requiredPermission),
  );

  const sidebarContent = (
    <div className="flex h-full flex-col">
      {/* Brand Header */}
      <div className="flex items-center justify-between gap-2 border-b border-border/70 px-5 py-4">
        <div className="flex items-center gap-2.5">
          <div className="flex h-9 w-9 items-center justify-center rounded-xl bg-primary/15 text-primary ring-1 ring-primary/30">
            <ShieldCheck className="h-5 w-5" />
          </div>
          <div className="min-w-0">
            <div className="truncate text-sm font-bold tracking-wide text-foreground">
              {brandName}
            </div>
            <div className="flex items-center gap-1.5 text-[11px] text-muted-foreground">
              <span className="h-1.5 w-1.5 rounded-full bg-emerald-500" />
              <span>
                {desktopInfo?.is_desktop ? "Desktop Aktif" : "AI Router Aktif"}
              </span>
            </div>
          </div>
        </div>
      </div>

      {/* Mode Switch Pill */}
      <div className="px-3 pt-3">
        <button
          type="button"
          onClick={toggleUiMode}
          className="flex w-full items-center justify-between rounded-lg border border-border/70 bg-muted/40 px-3 py-2 text-xs transition-colors hover:border-primary/50 hover:bg-accent/60"
        >
          <span className="flex items-center gap-2 font-medium">
            <Sparkles className="h-3.5 w-3.5 text-primary" />
            {uiMode === "simple" ? "Mode Sederhana" : "Mode Pro / Admin"}
          </span>
          <Badge variant={uiMode === "simple" ? "info" : "secondary"} className="text-[10px]">
            {uiMode === "simple" ? "Ganti Pro" : "Ganti Mudah"}
          </Badge>
        </button>
      </div>

      {/* Navigation Links */}
      <nav className="flex-1 space-y-1 overflow-y-auto px-3 py-3">
        {visibleItems.map((item) => {
          const Icon = item.icon;
          return (
            <NavLink
              key={item.to}
              to={item.to}
              end={item.to === "/"}
              onClick={() => setMobileOpen(false)}
              className={({ isActive }) =>
                cn(
                  "flex items-center gap-3 rounded-lg px-3 py-2.5 text-sm font-medium transition-colors",
                  isActive
                    ? "bg-primary/15 text-primary ring-1 ring-primary/25"
                    : "text-muted-foreground hover:bg-accent/70 hover:text-foreground",
                )
              }
            >
              <Icon className="h-4 w-4 shrink-0" />
              <span className="flex-1">{item.label}</span>
              {item.to === "/playground" && chatPendingApproval && (
                <Badge
                  variant="warning"
                  className="animate-pulse px-1.5 py-0 text-[10px]"
                >
                  Izin
                </Badge>
              )}
              {item.to === "/playground" &&
                !chatPendingApproval &&
                chatIsSending && (
                  <span
                    className="h-2 w-2 animate-pulse rounded-full bg-emerald-500"
                    title="AI sedang bekerja..."
                  />
                )}
            </NavLink>
          );
        })}
      </nav>

      {/* Bottom Controls: Theme, Desktop Settings, Profile, Logout */}
      <div className="space-y-2 border-t border-border/70 p-3.5">
        <div className="flex gap-1.5">
          <Button
            variant="outline"
            size="sm"
            className="flex-1 justify-start text-xs"
            onClick={toggleTheme}
          >
            {theme === "dark" ? (
              <>
                <Sun className="h-3.5 w-3.5 text-amber-400" />
                Tema Terang
              </>
            ) : (
              <>
                <Moon className="h-3.5 w-3.5 text-indigo-500" />
                Tema Gelap
              </>
            )}
          </Button>
          {desktopInfo?.is_desktop && (
            <Button
              variant="outline"
              size="sm"
              className="px-2.5 text-xs"
              title="Preferensi Desktop"
              onClick={() => setDesktopModalOpen(true)}
            >
              <Monitor className="h-3.5 w-3.5 text-primary" />
            </Button>
          )}
        </div>

        <div className="space-y-1 rounded-lg bg-muted/40 px-3 py-2">
          <div className="truncate text-xs font-medium text-foreground">
            {principal?.actor_email ?? "Sesi Lokal Aktif"}
          </div>
          <div className="flex items-center justify-between gap-2">
            <Badge variant="info" className="text-[10px]">
              {principal
                ? (ROLE_LABELS[principal.role] ?? principal.role)
                : "—"}
            </Badge>
            <button
              type="button"
              onClick={() => void logout()}
              className="inline-flex items-center gap-1 text-[11px] text-muted-foreground hover:text-destructive"
            >
              <LogOut className="h-3 w-3" />
              Keluar
            </button>
          </div>
        </div>
      </div>
    </div>
  );

  return (
    <div className="flex min-h-screen">
      {/* Desktop Sidebar */}
      <aside className="hidden w-64 shrink-0 border-r border-border/70 bg-card/80 backdrop-blur-md lg:block">
        <div className="sticky top-0 h-screen">{sidebarContent}</div>
      </aside>

      {/* Mobile Drawer */}
      {mobileOpen && (
        <div className="fixed inset-0 z-50 flex lg:hidden">
          <div
            className="fixed inset-0 bg-black/60"
            onClick={() => setMobileOpen(false)}
          />
          <aside className="relative z-10 w-64 border-r border-border bg-card">
            <button
              type="button"
              onClick={() => setMobileOpen(false)}
              className="absolute right-3 top-3 rounded p-1 text-muted-foreground hover:text-foreground"
            >
              <X className="h-4 w-4" />
            </button>
            {sidebarContent}
          </aside>
        </div>
      )}

      {/* Main Content */}
      <div className="flex min-w-0 flex-1 flex-col">
        <header className="sticky top-0 z-30 flex items-center justify-between border-b border-border/70 bg-background/85 px-4 py-3 backdrop-blur-md lg:hidden">
          <div className="flex items-center gap-2">
            <Button
              variant="ghost"
              size="icon"
              onClick={() => setMobileOpen(true)}
            >
              <Menu className="h-5 w-5" />
            </Button>
            <span className="text-sm font-bold tracking-wide">{brandName}</span>
          </div>
          <div className="flex items-center gap-1.5">
            <Button variant="ghost" size="icon" onClick={toggleTheme}>
              {theme === "dark" ? (
                <Sun className="h-4 w-4 text-amber-400" />
              ) : (
                <Moon className="h-4 w-4 text-indigo-500" />
              )}
            </Button>
            <Button variant="outline" size="sm" className="h-7 text-xs" onClick={toggleUiMode}>
              {uiMode === "simple" ? "Pro" : "Mudah"}
            </Button>
          </div>
        </header>

        <main className="mx-auto w-full max-w-7xl flex-1 p-4 sm:p-6 lg:p-8">
          <Outlet />
        </main>
      </div>

      {desktopInfo?.is_desktop && (
        <DesktopSettingsDialog
          open={desktopModalOpen}
          onOpenChange={setDesktopModalOpen}
          desktopInfo={desktopInfo}
        />
      )}
    </div>
  );
}
