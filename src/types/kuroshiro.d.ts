declare module "kuroshiro" {
  type RomanizationSystem = "hepburn" | "nippon" | "passport";

  class Kuroshiro {
    static Util: {
      hasJapanese(value: string): boolean;
      hasKanji(value: string): boolean;
      hasKana(value: string): boolean;
      kanaToHiragna(value: string): string;
      kanaToRomaji(value: string, system?: RomanizationSystem): string;
    };

    init(analyzer: unknown): Promise<void>;
    convert(value: string, options: { to: "hiragana"; mode?: "normal" | "spaced" }): Promise<string>;
  }

  export default Kuroshiro;
}

declare module "kuroshiro-analyzer-kuromoji" {
  class KuromojiAnalyzer {
    constructor(options?: { dictPath?: string });
  }

  export default KuromojiAnalyzer;
}
