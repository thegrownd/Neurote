import React, { createContext, useContext, useEffect, useState } from "react";

export type UiMode = "simple" | "pro";
export type ThemeMode = "dark" | "light";

const STORAGE_UI_MODE_KEY = "neuroute_ui_mode";
const STORAGE_THEME_KEY = "neuroute_ui_theme";

interface UiPreferencesContextValue {
  uiMode: UiMode;
  setUiMode: (mode: UiMode) => void;
  toggleUiMode: () => void;
  theme: ThemeMode;
  setTheme: (theme: ThemeMode) => void;
  toggleTheme: () => void;
}

const UiPreferencesContext = createContext<UiPreferencesContextValue | null>(
  null,
);

function readStoredUiMode(): UiMode {
  if (typeof window === "undefined") return "simple";
  try {
    const val = window.localStorage.getItem(STORAGE_UI_MODE_KEY);
    return val === "pro" ? "pro" : "simple";
  } catch {
    return "simple";
  }
}

function readStoredTheme(): ThemeMode {
  if (typeof window === "undefined") return "dark";
  try {
    const val = window.localStorage.getItem(STORAGE_THEME_KEY);
    return val === "light" ? "light" : "dark";
  } catch {
    return "dark";
  }
}

export function UiPreferencesProvider({
  children,
}: {
  children: React.ReactNode;
}) {
  const [uiMode, setUiModeState] = useState<UiMode>(readStoredUiMode);
  const [theme, setThemeState] = useState<ThemeMode>(readStoredTheme);

  useEffect(() => {
    const root = document.documentElement;
    if (theme === "light") {
      root.classList.remove("dark");
      root.classList.add("light");
    } else {
      root.classList.remove("light");
      root.classList.add("dark");
    }
    try {
      window.localStorage.setItem(STORAGE_THEME_KEY, theme);
    } catch {
      // ignore storage restrictions
    }
  }, [theme]);

  const setUiMode = (mode: UiMode) => {
    setUiModeState(mode);
    try {
      window.localStorage.setItem(STORAGE_UI_MODE_KEY, mode);
    } catch {
      // ignore
    }
  };

  const toggleUiMode = () => {
    setUiMode(uiMode === "simple" ? "pro" : "simple");
  };

  const setTheme = (next: ThemeMode) => {
    setThemeState(next);
  };

  const toggleTheme = () => {
    setThemeState((prev) => (prev === "dark" ? "light" : "dark"));
  };

  return (
    <UiPreferencesContext.Provider
      value={{
        uiMode,
        setUiMode,
        toggleUiMode,
        theme,
        setTheme,
        toggleTheme,
      }}
    >
      {children}
    </UiPreferencesContext.Provider>
  );
}

// eslint-disable-next-line react-refresh/only-export-components
export function useUiPreferences(): UiPreferencesContextValue {
  const ctx = useContext(UiPreferencesContext);
  if (!ctx) {
    throw new Error(
      "useUiPreferences must be used inside <UiPreferencesProvider>.",
    );
  }
  return ctx;
}
