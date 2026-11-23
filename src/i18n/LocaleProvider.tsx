import {
  createContext,
  useCallback,
  useContext,
  useEffect,
  useMemo,
  useState,
  type ReactNode,
} from "react";
import { loadLocale, saveLocale } from "./storage";
import {
  DEFAULT_LOCALE,
  MESSAGES,
  type Locale,
  type MessageKey,
} from "./translations";

type Params = Record<string, string | number>;

type LocaleContextValue = {
  /** The saved locale, or null until the user has chosen one. */
  locale: Locale | null;
  setLocale: (locale: Locale) => void;
  t: (key: MessageKey, params?: Params) => string;
};

const LocaleContext = createContext<LocaleContextValue | null>(null);

export function LocaleProvider({ children }: { children: ReactNode }) {
  const [locale, setLocaleState] = useState<Locale | null>(loadLocale);
  const active = locale ?? DEFAULT_LOCALE;

  useEffect(() => {
    document.documentElement.lang = active;
  }, [active]);

  const setLocale = useCallback((next: Locale) => {
    saveLocale(next);
    setLocaleState(next);
  }, []);

  const value = useMemo<LocaleContextValue>(() => {
    const t = (key: MessageKey, params: Params = {}) => {
      const template = MESSAGES[active][key] || MESSAGES[DEFAULT_LOCALE][key];
      return template.replace(/\{(\w+)\}/g, (_, name: string) =>
        String(params[name] ?? `{${name}}`),
      );
    };
    return { locale, setLocale, t };
  }, [active, locale, setLocale]);

  return (
    <LocaleContext.Provider value={value}>{children}</LocaleContext.Provider>
  );
}

export function useLocale(): LocaleContextValue {
  const ctx = useContext(LocaleContext);
  if (!ctx) throw new Error("useLocale must be used inside LocaleProvider");
  return ctx;
}