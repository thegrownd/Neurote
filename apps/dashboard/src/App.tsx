import React from "react";
import { BrowserRouter, Navigate, Route, Routes } from "react-router-dom";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { AuthProvider, useAuth } from "@/lib/auth-context";
import { ChatSessionProvider } from "@/lib/chat-context";
import { UiPreferencesProvider, useUiPreferences } from "@/lib/ui-preferences";
import { AppShell } from "@/components/layout/AppShell";
import { LoginPage } from "@/pages/LoginPage";
import { MonitoringPage } from "@/pages/MonitoringPage";
import { ProvidersPage } from "@/pages/ProvidersPage";
import { ModelsPage } from "@/pages/ModelsPage";
import { RoutingPoliciesPage } from "@/pages/RoutingPoliciesPage";
import { ApiKeysPage } from "@/pages/ApiKeysPage";
import { UsagePage } from "@/pages/UsagePage";
import { LogsPage } from "@/pages/LogsPage";
import { PlaygroundPage } from "@/pages/PlaygroundPage";
import { SettingsPage } from "@/pages/SettingsPage";
import { TeamPage } from "@/pages/TeamPage";
import { SimpleHomePage } from "@/pages/simple/SimpleHomePage";
import { SimpleConnectAiPage } from "@/pages/simple/SimpleConnectAiPage";
import { SimpleRoutingPage } from "@/pages/simple/SimpleRoutingPage";
import { SimpleAppsPage } from "@/pages/simple/SimpleAppsPage";

const queryClient = new QueryClient({
  defaultOptions: {
    queries: {
      retry: 1,
      refetchOnWindowFocus: false,
    },
  },
});

function RequireAuth({ children }: { children: React.ReactNode }) {
  const { isAuthenticated, isLoading } = useAuth();

  if (isLoading) {
    return (
      <div className="flex min-h-screen items-center justify-center text-sm text-muted-foreground">
        Memuat ruang kerja NEUROUTE...
      </div>
    );
  }

  if (!isAuthenticated) {
    return <Navigate to="/login" replace />;
  }

  return <>{children}</>;
}

function HomeRouteSwitch() {
  const { uiMode } = useUiPreferences();
  return uiMode === "simple" ? <SimpleHomePage /> : <MonitoringPage />;
}

export function App() {
  return (
    <QueryClientProvider client={queryClient}>
      <UiPreferencesProvider>
        <AuthProvider>
          <ChatSessionProvider>
            <BrowserRouter>
            <Routes>
              <Route path="/login" element={<LoginPage />} />
              <Route
                path="/"
                element={
                  <RequireAuth>
                    <AppShell />
                  </RequireAuth>
                }
              >
                <Route index element={<HomeRouteSwitch />} />
                {/* Simple Mode Friendly Routes */}
                <Route path="pasang-ai" element={<SimpleConnectAiPage />} />
                <Route path="atur-pintar" element={<SimpleRoutingPage />} />
                <Route path="aplikasi" element={<SimpleAppsPage />} />
                {/* Shared & Pro Control Plane Routes */}
                <Route path="monitoring" element={<MonitoringPage />} />
                <Route path="playground" element={<PlaygroundPage />} />
                <Route path="providers" element={<ProvidersPage />} />
                <Route path="models" element={<ModelsPage />} />
                <Route path="routing-policies" element={<RoutingPoliciesPage />} />
                <Route path="api-keys" element={<ApiKeysPage />} />
                <Route path="usage" element={<UsagePage />} />
                <Route path="logs" element={<LogsPage />} />
                <Route path="team" element={<TeamPage />} />
                <Route path="settings" element={<SettingsPage />} />
              </Route>
              <Route path="*" element={<Navigate to="/" replace />} />
            </Routes>
            </BrowserRouter>
          </ChatSessionProvider>
        </AuthProvider>
      </UiPreferencesProvider>
    </QueryClientProvider>
  );
}

export default App;
