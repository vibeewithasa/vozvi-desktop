import { SUPPORTED_LOCALES, type Locale } from "./translations";

export const LOCALE_STORAGE_KEY = "vozvi.ui.locale";

export function isLocale(value: unknown): value is Locale {
  return SUPPORTED_LOCALES.includes(value as Locale);
}

/** Returns the saved locale, or null when nothing valid is stored. */
export function loadLocale(): Locale | null {
  try {
    const value = window.localStorage.getItem(LOCALE_STORAGE_KEY);
    return isLocale(value) ? value : null;
  } catch {
    return null;
  }
}

export function saveLocale(locale: Locale): void {
  try {
    window.localStorage.setItem(LOCALE_STORAGE_KEY, locale);
  } catch {
    // Storage unavailable: the choice still applies for this session.
  }
}