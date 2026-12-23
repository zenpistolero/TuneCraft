export type Theme = "system" | "light" | "dark";

export function normalizeTheme(value: unknown): Theme {
  return value === "light" || value === "dark" ? value : "system";
}

/** Applies the theme immediately and remembers it so the next launch does not flash. */
export function applyTheme(theme: Theme) {
  const next = normalizeTheme(theme);
  document.documentElement.setAttribute("data-theme", next);
  try {
    localStorage.setItem("tc.theme", next);
  } catch {
    /* private mode */
  }
}

export function nextTheme(theme: Theme): Theme {
  return theme === "system" ? "light" : theme === "light" ? "dark" : "system";
}

export function themeLabel(theme: Theme): string {
  return theme === "system" ? "System theme" : theme === "light" ? "Light theme" : "Dark theme";
}
