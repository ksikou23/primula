import { createInstance } from "i18next";
import { initReactI18next } from "react-i18next";
import en from "../../i18n/locales/en.json";
import ja from "../../i18n/locales/ja.json";

const language = (navigator.languages.length ? navigator.languages : [navigator.language])
  .map((value) => value.toLowerCase())
  .find((value) => value.startsWith("ja") || value.startsWith("en"))
  ?.startsWith("ja")
  ? "ja"
  : "en";
document.documentElement.lang = language;

export const remoteI18n = createInstance();
void remoteI18n.use(initReactI18next).init({
  resources: { en: { translation: en }, ja: { translation: ja } },
  lng: language,
  fallbackLng: "en",
  interpolation: { escapeValue: false },
  initAsync: false,
});
