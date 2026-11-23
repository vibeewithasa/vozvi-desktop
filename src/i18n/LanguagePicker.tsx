import { useLocale } from "./LocaleProvider";
import { LOCALE_NAMES, SUPPORTED_LOCALES } from "./translations";

/** Group of language buttons; the active locale is exposed via aria-pressed. */
export function LanguagePicker() {
  const { locale, setLocale, t } = useLocale();

  return (
    <div role="group" aria-label={t("languageGroupLabel")} className="language-picker">
      {SUPPORTED_LOCALES.map((code) => (
        <button
          key={code}
          type="button"
          lang={code}
          aria-pressed={locale === code}
          onClick={() => setLocale(code)}
        >
          {LOCALE_NAMES[code]}
        </button>
      ))}
    </div>
  );
}