export const SUPPORTED_LOCALES = ["en", "es"] as const;
export type Locale = (typeof SUPPORTED_LOCALES)[number];

export const DEFAULT_LOCALE: Locale = "en";

/** Native name of each locale, shown in the language controls. */
export const LOCALE_NAMES: Record<Locale, string> = {
  en: "English",
  es: "Español",
};

const en = {
  chooseLanguage: "Choose your language",
  languageGroupLabel: "Interface language",
  loading: "Loading…",
  statusReady: "Application ready: {name} v{version}",
  statusError: "The application could not load its status.",
} as const;

export type MessageKey = keyof typeof en;
export type Messages = Record<MessageKey, string>;

const es: Messages = {
  chooseLanguage: "Elige tu idioma",
  languageGroupLabel: "Idioma de la interfaz",
  loading: "Cargando…",
  statusReady: "Aplicación lista: {name} v{version}",
  statusError: "La aplicación no pudo cargar su estado.",
};

export const MESSAGES: Record<Locale, Messages> = { en, es };