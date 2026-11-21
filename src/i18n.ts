import i18n from "i18next";
import { initReactI18next } from "react-i18next";
import en from "./i18n/locales/en.json";
import ja from "./i18n/locales/ja.json";
import { getUiSettings, setUiSetting } from "./settings";

export type LanguagePreference = "system" | "en" | "ja";
type SupportedLanguage = Exclude<LanguagePreference, "system">;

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
  return getUiSettings().language;
}

function resolveLanguage(preference: LanguagePreference): SupportedLanguage {
  return preference === "system" ? getSystemLanguage() : preference;
}

function updateDocumentLanguage(language: string) {
  document.documentElement.lang = language.startsWith("ja") ? "ja" : "en";
}

const initialLanguage = getSystemLanguage();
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

export async function setLanguagePreference(
  preference: LanguagePreference
): Promise<void> {
  if (await setUiSetting("language", preference)) {
    await i18n.changeLanguage(resolveLanguage(preference));
  }
}

export async function initializeLanguage(): Promise<void> {
  await i18n.changeLanguage(resolveLanguage(getLanguagePreference()));
  window.addEventListener("languagechange", () => {
    if (getLanguagePreference() === "system") {
      void i18n.changeLanguage(getSystemLanguage());
    }
  });
}

export default i18n;
