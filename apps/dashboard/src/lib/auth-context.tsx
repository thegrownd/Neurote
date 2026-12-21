import React, { createContext, useContext } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import {
  ApiRequestError,
  completeFirstRunSetup,
  fetchMe,
  loginWithPassword,
  logoutSession,
  setCsrfToken,
  type FirstRunSetupPayload,
} from "./api";
import { desktopQuickEnter } from "./desktop-api";
import type { MeResponse } from "./schemas";

interface AuthContextValue {
  principal: MeResponse | null;
  isLoading: boolean;
  isAuthenticated: boolean;
  hasPermission: (permission: string) => boolean;
  login: (email: string, password: string) => Promise<void>;
  setupFirstAdmin: (payload: FirstRunSetupPayload) => Promise<void>;
  quickEnterDesktop: () => Promise<void>;
  logout: () => Promise<void>;
}

const AuthContext = createContext<AuthContextValue | null>(null);

export const AUTH_QUERY_KEY = ["auth", "me"] as const;

export function AuthProvider({ children }: { children: React.ReactNode }) {
  const queryClient = useQueryClient();

  const { data, isLoading } = useQuery({
    queryKey: AUTH_QUERY_KEY,
    queryFn: async () => {
      try {
        return await fetchMe();
      } catch (err) {
        if (err instanceof ApiRequestError && err.status === 401) {
          setCsrfToken(null);
          return null;
        }
        throw err;
      }
    },
    retry: false,
    staleTime: 60_000,
  });

  const principal = data ?? null;

  const hasPermission = (permission: string): boolean => {
    if (!principal) return false;
    return principal.permissions.includes(permission);
  };

  const login = async (email: string, password: string): Promise<void> => {
    await loginWithPassword(email, password);
    await queryClient.invalidateQueries({ queryKey: AUTH_QUERY_KEY });
    await queryClient.refetchQueries({ queryKey: AUTH_QUERY_KEY });
  };

  const setupFirstAdmin = async (
    payload: FirstRunSetupPayload,
  ): Promise<void> => {
    await completeFirstRunSetup(payload);
    await queryClient.invalidateQueries({ queryKey: AUTH_QUERY_KEY });
    await queryClient.refetchQueries({ queryKey: AUTH_QUERY_KEY });
  };

  const quickEnterDesktop = async (): Promise<void> => {
    await desktopQuickEnter();
    await queryClient.invalidateQueries({ queryKey: AUTH_QUERY_KEY });
    await queryClient.refetchQueries({ queryKey: AUTH_QUERY_KEY });
  };

  const logout = async (): Promise<void> => {
    try {
      await logoutSession();
    } finally {
      setCsrfToken(null);
      queryClient.clear();
      queryClient.setQueryData(AUTH_QUERY_KEY, null);
    }
  };

  return (
    <AuthContext.Provider
      value={{
        principal,
        isLoading,
        isAuthenticated: principal !== null,
        hasPermission,
        login,
        setupFirstAdmin,
        quickEnterDesktop,
        logout,
      }}
    >
      {children}
    </AuthContext.Provider>
  );
}

// eslint-disable-next-line react-refresh/only-export-components
export function useAuth(): AuthContextValue {
  const ctx = useContext(AuthContext);
  if (!ctx) {
    throw new Error("useAuth must be used inside <AuthProvider>.");
  }
  return ctx;
}
