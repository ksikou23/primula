import i18n from "i18next";
import { initReactI18next } from "react-i18next";
import en from "./i18n/locales/en.json";
import ja from "./i18n/locales/ja.json";

export type LanguagePreference = "system" | "en" | "ja";
type SupportedLanguage = Exclude<LanguagePreference, "system">;

const languageStorageKey = "primula-language";

function isSupportedLanguage(value: string | null): value is SupportedLanguage {
  return value === "en" || value === "ja";
}

function getSystemLanguage(): SupportedLanguage {
  const languages = navigator.languages.length
    ? navigator.languages
    : [navigator.language];

  for (const language of languages) {
    const normalized = language.toLowerCase();
    if (normalized.startsWith("ja")) {
      return "ja";
    }
    if (normalized.startsWith("en")) {
      return "en";
    }
  }

  return "en";
}

export function getLanguagePreference(): LanguagePreference {
  const savedLanguage = window.localStorage.getItem(languageStorageKey);
  return isSupportedLanguage(savedLanguage) ? savedLanguage : "system";
}

function resolveLanguage(preference: LanguagePreference): SupportedLanguage {
  return preference === "system" ? getSystemLanguage() : preference;
}

function updateDocumentLanguage(language: string) {
  document.documentElement.lang = language.startsWith("ja") ? "ja" : "en";
}

const initialLanguage = resolveLanguage(getLanguagePreference());
document.documentElement.lang = initialLanguage;

i18n.on("languageChanged", updateDocumentLanguage);
void i18n.use(initReactI18next).init({
  resources: {
    en: { translation: en },
    ja: { translation: ja },
  },
  lng: initialLanguage,
  fallbackLng: "en",
  supportedLngs: ["en", "ja"],
  interpolation: {
    escapeValue: false,
  },
});

window.addEventListener("languagechange", () => {
  if (getLanguagePreference() === "system") {
    void i18n.changeLanguage(getSystemLanguage());
  }
});

export async function setLanguagePreference(
  preference: LanguagePreference
): Promise<void> {
  if (preference === "system") {
    window.localStorage.removeItem(languageStorageKey);
  } else {
    window.localStorage.setItem(languageStorageKey, preference);
  }

  await i18n.changeLanguage(resolveLanguage(preference));
}
