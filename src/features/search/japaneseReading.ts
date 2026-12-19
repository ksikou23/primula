import type Kuroshiro from "kuroshiro";
import type { JapaneseReading, RomanizationSystem } from "./searchIndex";

let analyzerPromise: Promise<Kuroshiro> | undefined;
let gunzipScriptPromise: Promise<void> | undefined;

function getKuroshiro(): Promise<Kuroshiro> {
  if (!analyzerPromise) {
    analyzerPromise = (async () => {
      if (!gunzipScriptPromise) {
        gunzipScriptPromise = new Promise((resolve, reject) => {
          const script = document.createElement("script");
          script.src = "/kuromoji-dict/gunzip.min.js";
          script.onload = () => resolve();
          script.onerror = () => {
            gunzipScriptPromise = undefined;
            reject(new Error(`Failed to load Kuromoji decompressor: ${script.src}`));
          };
          document.head.appendChild(script);
        });
      }
      await gunzipScriptPromise;
      const [{ default: KuroshiroClass }, { default: KuromojiAnalyzer }] = await Promise.all([
        import("kuroshiro"),
        import("kuroshiro-analyzer-kuromoji"),
      ]);
      const kuroshiro = new KuroshiroClass();
      await kuroshiro.init(new KuromojiAnalyzer({ dictPath: "/kuromoji-dict/" }));
      return kuroshiro;
    })().catch((error: unknown) => {
      analyzerPromise = undefined;
      throw error;
    });
  }
  return analyzerPromise;
}

export const japaneseReading: JapaneseReading = {
  async toHiragana(value, spaced = false) {
    const normalized = value.normalize("NFKC");
    if (!/[\u3040-\u30ff\u3400-\u9fff]/u.test(normalized)) return null;
    const { default: KuroshiroClass } = await import("kuroshiro");
    if (!KuroshiroClass.Util.hasJapanese(normalized)) return null;
    if (!KuroshiroClass.Util.hasKanji(normalized)) {
      return KuroshiroClass.Util.kanaToHiragna(normalized);
    }
    return (await getKuroshiro()).convert(normalized, { to: "hiragana", mode: spaced ? "spaced" : "normal" });
  },

  async toRomaji(value, system: RomanizationSystem) {
    if (!/[\u3040-\u30ff]/u.test(value)) return null;
    const { default: KuroshiroClass } = await import("kuroshiro");
    if (!KuroshiroClass.Util.hasKana(value)) return null;
    return KuroshiroClass.Util.kanaToRomaji(value, system);
  },
};
