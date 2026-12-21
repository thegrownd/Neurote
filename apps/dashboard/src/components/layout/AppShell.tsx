import React, { useState } from "react";
import { NavLink, Outlet } from "react-router-dom";
import { useQuery } from "@tanstack/react-query";
import {
  Activity,
  BarChart3,
  Cpu,
  GitBranch,
  KeyRound,
  LogOut,
  Menu,
  MessageSquare,
  ScrollText,
  Server,
  ShieldCheck,
  SlidersHorizontal,
  Users,
  X,
} from "lucide-react";
import { fetchRuntimeSettings } from "@/lib/api";
import { useAuth } from "@/lib/auth-context";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { cn } from "@/lib/utils";

interface NavItem {
  to: string;
  label: string;
  icon: React.ComponentType<{ className?: string }>;
  requiredPermission?: string;
}

const NAV_ITEMS: NavItem[] = [
  { to: "/", label: "Monitoring", icon: Activity },
  {
    to: "/playground",
    label: "Live Playground",
    icon: MessageSquare,
    requiredPermission: "playground:use",
  },
  { to: "/providers", label: "Providers", icon: Server, requiredPermission: "providers:read" },
  { to: "/models", label: "Models & Pricing", icon: Cpu, requiredPermission: "models:read" },
  {
    to: "/routing-policies",
    label: "Routing Policies",
    icon: GitBranch,
    requiredPermission: "routing_policies:read",
  },
  { to: "/api-keys", label: "Virtual API Keys", icon: KeyRound, requiredPermission: "api_keys:read" },
  { to: "/usage", label: "Usage & Cost", icon: BarChart3, requiredPermission: "usage:read" },
  { to: "/logs", label: "Request & Audit Logs", icon: ScrollText },
  { to: "/team", label: "Team & Workspaces", icon: Users, requiredPermission: "organizations:read" },
  { to: "/settings", label: "Runtime Settings", icon: SlidersHorizontal, requiredPermission: "settings:read" },
];

const ROLE_LABELS: Record<string, string> = {
  system_admin: "System Admin",
  org_admin: "Org Admin",
  developer: "Developer",
  viewer: "Viewer",
  anonymous_api_client: "Anonymous",
};

export function AppShell() {
  const { principal, hasPermission, logout } = useAuth();
  const [mobileOpen, setMobileOpen] = useState(false);

  const { data: runtimeSettings } = useQuery({
    queryKey: ["admin", "settings"],
    queryFn: fetchRuntimeSettings,
    enabled: hasPermission("settings:read"),
    staleTime: 30_000,
  });

  const brandName = runtimeSettings?.gateway_display_name || "NEUROUTE";

  const visibleItems = NAV_ITEMS.filter(
    (item) => !item.requiredPermission || hasPermission(item.requiredPermission),
  );

  const sidebarContent = (
    <div className="flex h-full flex-col">
      <div className="flex items-center gap-2.5 border-b border-border/70 px-5 py-4">
        <div className="flex h-8 w-8 items-center justify-center rounded-lg bg-primary/15 text-primary ring-1 ring-primary/30">
          <ShieldCheck className="h-4 w-4" />
        </div>
        <div>
          <div className="text-sm font-bold tracking-wide text-foreground">
            {brandName}
          </div>
          <div className="text-[11px] text-muted-foreground">
            AI Model Router &amp; Gateway
          </div>
        </div>
      </div>

      <nav className="flex-1 space-y-1 px-3 py-4">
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
                  "flex items-center gap-3 rounded-md px-3 py-2 text-sm font-medium transition-colors",
                  isActive
                    ? "bg-primary/15 text-primary ring-1 ring-primary/25"
                    : "text-muted-foreground hover:bg-accent/70 hover:text-foreground",
                )
              }
            >
              <Icon className="h-4 w-4 shrink-0" />
              <span>{item.label}</span>
            </NavLink>
          );
        })}
      </nav>

      <div className="border-t border-border/70 p-4">
        <div className="mb-3 space-y-1.5 rounded-md bg-muted/40 p-3">
          <div className="truncate text-xs font-medium text-foreground">
            {principal?.actor_email ?? "Authenticated Session"}
          </div>
          <div className="flex items-center justify-between gap-2">
            <Badge variant="info" className="text-[10px]">
              {principal ? (ROLE_LABELS[principal.role] ?? principal.role) : "—"}
            </Badge>
            <span className="font-mono text-[10px] text-muted-foreground">
              RBAC Enforced
            </span>
          </div>
        </div>
        <Button
          variant="outline"
          size="sm"
          className="w-full justify-start"
          onClick={() => {
            void logout();
          }}
        >
          <LogOut className="h-3.5 w-3.5" />
          Sign Out
        </Button>
      </div>
    </div>
  );

  return (
    <div className="flex min-h-screen">
      {/* Desktop Sidebar */}
      <aside className="hidden w-64 shrink-0 border-r border-border/70 bg-card/70 backdrop-blur-md lg:block">
        <div className="sticky top-0 h-screen">{sidebarContent}</div>
      </aside>

      {/* Mobile Drawer */}
      {mobileOpen && (
        <div className="fixed inset-0 z-50 flex lg:hidden">
          <div
            className="fixed inset-0 bg-black/70"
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
        <header className="sticky top-0 z-30 flex items-center justify-between border-b border-border/70 bg-background/80 px-4 py-3 backdrop-blur-md lg:hidden">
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
          <Badge variant="info" className="text-[10px]">
            {principal ? (ROLE_LABELS[principal.role] ?? principal.role) : ""}
          </Badge>
        </header>

        <main className="mx-auto w-full max-w-7xl flex-1 p-4 sm:p-6 lg:p-8">
          <Outlet />
        </main>
      </div>
    </div>
  );
}
