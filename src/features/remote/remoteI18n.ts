import { createInstance } from "i18next";
import { initReactI18next } from "react-i18next";
import en from "../../i18n/locales/en.json";
import ja from "../../i18n/locales/ja.json";
import { loadSettings, resolveLanguage } from "./deviceSettings";

const language = resolveLanguage(loadSettings().language);
document.documentElement.lang = language;

export const remoteI18n = createInstance();
void remoteI18n.use(initReactI18next).init({
  resources: { en: { translation: en }, ja: { translation: ja } },
  lng: language,
  fallbackLng: "en",
  interpolation: { escapeValue: false },
  initAsync: false,
});
